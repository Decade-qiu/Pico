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
        let mainMenu = NSMenu()
        let appItem = NSMenuItem()
        mainMenu.addItem(appItem)
        let appMenu = NSMenu(title: "Pico")
        appMenu.addItem(
            withTitle: "Quit Pico",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q"
        )
        appItem.submenu = appMenu

        let fileItem = NSMenuItem()
        mainMenu.addItem(fileItem)
        let fileMenu = NSMenu(title: "Window")
        fileMenu.addItem(
            withTitle: "Close Window",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        fileItem.submenu = fileMenu

        let editItem = NSMenuItem()
        mainMenu.addItem(editItem)
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu

        NSApp.mainMenu = mainMenu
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
