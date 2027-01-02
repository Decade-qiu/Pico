import AppKit
import Combine
import Foundation

/// Central `@MainActor` application state synced from `PicoCoreClient` host events and commands.
@MainActor
public final class PicoAppModel: ObservableObject {
    public let client: PicoCoreClient
    public let sessionStore: WindowSessionStore
    public let appearanceController: AppearanceController
    public let shellCoordinator: ShellCoordinator
    @Published public private(set) var loginItemController: LoginItemController

    @Published public private(set) var dataRoot: String = ""
    public private(set) var activeHandle: UInt64 = 0
    @Published public private(set) var capabilities: RuntimeCapabilities = RuntimeCapabilities()
    @Published public private(set) var settings: AppSettings?
    @Published public private(set) var coreStatus: CoreStatus?
    @Published public private(set) var sysProxyStatus: SysProxyStatus?
    @Published public private(set) var traySnapshot: TraySnapshot?
    @Published public private(set) var loginItemSnapshot: LoginItemSnapshot?

    @Published public var activePage: String = "overview"
    @Published public var bannerError: String?
    @Published public var slowWriteNotice: String?
    @Published public var shutdownVetoReason: String?
    @Published public var isBusyAction: Bool = false
    @Published public var externalControllerInput: String = "http://127.0.0.1:9090"
    @Published public var externalSecretInput: String = ""
    @Published public var externalTestResult: String?

    private var eventTask: Task<Void, Never>?
    private var sensitiveStateGeneration: UInt64 = 0
    public var onTraySnapshotChanged: ((TraySnapshot) -> Void)?
    public var onAppearanceChanged: ((WindowAppearanceRequest) -> Void)?
    public var onShutdownVetoed: ((String) -> Void)?

    public init(
        client: PicoCoreClient = PicoCoreClient(),
        sessionStore: WindowSessionStore = WindowSessionStore(),
        appearanceController: AppearanceController = AppearanceController(),
        shellCoordinator: ShellCoordinator = ShellCoordinator()
    ) {
        self.client = client
        self.sessionStore = sessionStore
        self.appearanceController = appearanceController
        self.shellCoordinator = shellCoordinator
        self.loginItemController = LoginItemController(allowRealService: false)
    }

    public var language: String {
        settings?.language ?? traySnapshot?.language ?? "zh"
    }

    public var privacyMode: Bool {
        settings?.privacyMode ?? traySnapshot?.privacyMode ?? false
    }

    public var strings: PicoStrings {
        PicoStrings(language: language)
    }

    public func bootstrap(with initResult: PicoInitResult) {
        self.activeHandle = initResult.handle
        self.dataRoot = initResult.dataRoot
        self.capabilities = initResult.capabilities
        self.settings = initResult.settings
        self.coreStatus = initResult.coreStatus
        self.sysProxyStatus = initResult.sysproxyStatus
        self.traySnapshot = initResult.traySnapshot
        self.loginItemController = LoginItemController(allowRealService: initResult.capabilities.allowLoginItem)
        self.loginItemSnapshot = loginItemController.currentSnapshot()
        if !initResult.settings.privacyMode, !initResult.settings.controllerUrl.isEmpty {
            self.externalControllerInput = initResult.settings.controllerUrl
        }
        if initResult.settings.privacyMode {
            clearSensitiveUIState()
        }

        let req = WindowAppearanceRequest(
            appearanceMode: initResult.settings.appearanceMode,
            themeId: initResult.settings.themeId,
            vibrancy: initResult.settings.vibrancy
        )
        onAppearanceChanged?(req)
        onTraySnapshotChanged?(initResult.traySnapshot)

        Task { [weak self] in
            guard let self else { return }
            await self.client.setSlowWriteHintHandler { [weak self] _ in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.slowWriteNotice = self.strings.t("warning.slowWrite")
                }
            }
        }

        startEventLoop()
    }

    public func startEventLoop() {
        eventTask?.cancel()
        eventTask = Task { [weak self] in
            guard let self else { return }
            let stream = await client.hostEvents()
            for await event in stream {
                if Task.isCancelled { break }
                self.handleHostEvent(event)
            }
        }
    }

    public func stopEventLoop() {
        eventTask?.cancel()
        eventTask = nil
    }

    /// Scrub transient external controller secrets / test output from in-memory UI state
    /// and invalidate any in-flight controller test results.
    public func clearSensitiveUIState() {
        sensitiveStateGeneration &+= 1
        externalSecretInput = ""
        externalTestResult = nil
    }

    private func handleHostEvent(_ event: PicoHostEvent) {
        switch event {
        case .coreStateChanged(let status):
            coreStatus = status
        case .sysProxyStateChanged(let status):
            sysProxyStatus = status
        case .settingsChanged(let updated, let loginIntent, let appearanceChanged):
            let prevPrivacy = settings?.privacyMode
            settings = updated
            if prevPrivacy != updated.privacyMode {
                shellCoordinator.iconLoader.invalidateForPrivacyToggle()
                if updated.privacyMode {
                    clearSensitiveUIState()
                }
            }
            if let loginIntent {
                loginItemSnapshot = loginItemController.applyDesired(loginIntent)
            }
            if appearanceChanged {
                let req = WindowAppearanceRequest(
                    appearanceMode: updated.appearanceMode,
                    themeId: updated.themeId,
                    vibrancy: updated.vibrancy
                )
                onAppearanceChanged?(req)
            }
        case .traySnapshotUpdated(let snapshot):
            traySnapshot = snapshot
            onTraySnapshotChanged?(snapshot)
        case .iconCacheInvalidated(let epoch):
            shellCoordinator.iconLoader.invalidateForCoreEpoch(epoch)
        case .shutdownVetoed(let reason, _, _):
            shutdownVetoReason = reason
            activePage = "repair"
            onShutdownVetoed?(reason)
        case .profilesUpdated, .unknown:
            break
        }
    }

    public func refreshAll() async {
        bannerError = nil
        do {
            async let st = client.getCoreStatus()
            async let sp = client.getSystemProxyStatus()
            async let cfg = client.getSettings()
            async let tray = client.getTraySnapshot()
            self.coreStatus = try await st
            self.sysProxyStatus = try await sp
            let loadedSettings = try await cfg
            self.settings = loadedSettings
            if loadedSettings.privacyMode {
                clearSensitiveUIState()
            }
            let snap = try await tray
            self.traySnapshot = snap
            onTraySnapshotChanged?(snap)
            self.loginItemSnapshot = loginItemController.currentSnapshot()
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {
            bannerError = strings.t("warning.shutdownVeto")
        }
    }

    public func importLocalProfile(from url: URL, expectedGeneration: UInt64) async {
        guard !isBusyAction else { return }
        // Re-validate core generation before mutating after modal picker closes
        if let cur = coreStatus?.generation, cur != expectedGeneration {
            bannerError = PicoFFIError.stale.localizedMessage(language: language, privacyMode: privacyMode)
            return
        }
        isBusyAction = true
        bannerError = nil
        slowWriteNotice = nil
        defer {
            isBusyAction = false
            slowWriteNotice = nil
        }
        do {
            let status = try await client.importCoreProfile(
                ImportCoreProfileParams(filePath: url.path, generation: expectedGeneration)
            )
            coreStatus = status
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func activateDraft() async {
        guard !isBusyAction, let gen = coreStatus?.generation, let draftId = coreStatus?.draft?.id else { return }
        isBusyAction = true
        bannerError = nil
        slowWriteNotice = nil
        defer {
            isBusyAction = false
            slowWriteNotice = nil
        }
        do {
            let status = try await client.activateProfile(
                ActivateProfileParams(draft: draftId, generation: gen)
            )
            coreStatus = status
            await refreshAll()
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func toggleSystemProxy(confirmToken: String? = nil) async {
        guard !isBusyAction, let gen = coreStatus?.generation else { return }
        isBusyAction = true
        bannerError = nil
        slowWriteNotice = nil
        defer {
            isBusyAction = false
            slowWriteNotice = nil
        }
        let targetEnable = !(sysProxyStatus?.state == .active && (sysProxyStatus?.osMatchesPico ?? false))
        do {
            let updated = try await client.setSystemProxy(
                SetSystemProxyParams(generation: gen, enabled: targetEnable, confirmToken: confirmToken)
            )
            sysProxyStatus = updated
            if updated.conflict?.kind == "pac_conflict" {
                activePage = "repair"
            }
            if let snap = try? await client.getTraySnapshot() {
                traySnapshot = snap
                onTraySnapshotChanged?(snap)
            }
        } catch let err as PicoFFIError {
            if case .business(let code) = err, code == "pac_conflict" {
                if let latest = try? await client.getSystemProxyStatus() {
                    sysProxyStatus = latest
                }
                if let snap = try? await client.getTraySnapshot() {
                    traySnapshot = snap
                    onTraySnapshotChanged?(snap)
                }
                activePage = "repair"
                if sysProxyStatus?.conflict?.kind != "pac_conflict" {
                    bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
                }
            } else {
                bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
            }
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func restoreSystemProxy(forceRestoreAmbiguous: Bool? = nil) async {
        guard !isBusyAction else { return }
        isBusyAction = true
        bannerError = nil
        slowWriteNotice = nil
        defer {
            isBusyAction = false
            slowWriteNotice = nil
        }
        do {
            let updated = try await client.restoreSystemProxy(
                RestoreSystemProxyParams(forceRestoreAmbiguous: forceRestoreAmbiguous)
            )
            sysProxyStatus = updated
            if updated.state != .needsRepair {
                shutdownVetoReason = nil
            }
            if let snap = try? await client.getTraySnapshot() {
                traySnapshot = snap
                onTraySnapshotChanged?(snap)
            }
        } catch let err as PicoFFIError {
            if let latest = try? await client.getSystemProxyStatus() {
                sysProxyStatus = latest
            }
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func cancelPacConfirmation() async {
        do {
            sysProxyStatus = try await client.cancelSystemProxyPacConfirmation()
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {}
    }

    public func selectMode(_ mode: String) async {
        guard !isBusyAction, let gen = coreStatus?.generation else { return }
        isBusyAction = true
        defer { isBusyAction = false }
        do {
            _ = try await client.setProxyMode(SetProxyModeParams(mode: mode, generation: gen))
            if let snap = try? await client.getTraySnapshot() {
                traySnapshot = snap
                onTraySnapshotChanged?(snap)
            }
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {}
    }

    public func togglePause() async {
        let next = !(traySnapshot?.paused ?? false)
        do {
            let snap = try await client.setPaused(next)
            traySnapshot = snap
            onTraySnapshotChanged?(snap)
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {}
    }

    public func restartCoreOnly() async {
        guard !isBusyAction, let gen = coreStatus?.generation else { return }
        isBusyAction = true
        defer { isBusyAction = false }
        do {
            coreStatus = try await client.restartCore(generation: gen)
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {}
    }

    public func testExternalController() async {
        guard !privacyMode else {
            clearSensitiveUIState()
            return
        }
        sensitiveStateGeneration &+= 1
        let gen = sensitiveStateGeneration
        externalTestResult = nil
        do {
            let ver = try await client.testControllerConnection(
                TestControllerParams(
                    controllerUrl: externalControllerInput,
                    secret: externalSecretInput,
                    discovered: false
                )
            )
            guard gen == sensitiveStateGeneration, !privacyMode else { return }
            externalTestResult = "OK (\(ver))"
        } catch let err as PicoFFIError {
            guard gen == sensitiveStateGeneration, !privacyMode else { return }
            externalTestResult = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {
            guard gen == sensitiveStateGeneration, !privacyMode else { return }
            externalTestResult = "Error"
        }
    }

    public func patchSettings(_ patch: [String: JSONValue]) async {
        guard let rev = settings?.revision else { return }
        if patch["privacyMode"]?.boolValue == true {
            clearSensitiveUIState()
        }
        do {
            let updated = try await client.saveSettings(
                SaveSettingsParams(patch: patch, revision: rev, discovered: false)
            )
            settings = updated
            if updated.privacyMode {
                clearSensitiveUIState()
            }
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
        } catch {}
    }
}
