import AppKit
import Foundation

@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate {
    private let launchArgs: AppLaunchArguments
    public let model: PicoAppModel
    public let windowCoordinator: WindowCoordinator
    public private(set) var menuBarController: MenuBarController?
    public private(set) var terminationCoordinator: TerminationCoordinator?

    private var wakeObserver: NSObjectProtocol?
    private var hideObserver: NSObjectProtocol?
    private var unhideObserver: NSObjectProtocol?

    public init(launchArgs: AppLaunchArguments = .parse()) {
        self.launchArgs = launchArgs
        self.model = PicoAppModel()
        self.windowCoordinator = WindowCoordinator(model: model)
        super.init()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(launchArgs.isSilent ? .accessory : .regular)
        installMainMenu()

        let term = TerminationCoordinator(
            model: model,
            launchArgs: launchArgs,
            onVetoOpenRepair: { [weak self] in
                self?.windowCoordinator.showMainWindow(navigateTo: "repair")
            },
            onMenuShuttingDownChanged: { [weak self] shuttingDown in
                self?.menuBarController?.setShuttingDown(shuttingDown)
            }
        )
        term.installSignalHandlers()
        self.terminationCoordinator = term

        let menuBar = MenuBarController(
            actions: MenuBarController.Actions(
                onOpenPage: { [weak self] page in
                    self?.windowCoordinator.showMainWindow(navigateTo: page)
                },
                onToggleSysProxy: { [weak self] in
                    guard let self else { return }
                    Task { @MainActor in
                        self.menuBarController?.setSysProxyBusy(true)
                        await self.model.toggleSystemProxy()
                        self.menuBarController?.setSysProxyBusy(false)
                        if self.model.sysProxyStatus?.conflict?.kind == "pac_conflict"
                            || self.model.sysProxyStatus?.conflict?.kind == "ambiguous_recovery"
                            || self.model.sysProxyStatus?.state == .needsRepair
                            || self.model.sysProxyStatus?.state == .externalModified
                        {
                            self.windowCoordinator.showMainWindow(navigateTo: "repair")
                        }
                    }
                },
                onSelectMode: { [weak self] mode in
                    guard let self else { return }
                    Task { @MainActor in
                        await self.model.selectMode(mode)
                    }
                },
                onTogglePause: { [weak self] in
                    guard let self else { return }
                    Task { @MainActor in
                        await self.model.togglePause()
                    }
                },
                onShowAbout: { [weak self] in
                    self?.windowCoordinator.showMainWindow(navigateTo: "overview")
                },
                onRestartApp: { [weak self] in
                    _ = self?.terminationCoordinator?.requestRestartApp()
                },
                onQuitApp: { [weak self] in
                    self?.terminationCoordinator?.requestUserQuit()
                }
            )
        )
        self.menuBarController = menuBar

        model.onTraySnapshotChanged = { [weak self] snap in
            self?.menuBarController?.apply(snapshot: snap)
        }
        model.onAppearanceChanged = { [weak self] req in
            guard let self else { return }
            self.model.appearanceController.applyWindowAppearance(req, to: self.windowCoordinator.window)
        }
        model.onLanguageChanged = { [weak self] _ in
            guard let self else { return }
            self.installMainMenu()
            self.windowCoordinator.updateWindowTitle()
        }
        model.onShutdownVetoed = { [weak self] _ in
            self?.windowCoordinator.showMainWindow(navigateTo: "repair")
        }

        registerWorkspaceNotifications()

        Task { @MainActor [weak self] in
            await self?.bootstrapCore()
        }
    }

    private func bootstrapCore() async {
        do {
            try AppBootstrap.validateBundleResources()
            let cfg = try AppBootstrap.makeInitConfig(args: launchArgs)
            let result = try await model.client.initialize(config: cfg)
            model.bootstrap(with: result)
            try await model.client.startBackground()
            await model.refreshAll()
            if !launchArgs.isSilent {
                windowCoordinator.showMainWindow(navigateTo: "overview")
            }
        } catch let err as PicoFFIError {
            if err == .instanceBusy {
                // Quietly exit when another Pico instance already owns this data directory lock.
                // No core handle or lock was acquired; exit directly without running TerminationCoordinator.
                terminationCoordinator?.removeSignalHandlers()
                exit(0)
            }
            presentStartupFailure(err.localizedMessage(language: preferredSystemLanguage()))
        } catch let err as BundleIntegrityError {
            presentStartupFailure(err.localizedMessage(language: preferredSystemLanguage()))
        } catch {
            presentStartupFailure(error.localizedDescription)
        }
    }

    private func presentStartupFailure(_ message: String) {
        let formatted = "[Pico] Startup failed: \(message)\n"
        FileHandle.standardError.write(Data(formatted.utf8))
        if !launchArgs.isSilent {
            let alert = NSAlert()
            alert.alertStyle = .critical
            alert.messageText = "Pico"
            alert.informativeText = message
            alert.addButton(withTitle: "OK")
            alert.runModal()
        }
        exit(1)
    }

    private func preferredSystemLanguage() -> String {
        let first = Locale.preferredLanguages.first?.lowercased() ?? "zh"
        return first.hasPrefix("en") ? "en" : "zh"
    }

    private func registerWorkspaceNotifications() {
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.windowCoordinator.handleSystemWake()
            }
        }
        hideObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didHideNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.windowCoordinator.handleAppHiddenOrWindowMiniaturized()
            }
        }
        unhideObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didUnhideNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                if self?.windowCoordinator.window != nil {
                    self?.windowCoordinator.handleBecomeVisibleAndFocused()
                }
            }
        }
    }

    private func installMainMenu() {
        let s = model.strings
        let isEn = s.isEn
        let mainMenu = NSMenu()

        // 1. App Menu
        let appItem = NSMenuItem()
        mainMenu.addItem(appItem)
        let appMenu = NSMenu(title: "Pico")
        let privacyItem = NSMenuItem(
            title: s.t("privacy.toggle"),
            action: #selector(menuTogglePrivacyMode),
            keyEquivalent: "p"
        )
        privacyItem.keyEquivalentModifierMask = [.command, .shift]
        privacyItem.target = self
        appMenu.addItem(privacyItem)
        appMenu.addItem(.separator())
        let quitItem = NSMenuItem(
            title: s.t("menu.quit"),
            action: #selector(menuGracefulQuit),
            keyEquivalent: "q"
        )
        quitItem.target = self
        appMenu.addItem(quitItem)
        appItem.submenu = appMenu

        // 2. File / Window Menu
        let fileItem = NSMenuItem()
        mainMenu.addItem(fileItem)
        let fileMenu = NSMenu(title: isEn ? "Window" : "窗口")
        let openItem = NSMenuItem(
            title: s.t("menu.openMain"),
            action: #selector(menuOpenMainWindow),
            keyEquivalent: "o"
        )
        openItem.target = self
        fileMenu.addItem(openItem)

        let closeItem = NSMenuItem(
            title: isEn ? "Close Window" : "关闭窗口",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        fileMenu.addItem(closeItem)
        fileItem.submenu = fileMenu

        // 3. Edit Menu (preserve standard Cut / Copy / Paste / Select All)
        let editItem = NSMenuItem()
        mainMenu.addItem(editItem)
        let editMenu = NSMenu(title: isEn ? "Edit" : "编辑")
        editMenu.addItem(withTitle: isEn ? "Cut" : "剪切", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: isEn ? "Copy" : "拷贝", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: isEn ? "Paste" : "粘贴", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: isEn ? "Select All" : "全选", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu

        // 4. View / Navigation Menu (⌘K, ⌘\, Repair entry)
        let viewItem = NSMenuItem()
        mainMenu.addItem(viewItem)
        let viewMenu = NSMenu(title: isEn ? "View" : "显示")

        let paletteItem = NSMenuItem(
            title: isEn ? "Command Palette…" : "命令面板…",
            action: #selector(menuToggleCommandPalette),
            keyEquivalent: "k"
        )
        paletteItem.target = self
        viewMenu.addItem(paletteItem)

        let sidebarItem = NSMenuItem(
            title: isEn ? "Toggle Sidebar" : "切换侧边栏",
            action: #selector(menuToggleSidebar),
            keyEquivalent: "\\"
        )
        sidebarItem.target = self
        viewMenu.addItem(sidebarItem)

        viewMenu.addItem(.separator())

        let shortcuts: [(PicoRoute, String)] = [(.overview, "1"), (.connections, "2"), (.audit, "4"), (.settings, ",")]
        for (route, key) in shortcuts {
            let item = NSMenuItem(title: s.t(route.localizationKey), action: #selector(menuNavigate(_:)), keyEquivalent: key)
            item.target = self
            item.representedObject = route.rawValue
            viewMenu.addItem(item)
        }
        viewMenu.addItem(.separator())
        let repairItem = NSMenuItem(
            title: s.t("menu.openRepair"),
            action: #selector(menuOpenRepair),
            keyEquivalent: ""
        )
        repairItem.target = self
        viewMenu.addItem(repairItem)

        viewItem.submenu = viewMenu

        NSApp.mainMenu = mainMenu
    }

    @objc private func menuToggleCommandPalette() {
        if windowCoordinator.window == nil {
            windowCoordinator.showMainWindow()
        }
        model.workspaceStore.isCommandPalettePresented.toggle()
    }

    @objc private func menuNavigate(_ sender: NSMenuItem) {
        guard let route = sender.representedObject as? String, windowCoordinator.window?.attachedSheet == nil else { return }
        model.workspaceStore.isCommandPalettePresented = false
        model.workspaceStore.closeInspector()
        windowCoordinator.showMainWindow(navigateTo: route)
    }

    @objc private func menuToggleSidebar() {
        model.workspaceStore.toggleSidebar()
    }

    @objc private func menuOpenMainWindow() {
        windowCoordinator.showMainWindow()
    }

    @objc private func menuOpenRepair() {
        windowCoordinator.showMainWindow(navigateTo: "repair")
    }

    @objc private func menuTogglePrivacyMode() {
        Task { @MainActor [weak self] in
            await self?.model.togglePrivacyMode()
        }
    }

    @objc private func menuGracefulQuit() {
        terminationCoordinator?.requestUserQuit()
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        windowCoordinator.showMainWindow()
        return true
    }

    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        terminationCoordinator?.handleApplicationShouldTerminate() ?? .terminateNow
    }
}
