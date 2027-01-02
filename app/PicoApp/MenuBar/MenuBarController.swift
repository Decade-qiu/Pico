import AppKit
import Foundation
import SwiftUI

/// Owns the macOS `NSStatusItem` on `@MainActor`, rendering independent menu snapshots,
/// handling left-click routing (main window / system / metric / popover) and right-click `NSMenu`.
@MainActor
public final class MenuBarController: NSObject {
    public struct Actions {
        public var onOpenPage: (String) -> Void
        public var onToggleSysProxy: () -> Void
        public var onSelectMode: (String) -> Void
        public var onTogglePause: () -> Void
        public var onShowAbout: () -> Void
        public var onRestartApp: () -> Void
        public var onQuitApp: () -> Void
    }

    private let statusItem: NSStatusItem
    private let renderer = StatusItemRenderer()
    private var baseIcon: NSImage?
    private var actions: Actions
    private var currentSnapshot: TraySnapshot?
    private var isShuttingDown: Bool = false
    private var isSysProxyBusy: Bool = false
    private var popover: NSPopover?

    public init(actions: Actions) {
        self.actions = actions
        self.statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        super.init()
        configureButton()
    }

    private func configureButton() {
        baseIcon = loadTrayTemplateImage()
        guard let button = statusItem.button else { return }
        button.image = baseIcon
        button.imagePosition = .imageOnly
        button.target = self
        button.action = #selector(handleStatusButtonClick(_:))
        button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        button.setAccessibilityLabel("Pico")
        button.toolTip = "Pico"
    }

    public func setShuttingDown(_ shuttingDown: Bool) {
        isShuttingDown = shuttingDown
    }

    public func setSysProxyBusy(_ busy: Bool) {
        isSysProxyBusy = busy
    }

    public func apply(snapshot: TraySnapshot) {
        currentSnapshot = snapshot
        guard let button = statusItem.button else { return }
        let metrics = StatusBarScreenMetrics.from(window: button.window)
        let res = renderer.render(
            parts: snapshot.columns,
            summaryLabel: snapshot.columnsSummary,
            showIcon: snapshot.showIcon,
            baseIcon: baseIcon,
            screenMetrics: metrics
        )
        if button.accessibilityLabel() != res.accessibilityLabel {
            button.setAccessibilityLabel(res.accessibilityLabel)
        }
        if button.toolTip != res.accessibilityLabel {
            button.toolTip = res.accessibilityLabel
        }
        if res.changed {
            if !button.title.isEmpty { button.title = "" }
            if let img = res.image {
                button.image = img
            }
            let targetLength = res.totalWidth > 0 ? res.totalWidth : NSStatusItem.variableLength
            if statusItem.length != targetLength {
                statusItem.length = targetLength
                button.window?.layoutIfNeeded()
            }
        }
    }

    public func closePopover() {
        popover?.performClose(nil)
    }

    @objc private func handleStatusButtonClick(_ sender: NSStatusBarButton) {
        guard let event = NSApp.currentEvent else {
            actions.onOpenPage("overview")
            return
        }
        let isRightClick = event.type == .rightMouseUp
            || (event.type == .leftMouseUp && event.modifierFlags.contains(.control))
        if isRightClick {
            closePopover()
            presentContextMenu(from: sender)
            return
        }

        let leftClick = currentSnapshot?.leftClick ?? "showMain"
        switch leftClick {
        case "popover":
            toggleSummaryPopover(relativeTo: sender)
        case "system":
            actions.onOpenPage("system")
        case "metric":
            let pt = sender.convert(event.locationInWindow, from: nil)
            let hit = renderer.hitTest(
                pointX: pt.x,
                buttonWidth: sender.bounds.width,
                imageWidth: sender.image?.size.width
            )
            actions.onOpenPage(hit >= 1 ? "system" : "overview")
        default:
            actions.onOpenPage("overview")
        }
    }

    private func toggleSummaryPopover(relativeTo button: NSStatusBarButton) {
        if let pop = popover, pop.isShown {
            pop.performClose(nil)
            return
        }
        let snap = currentSnapshot
        let pop = NSPopover()
        pop.behavior = .transient
        let summaryText = snap?.systemSummaryText ?? "Pico"
        let statusText = snap?.statusText ?? "Pico"
        let proxyText = snap?.proxyText ?? ""
        let directText = snap?.directText ?? ""
        let controller = NSHostingController(
            rootView: MenuPopoverView(
                statusText: statusText,
                proxyText: proxyText,
                directText: directText,
                systemSummary: summaryText,
                onOpenMain: { [weak self] in
                    self?.closePopover()
                    self?.actions.onOpenPage("overview")
                }
            )
        )
        pop.contentViewController = controller
        pop.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        popover = pop
    }

    private func presentContextMenu(from button: NSStatusBarButton) {
        let menu = buildContextMenu()
        statusItem.menu = menu
        button.performClick(nil)
        statusItem.menu = nil
    }

    public func buildContextMenu() -> NSMenu {
        let snap = currentSnapshot
        let s = PicoStrings(language: snap?.language ?? "zh")
        let menu = NSMenu()
        menu.autoenablesItems = false

        // 1. Live Status & Today Summary (privacy already enforced by core snapshot)
        let statusItemRow = NSMenuItem(title: snap?.statusText ?? "Pico", action: nil, keyEquivalent: "")
        statusItemRow.isEnabled = false
        menu.addItem(statusItemRow)

        if let snap {
            for line in [snap.proxyText, snap.directText, snap.topAppsText, snap.systemSummaryText] where !line.isEmpty {
                let row = NSMenuItem(title: line, action: nil, keyEquivalent: "")
                row.isEnabled = false
                menu.addItem(row)
            }
        }

        menu.addItem(.separator())

        // 2. Authoritative System Proxy Toggle
        let spTitle = snap?.sysproxyText ?? s.t("label.sysproxy")
        let spItem = NSMenuItem(title: spTitle, action: #selector(menuToggleSysProxy), keyEquivalent: "")
        spItem.target = self
        spItem.state = (snap?.sysproxyChecked ?? false) ? .on : .off
        spItem.isEnabled = !isShuttingDown && !isSysProxyBusy && (snap?.sysproxyEnabled ?? false)
        menu.addItem(spItem)

        // 3. Authoritative Mode Switcher (Rule / Direct / Global)
        let mode = snap?.backendMode ?? "Rule"
        let modes: [(String, String)] = [
            ("Rule", s.t("menu.modeRule")),
            ("Direct", s.t("menu.modeDirect")),
            ("Global", s.t("menu.modeGlobal")),
        ]
        for (value, title) in modes {
            let item = NSMenuItem(title: title, action: #selector(menuSelectMode(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = value
            item.state = (mode.caseInsensitiveCompare(value) == .orderedSame) ? .on : .off
            item.isEnabled = !isShuttingDown && (snap?.canControl ?? false)
            menu.addItem(item)
        }

        menu.addItem(.separator())

        // 4. Navigation
        let openMain = NSMenuItem(title: s.t("menu.openMain"), action: #selector(menuOpenMain), keyEquivalent: "o")
        openMain.target = self
        openMain.isEnabled = !isShuttingDown
        menu.addItem(openMain)

        let openProxies = NSMenuItem(title: s.t("menu.openProxies"), action: #selector(menuOpenProxies), keyEquivalent: "")
        openProxies.target = self
        openProxies.isEnabled = !isShuttingDown
        menu.addItem(openProxies)

        let openSystem = NSMenuItem(title: s.t("menu.openSystem"), action: #selector(menuOpenSystem), keyEquivalent: "")
        openSystem.target = self
        openSystem.isEnabled = !isShuttingDown
        menu.addItem(openSystem)

        if snap?.sysproxyState == .needsRepair || snap?.sysproxyState == .externalModified {
            let openRepair = NSMenuItem(title: s.t("menu.openRepair"), action: #selector(menuOpenRepair), keyEquivalent: "")
            openRepair.target = self
            openRepair.isEnabled = !isShuttingDown
            menu.addItem(openRepair)
        }

        menu.addItem(.separator())

        // 5. Pause / Resume Statistics (never terminates forwarding)
        let isPaused = snap?.paused ?? false
        let pauseItem = NSMenuItem(
            title: isPaused ? s.t("menu.resume") : s.t("menu.pause"),
            action: #selector(menuTogglePause),
            keyEquivalent: ""
        )
        pauseItem.target = self
        pauseItem.isEnabled = !isShuttingDown
        menu.addItem(pauseItem)

        let aboutItem = NSMenuItem(title: s.t("menu.about"), action: #selector(menuShowAbout), keyEquivalent: "")
        aboutItem.target = self
        menu.addItem(aboutItem)

        menu.addItem(.separator())

        let restartItem = NSMenuItem(title: s.t("menu.restart"), action: #selector(menuRestartApp), keyEquivalent: "")
        restartItem.target = self
        restartItem.isEnabled = !isShuttingDown
        menu.addItem(restartItem)

        let quitItem = NSMenuItem(title: s.t("menu.quit"), action: #selector(menuQuitApp), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        return menu
    }

    @objc private func menuToggleSysProxy() { actions.onToggleSysProxy() }
    @objc private func menuSelectMode(_ sender: NSMenuItem) {
        if let mode = sender.representedObject as? String {
            actions.onSelectMode(mode)
        }
    }
    @objc private func menuOpenMain() { actions.onOpenPage("overview") }
    @objc private func menuOpenProxies() { actions.onOpenPage("proxies") }
    @objc private func menuOpenSystem() { actions.onOpenPage("system") }
    @objc private func menuOpenRepair() { actions.onOpenPage("repair") }
    @objc private func menuTogglePause() { actions.onTogglePause() }
    @objc private func menuShowAbout() { actions.onShowAbout() }
    @objc private func menuRestartApp() { actions.onRestartApp() }
    @objc private func menuQuitApp() { actions.onQuitApp() }

    private func loadTrayTemplateImage() -> NSImage {
        if let url = Bundle.main.url(forResource: "tray-template@2x", withExtension: "png", subdirectory: "Assets")
            ?? Bundle.main.url(forResource: "tray-template", withExtension: "png", subdirectory: "Assets")
            ?? Bundle.main.url(forResource: "tray-template", withExtension: "png"),
           let img = NSImage(contentsOf: url)
        {
            img.size = NSSize(width: 18, height: 18)
            img.isTemplate = true
            return img
        }
        let symbol = NSImage(systemSymbolName: "waveform.path.ecg", accessibilityDescription: "Pico") ?? NSImage(size: NSSize(width: 18, height: 18))
        symbol.isTemplate = true
        return symbol
    }
}
