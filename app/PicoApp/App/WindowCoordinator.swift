import AppKit
import Foundation
import SwiftUI

/// Single-window coordinator implementing the P1.3.3 behavior matrix and shell capabilities:
/// `take_pending_navigation`, `main_window_ready`, `windowGeneration`, monotonic `actionSeq`,
/// 60s blur grace rule, hide/minimize stream teardown, close -> `.accessory` + `logs.close()`,
/// and reopen -> allowlisted controls restore only (never auto-resumes logs or process sampling).
@MainActor
public final class WindowCoordinator: NSObject, NSWindowDelegate {
    private let model: PicoAppModel
    private let headlessMode: Bool
    public private(set) var window: NSWindow?
    public private(set) var desiredActivationPolicy: NSApplication.ActivationPolicy = .accessory
    public private(set) var windowGeneration: UInt64 = 0
    public private(set) var actionSeq: UInt64 = 0
    public private(set) var isWindowReady: Bool = false
    public private(set) var isWindowVisible: Bool = false
    public private(set) var isWindowFocused: Bool = false

    private var pendingNavigation: String?
    private var activeStreamSubIds: Set<UInt64> = []
    private var activeLogViewId: UInt64?
    private var activeEditingSession: (uid: String, session: String)?
    private var blurGraceTask: Task<Void, Never>?
    private var lastDispatchedEvent: (UInt64, PicoPanelEventKindSwift)?

    public init(
        model: PicoAppModel,
        headlessMode: Bool = (NSClassFromString("XCTestCase") != nil
            || ProcessInfo.processInfo.environment["PICO_HEADLESS_TEST"] == "1")
    ) {
        self.model = model
        self.headlessMode = headlessMode
        super.init()
    }

    // MARK: - Shell Capabilities (`take_pending_navigation`, `main_window_ready`)

    public func queueNavigation(page: String) {
        pendingNavigation = page
    }

    public func takePendingNavigation() -> String? {
        let target = pendingNavigation
        pendingNavigation = nil
        return target
    }

    public func markWindowReady() {
        isWindowReady = true
        if let nav = takePendingNavigation() {
            model.activePage = nav
        } else if let saved = model.sessionStore.currentSession() {
            model.activePage = saved.page
        }
    }

    // MARK: - Stream & Log Ownership (Torn Down on Hide / Close)

    public func trackStream(subId: UInt64) {
        activeStreamSubIds.insert(subId)
    }

    public func untrackStream(subId: UInt64) {
        activeStreamSubIds.remove(subId)
    }

    public func trackLogView(viewId: UInt64?) {
        activeLogViewId = viewId
    }

    public func trackProfileEditing(uid: String, session: String?) {
        if let session, !session.isEmpty {
            activeEditingSession = (uid, session)
        } else {
            activeEditingSession = nil
        }
    }

    public func activeTrackedStreamCount() -> Int {
        activeStreamSubIds.count
    }

    private func teardownPageStreams() {
        let subs = activeStreamSubIds
        activeStreamSubIds.removeAll()
        if model.activeHandle != 0 {
            for id in subs {
                FFIRouter.shared.invalidateSub(handle: model.activeHandle, subId: id)
            }
        }
        guard !subs.isEmpty else { return }
        let client = model.client
        Task {
            for id in subs {
                _ = await client.unsubscribeStream(subId: id)
            }
        }
    }

    private func detachActiveLogView() {
        guard let viewId = activeLogViewId else { return }
        activeLogViewId = nil
        let client = model.client
        Task {
            try? await client.detachLogView(view: viewId)
        }
    }

    // MARK: - Window Lifecycle

    public func showMainWindow(navigateTo page: String? = nil) {
        if let page {
            queueNavigation(page: page)
        }
        desiredActivationPolicy = .regular
        if !headlessMode {
            NSApp?.setActivationPolicy(.regular)
        }

        if let existing = window {
            if let nav = takePendingNavigation() {
                model.activePage = nav
            }
            if !headlessMode {
                if existing.isMiniaturized {
                    existing.deminiaturize(nil)
                }
                existing.makeKeyAndOrderFront(nil)
                NSApp?.activate(ignoringOtherApps: true)
            }
            handleBecomeVisibleAndFocused()
            return
        }

        // Creating a fresh window generation (reopen after close or first open)
        windowGeneration += 1
        isWindowReady = false
        lastDispatchedEvent = nil

        let contentView = MainWindowView(model: model, coordinator: self)
        let hosting = NSHostingController(rootView: contentView)
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1060, height: 720),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: headlessMode
        )
        win.minSize = NSSize(width: 880, height: 580)
        win.title = model.strings.t("app.title")
        win.titleVisibility = .visible
        win.isReleasedWhenClosed = false
        win.contentViewController = hosting
        win.delegate = self
        if !headlessMode {
            win.center()
        }

        model.appearanceController.applyWindowAppearance(
            model.appearanceController.currentRequest,
            to: win
        )

        self.window = win
        if !headlessMode {
            win.makeKeyAndOrderFront(nil)
            NSApp?.activate(ignoringOtherApps: true)
        }
        markWindowReady()
        handleBecomeVisibleAndFocused()
    }

    public func closeMainWindowToMenuBar() {
        guard let win = window else { return }
        win.performClose(nil)
    }

    /// Programmatic close used by both `windowWillClose` and lifecycle stress tests.
    public func handleWindowDidClose() {
        blurGraceTask?.cancel()
        blurGraceTask = nil

        // Save only allowlisted UI controls in memory before tearing down
        var snap = model.sessionStore.currentSession() ?? WindowSessionSnapshot()
        snap.page = model.activePage
        model.sessionStore.saveSession(snap)

        teardownPageStreams()
        activeLogViewId = nil
        isWindowVisible = false
        isWindowFocused = false
        isWindowReady = false
        model.clearSensitiveUIState()

        // Invalidate current generation, close logs in core, clear active editing session
        dispatchPanelEvent(.close)
        if let editing = activeEditingSession {
            activeEditingSession = nil
            let client = model.client
            Task {
                try? await client.setProfileEditing(
                    SetProfileEditingParams(uid: editing.uid, session: editing.session, editing: false)
                )
            }
        }

        window?.delegate = nil
        window?.orderOut(nil)
        window = nil
        desiredActivationPolicy = .accessory
        if !headlessMode {
            NSApp?.setActivationPolicy(.accessory)
        }
    }

    public func handleAppHiddenOrWindowMiniaturized() {
        blurGraceTask?.cancel()
        blurGraceTask = nil
        isWindowVisible = false
        isWindowFocused = false
        teardownPageStreams()
        detachActiveLogView()
        dispatchPanelEvent(.hide)
    }

    public func handleWindowBlurredWhileVisible() {
        guard isWindowVisible else { return }
        isWindowFocused = false
        dispatchPanelEvent(.blur)
        // 60s blur grace rule: do not switch Dock policy; let core throttle process sampling.
        blurGraceTask?.cancel()
        blurGraceTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 60_000_000_000)
            guard !Task.isCancelled else { return }
            await MainActor.run { [weak self] in
                guard let self, self.isWindowVisible, !self.isWindowFocused else { return }
                self.dispatchPanelEvent(.blur, force: true)
            }
        }
    }

    public func handleBecomeVisibleAndFocused() {
        blurGraceTask?.cancel()
        blurGraceTask = nil
        isWindowVisible = true
        isWindowFocused = true
        dispatchPanelEvent(.foreground)
        Task { await model.refreshAll() }
    }

    public func handleSystemWake() {
        let client = model.client
        Task {
            try? await client.notifySystemWake()
        }
        if window != nil {
            dispatchPanelEvent(.wake, force: true)
            Task { await model.refreshAll() }
        }
    }

    public func switchPage(to page: String) {
        if model.activePage == "logs" && page != "logs" {
            detachActiveLogView()
        }
        model.activePage = page
        var snap = model.sessionStore.currentSession() ?? WindowSessionSnapshot()
        snap.page = page
        model.sessionStore.saveSession(snap)
    }

    private func dispatchPanelEvent(_ kind: PicoPanelEventKindSwift, force: Bool = false) {
        // Coalesce duplicate OS notifications for the same window generation + event
        if !force, let last = lastDispatchedEvent, last.0 == windowGeneration, last.1 == kind {
            return
        }
        lastDispatchedEvent = (windowGeneration, kind)
        actionSeq += 1
        let gen = windowGeneration
        let seq = actionSeq
        try? model.client.setPanelStateImmediate(windowGeneration: gen, actionSeq: seq, event: kind)
    }

    // MARK: - NSWindowDelegate

    public func windowDidBecomeKey(_ notification: Notification) {
        handleBecomeVisibleAndFocused()
    }

    public func windowDidResignKey(_ notification: Notification) {
        if window?.isVisible == true && window?.isMiniaturized == false {
            handleWindowBlurredWhileVisible()
        }
    }

    public func windowDidMiniaturize(_ notification: Notification) {
        handleAppHiddenOrWindowMiniaturized()
    }

    public func windowDidDeminiaturize(_ notification: Notification) {
        handleBecomeVisibleAndFocused()
    }

    public func windowWillClose(_ notification: Notification) {
        handleWindowDidClose()
    }
}
