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
    public let workspaceStore: WorkspaceStore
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
    public var onLanguageChanged: ((String) -> Void)?
    public var onShutdownVetoed: ((String) -> Void)?

    public init(
        client: PicoCoreClient = PicoCoreClient(),
        sessionStore: WindowSessionStore = WindowSessionStore(),
        appearanceController: AppearanceController = AppearanceController(),
        shellCoordinator: ShellCoordinator = ShellCoordinator(),
        workspaceStore: WorkspaceStore = WorkspaceStore()
    ) {
        self.client = client
        self.sessionStore = sessionStore
        self.appearanceController = appearanceController
        self.shellCoordinator = shellCoordinator
        self.workspaceStore = workspaceStore
        self.loginItemController = LoginItemController(allowRealService: false)
    }

    public var iconsDirectoryURL: URL {
        URL(fileURLWithPath: dataRoot, isDirectory: true).appendingPathComponent("icons", isDirectory: true)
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
        self.coreStatus = initResult.coreStatus
        self.sysProxyStatus = initResult.sysproxyStatus
        self.traySnapshot = initResult.traySnapshot
        self.loginItemController = LoginItemController(allowRealService: initResult.capabilities.allowLoginItem)
        self.loginItemSnapshot = loginItemController.currentSnapshot()
        if !initResult.settings.privacyMode, !initResult.settings.controllerUrl.isEmpty {
            self.externalControllerInput = initResult.settings.controllerUrl
        }
        applySettings(initResult.settings, forceAppearanceRefresh: true, forceLanguageRefresh: true)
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

    /// Unified settings application entry point shared by `bootstrap`, `settingsChanged`,
    /// `patchSettings`, and `refreshAll` so privacy, language, and appearance updates stay atomic.
    public func applySettings(
        _ updated: AppSettings,
        forceAppearanceRefresh: Bool = false,
        forceLanguageRefresh: Bool = false
    ) {
        let prev = settings
        let prevPrivacy = prev?.privacyMode
        let prevLanguage = prev?.language
        let appearanceDiffered = forceAppearanceRefresh
            || prev == nil
            || prev?.appearanceMode != updated.appearanceMode
            || prev?.themeId != updated.themeId
            || prev?.accentId != updated.accentId
            || prev?.chartPaletteId != updated.chartPaletteId
            || prev?.vibrancy != updated.vibrancy

        self.settings = updated

        if prevPrivacy != nil && prevPrivacy != updated.privacyMode {
            shellCoordinator.iconLoader.invalidateForPrivacyToggle()
            if updated.privacyMode {
                clearSensitiveUIState()
                sessionStore.scrubForPrivacy()
            }
            workspaceStore.notifyPrivacyChanged(enabled: updated.privacyMode)
        } else if updated.privacyMode {
            clearSensitiveUIState()
            sessionStore.scrubForPrivacy()
        }

        if forceLanguageRefresh || (prevLanguage != nil && prevLanguage != updated.language) {
            workspaceStore.notifyLanguageChanged(updated.language)
            onLanguageChanged?(updated.language)
        }

        if appearanceDiffered {
            let req = WindowAppearanceRequest(
                appearanceMode: updated.appearanceMode,
                themeId: updated.themeId,
                vibrancy: updated.vibrancy,
                accentId: updated.accentId,
                chartPaletteId: updated.chartPaletteId
            )
            appearanceController.applyWindowAppearance(req, to: nil)
            onAppearanceChanged?(req)
        }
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
            applySettings(updated, forceAppearanceRefresh: appearanceChanged)
            if let loginIntent {
                loginItemSnapshot = loginItemController.applyDesired(loginIntent)
            }
        case .traySnapshotUpdated(let snapshot):
            traySnapshot = snapshot
            onTraySnapshotChanged?(snapshot)
        case .iconCacheInvalidated(let epoch):
            shellCoordinator.iconLoader.invalidateForCoreEpoch(epoch)
        case .shutdownVetoed(let reason, _, _):
            shutdownVetoReason = reason
            activePage = "repair"
            workspaceStore.transition(to: .repair)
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
            applySettings(loadedSettings)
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
                workspaceStore.transition(to: .repair)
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
                workspaceStore.transition(to: .repair)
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

    public func testExternalController(discovered: Bool = false) async {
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
                    discovered: discovered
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

    public func patchSettings(_ patch: [String: JSONValue], discovered: Bool = false) async {
        guard let rev = settings?.revision else { return }
        bannerError = nil
        let enablingPrivacy = patch["privacyMode"]?.boolValue == true
        if enablingPrivacy {
            // Immediately invalidate sensitive transient state before awaiting IPC commit
            shellCoordinator.iconLoader.invalidateForPrivacyToggle()
            clearSensitiveUIState()
            sessionStore.scrubForPrivacy()
            workspaceStore.notifyPrivacyChanged(enabled: true)
        }
        do {
            let updated = try await client.saveSettings(
                SaveSettingsParams(patch: patch, revision: rev, discovered: discovered)
            )
            applySettings(updated)
        } catch let err as PicoFFIError {
            bannerError = err.localizedMessage(language: language, privacyMode: privacyMode)
            // Reconcile against authoritative core settings on failure so UI cannot drift
            if let latest = try? await client.getSettings() {
                applySettings(latest, forceAppearanceRefresh: true)
            }
        } catch {
            if let latest = try? await client.getSettings() {
                applySettings(latest, forceAppearanceRefresh: true)
            }
        }
    }

    public func togglePrivacyMode() async {
        await patchSettings(["privacyMode": .bool(!privacyMode)])
    }
}
