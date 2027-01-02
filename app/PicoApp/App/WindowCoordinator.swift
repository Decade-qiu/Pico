import AppKit
import Foundation
import SwiftUI

enum PicoWindowLayout {
    static let initialSize = NSSize(width: 1160, height: 900)
    static let minimumSize = NSSize(width: 880, height: 580)
    static let toolbarHeight: CGFloat = 48
    static let railWidth: CGFloat = 74
    static let lightInset: CGFloat = 17
    static let toggleGap: CGFloat = 14
    static let toggleSize: CGFloat = 28

    static func fit(_ frame: NSRect, in screen: NSRect) -> NSRect {
        let width = max(minimumSize.width, min(frame.width, screen.width))
        let height = max(minimumSize.height, min(frame.height, screen.height))
        return NSRect(
            x: max(screen.minX, min(frame.minX, screen.maxX - width)),
            y: max(screen.minY, min(frame.maxY, screen.maxY) - height),
            width: width, height: height
        )
    }
}

/// Single-window coordinator implementing the M1/M2 lifecycle contract:
/// `take_pending_navigation`, `main_window_ready`, `windowGeneration`, monotonic `actionSeq`,
/// 60s blur grace rule, hide/minimize stream teardown, close -> `.accessory` + `logs.close()`,
/// converged route priority (shutdown veto -> repair > explicit nav > allowlisted session > overview),
/// and reopen -> allowlisted controls restore only (never auto-resumes logs or process sampling).
@MainActor
public final class WindowCoordinator: NSObject, NSWindowDelegate {
    private let model: PicoAppModel
    private let headlessMode: Bool
    public private(set) var window: NSWindow?
    public private(set) var pages: WindowPagesController?
    public private(set) var desiredActivationPolicy: NSApplication.ActivationPolicy = .accessory
    public private(set) var windowGeneration: UInt64 = 0
    public private(set) var actionSeq: UInt64 = 0
    public private(set) var isWindowReady: Bool = false
    public private(set) var isWindowVisible: Bool = false
    public private(set) var isWindowFocused: Bool = false

    // Windowed geometry belongs to this application session only.
    private var windowedFrame: NSRect?
    private var changingFullScreen = false
    private var buttonSpacing: CGFloat = 0
    private var buttonOriginY: CGFloat = 0
    private var aligningTitlebar = false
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

    /// Resolves the initial/target route using exact A2 precedence:
    /// 1. Shutdown veto -> `repair`
    /// 2. Explicit pending navigation (consumed once)
    /// 3. Saved allowlisted session page
    /// 4. Default `overview`
    public func markWindowReady() {
        isWindowReady = true
        let targetRoute: PicoRoute
        if model.shutdownVetoReason != nil {
            _ = takePendingNavigation()
            targetRoute = .repair
        } else if let nav = takePendingNavigation() {
            targetRoute = PicoRoute.from(nav)
        } else if let saved = model.sessionStore.currentSession() {
            targetRoute = PicoRoute.from(saved.page)
        } else {
            targetRoute = .overview
        }
        applyRouteTransition(to: targetRoute, force: true)
    }

    // MARK: - Stream & Log Ownership (Torn Down on Hide / Close)

    public func trackStream(subId: UInt64) {
        guard subId != 0 else { return }
        activeStreamSubIds.insert(subId)
    }

    /// Tracks `subId` only if the window is still visible on the expected generation and route;
    /// otherwise immediately unsubscribes the late-arriving `subId` so zero subscriptions leak.
    @discardableResult
    public func trackStreamIfStillActive(
        subId: UInt64,
        expectedGeneration: UInt64,
        expectedRoute: PicoRoute? = nil
    ) -> Bool {
        guard subId != 0 else { return false }
        let routeMatches = expectedRoute.map { $0 == model.workspaceStore.activeRoute } ?? true
        guard isWindowVisible, windowGeneration == expectedGeneration, routeMatches else {
            let client = model.client
            let activeHandle = model.activeHandle
            if activeHandle != 0 {
                FFIRouter.shared.invalidateSub(handle: activeHandle, subId: subId)
            }
            Task {
                _ = await client.unsubscribeStream(subId: subId)
            }
            return false
        }
        activeStreamSubIds.insert(subId)
        return true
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
            if model.shutdownVetoReason != nil {
                _ = takePendingNavigation()
                applyRouteTransition(to: .repair)
            } else if let nav = takePendingNavigation() {
                applyRouteTransition(to: PicoRoute.from(nav))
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
        model.workspaceStore.windowGeneration = windowGeneration

        let pageController = WindowPagesController(model: model, coordinator: self)
        self.pages = pageController

        let contentView = MainWindowView(model: model, coordinator: self, pages: pageController)
        let hosting = NSHostingController(rootView: contentView)
        hosting.sizingOptions = []
        let startingFrame = windowedFrame ?? NSRect(origin: .zero, size: PicoWindowLayout.initialSize)
        let win = NSWindow(
            contentRect: startingFrame,
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: headlessMode
        )
        win.minSize = PicoWindowLayout.minimumSize
        win.title = model.strings.t("app.title")
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.toolbar = nil
        win.isMovableByWindowBackground = false
        win.isReleasedWhenClosed = false
        win.contentViewController = hosting
        changingFullScreen = false
        if let close = win.standardWindowButton(.closeButton),
           let mini = win.standardWindowButton(.miniaturizeButton) {
            buttonSpacing = mini.frame.minX - close.frame.minX
            buttonOriginY = close.frame.minY
            if buttonSpacing > 0 {
                model.workspaceStore.sidebarToggleX = ceil(PicoWindowLayout.lightInset + buttonSpacing * 2 + close.frame.width)
                    + PicoWindowLayout.toggleGap
            }
        }
        win.delegate = self
        if !headlessMode, let main = NSScreen.main {
            let previousScreen = windowedFrame.flatMap { frame in
                NSScreen.screens.first { $0.frame.contains(NSPoint(x: frame.midX, y: frame.midY)) }
            }
            let screen = (previousScreen ?? main).visibleFrame
            var frame = PicoWindowLayout.fit(startingFrame, in: screen)
            if previousScreen == nil {
                frame.origin = NSPoint(x: floor(screen.midX - frame.width / 2), y: floor(screen.midY - frame.height / 2))
            }
            win.setFrame(frame, display: false)
        } else {
            win.setFrame(startingFrame, display: false)
        }

        model.appearanceController.applyWindowAppearance(
            model.appearanceController.currentRequest,
            to: win
        )

        self.window = win
        alignWindowButtons()
        if !headlessMode {
            win.makeKeyAndOrderFront(nil)
            NSApp?.activate(ignoringOtherApps: true)
        }
        markWindowReady()
        handleBecomeVisibleAndFocused()
    }

    public func updateWindowTitle() {
        window?.title = model.strings.t("app.title")
    }

    public func closeMainWindowToMenuBar() {
        guard let win = window else { return }
        win.performClose(nil)
    }

    /// Programmatic close used by both `windowWillClose` and lifecycle stress tests.
    public func handleWindowDidClose() {
        rememberWindowedFrame()
        blurGraceTask?.cancel()
        blurGraceTask = nil

        // Save only allowlisted UI controls in memory before tearing down
        pages?.persistControls()
        model.sessionStore.updateSession { snap in
            snap.page = model.activePage
        }

        isWindowVisible = false
        isWindowFocused = false
        isWindowReady = false
        model.workspaceStore.notifyWindowClosed(generation: windowGeneration)
        pages?.teardown()
        pages = nil
        teardownPageStreams()
        activeLogViewId = nil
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
        model.workspaceStore.notifyWindowHidden(generation: windowGeneration)
        teardownPageStreams()
        detachActiveLogView()
        dispatchPanelEvent(.hide)
    }

    public func handleWindowBlurredWhileVisible() {
        guard isWindowVisible else { return }
        // Command palette focus must not trigger hidden/blur teardown
        if model.workspaceStore.isCommandPalettePresented { return }
        isWindowFocused = false
        model.workspaceStore.notifyWindowBlurred(generation: windowGeneration)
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
        let wasVisible = isWindowVisible
        isWindowVisible = true
        isWindowFocused = true
        // Send `.foreground` BEFORE activating page streams
        dispatchPanelEvent(.foreground)
        if !wasVisible {
            model.workspaceStore.notifyWindowForeground(generation: windowGeneration)
        } else {
            model.workspaceStore.isWindowFocused = true
        }
        Task { await model.refreshAll() }
    }

    public func handleSystemWake() {
        let client = model.client
        Task {
            try? await client.notifySystemWake()
        }
        if window != nil {
            dispatchPanelEvent(.wake, force: true)
            model.workspaceStore.notifySystemWake(generation: windowGeneration)
            if isWindowVisible {
                Task { await model.refreshAll() }
            }
        }
    }

    public func switchPage(to page: String) {
        applyRouteTransition(to: PicoRoute.from(page))
    }

    public func switchPage(to route: PicoRoute) {
        applyRouteTransition(to: route)
    }

    private func applyRouteTransition(to route: PicoRoute, force: Bool = false) {
        if model.activePage == "logs" && route != .logs {
            detachActiveLogView()
        }
        model.activePage = route.rawValue
        model.workspaceStore.transition(to: route, force: force)
        model.sessionStore.updateSession { snap in
            snap.page = route.rawValue
        }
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

    private func rememberWindowedFrame() {
        guard let win = window, !changingFullScreen, !win.styleMask.contains(.fullScreen),
              !win.isMiniaturized, win.frame.width >= win.minSize.width,
              win.frame.height >= win.minSize.height else { return }
        windowedFrame = win.frame
    }

    // AppKit lays the native lights out again on resize and appearance changes.
    // Move their container with them so the entire hit area stays inside the titlebar.
    private func alignWindowButtons() {
        guard let win = window, !aligningTitlebar, !changingFullScreen, !win.styleMask.contains(.fullScreen),
              buttonSpacing > 0, let close = win.standardWindowButton(.closeButton),
              let mini = win.standardWindowButton(.miniaturizeButton),
              let zoom = win.standardWindowButton(.zoomButton),
              let container = close.superview?.superview, container !== win.contentView,
              container.frame.height < win.frame.height else { return }
        aligningTitlebar = true
        defer { aligningTitlebar = false }
        let height = PicoWindowLayout.toolbarHeight / 2 + buttonOriginY + close.frame.height / 2
        var frame = container.frame
        frame.size.height = height
        frame.origin.y = win.frame.height - height
        if container.frame != frame { container.frame = frame }
        for (index, button) in [close, mini, zoom].enumerated() {
            let origin = NSPoint(x: PicoWindowLayout.lightInset + CGFloat(index) * buttonSpacing, y: buttonOriginY)
            if button.frame.origin != origin { button.setFrameOrigin(origin) }
        }
    }

    public func windowDidUpdate(_ notification: Notification) {
        alignWindowButtons()
    }

    public func windowDidResize(_ notification: Notification) {
        alignWindowButtons()
    }

    public func windowWillMiniaturize(_ notification: Notification) {
        rememberWindowedFrame()
    }

    public func windowWillEnterFullScreen(_ notification: Notification) {
        rememberWindowedFrame()
        changingFullScreen = true
    }

    public func windowDidEnterFullScreen(_ notification: Notification) {
        changingFullScreen = false
    }

    public func windowWillExitFullScreen(_ notification: Notification) {
        changingFullScreen = true
    }

    public func windowDidExitFullScreen(_ notification: Notification) {
        changingFullScreen = false
        alignWindowButtons()
    }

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
