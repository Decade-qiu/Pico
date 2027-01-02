import SwiftUI

struct ConnectionSettingsView: View {
    @ObservedObject var model: PicoAppModel
    let coordinator: WindowCoordinator
    let settings: AppSettings
    @Environment(\.picoTheme) private var theme
    @State private var geo: JSONValue?
    @State private var port = ""
    @State private var guardInterval = 30
    @State private var bypass = ""
    @State private var delayURL = ""
    @State private var discovered: [DiscoveredBackend] = []
    @State private var discoveredURL: String?
    @State private var confirm: CoreAction?
    private var s: PicoStrings { model.strings }
    private var managed: Bool { model.coreStatus?.source == .managed }

    private enum CoreAction {
        case leave(Bool)
        case tun(TunAction)
        case resetBypass

        var key: String {
            switch self {
            case .leave(let resume): return resume ? "core.return" : "core.stop"
            case .tun(let action): return "tun." + action.rawValue
            case .resetBypass: return "sysproxy.resetBypass"
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            coreGroup
            if !managed && !model.privacyMode { externalGroup }
            proxyGroup
            if let tun = model.coreStatus?.tun { tunGroup(tun) }
            latencyGroup
        }
        .disabled(model.isBusyAction)
        .onAppear {
            guardInterval = Int(settings.sysproxyGuardIntervalSec)
            resetFields()
        }
        .onChange(of: model.privacyMode) { _, _ in resetFields() }
        .onChange(of: settings.sysproxyBypass) { _, values in
            bypass = model.privacyMode ? "" : values.joined(separator: "\n")
        }
        .onChange(of: model.coreStatus?.port) { _, next in
            port = model.privacyMode ? "" : next.map(String.init) ?? ""
        }
        .onDisappear { model.clearSensitiveUIState() }
        .task { geo = try? await model.client.getGeoStatus() }
        .confirmationDialog(confirm.map { s.t($0.key) } ?? "", isPresented: Binding(
            get: { confirm != nil }, set: { if !$0 { confirm = nil } }
        ), titleVisibility: .visible, presenting: confirm) { selection in
            Button(s.t(selection.key)) {
                perform { generation in
                    switch selection {
                    case .leave(let resume):
                        _ = try await model.client.leaveManagedCore(generation: generation, resume: resume)
                    case .tun(let action):
                        _ = try await model.client.manageTun(action: action, generation: generation)
                    case .resetBypass:
                        _ = try await model.client.resetSysproxyBypass(generation: generation)
                    }
                }
            }
        }
    }

    private func resetFields() {
        discovered = []
        discoveredURL = nil
        model.clearSensitiveUIState()
        if !settings.controllerUrl.isEmpty && !model.privacyMode { model.externalControllerInput = settings.controllerUrl }
        bypass = model.privacyMode ? "" : settings.sysproxyBypass.joined(separator: "\n")
        port = model.privacyMode ? "" : model.coreStatus?.port.map(String.init) ?? ""
        delayURL = model.privacyMode ? "" : settings.delayTestUrl
    }

    private func perform(_ operation: @escaping @MainActor (UInt64) async throws -> Void) {
        guard let generation = model.coreStatus?.generation, !model.isBusyAction else { return }
        model.isBusyAction = true
        model.bannerError = nil
        Task {
            defer { model.isBusyAction = false }
            do {
                try await operation(generation)
                await model.refreshAll()
            } catch let error as PicoFFIError {
                model.bannerError = error.localizedMessage(language: model.language, privacyMode: model.privacyMode)
            } catch {
                model.bannerError = s.t("monitor.error")
            }
        }
    }

    private func set(_ key: String, _ value: JSONValue) {
        Task { await model.patchSettings([key: value]) }
    }

    private func control(_ key: String, disabled: Bool = false, action: @escaping () -> Void) -> some View {
        PicoToolbarPill(disabled: disabled, action: action) { Text(s.t(key)).lineLimit(1) }
    }

    private var coreGroup: some View {
        let core = model.coreStatus
        let title = s.t("core.title") + (core?.version.isEmpty == false ? "  " + (core?.version ?? "") : "")
        return VStack(spacing: 8) {
            SettingsGroup(title) {
                SettingsRow(s.t(managed ? "core.active" : (core?.source == .external ? "core.external" : "core.inactive"))) {
                    if managed {
                        Text(s.formatHostPort(core?.port, privacyMode: model.privacyMode))
                            .font(PicoTypography.code).foregroundStyle(theme.accent.color)
                        control("core.restart") { Task { await model.restartCoreOnly() } }
                        if core?.canReturn == true { control("core.return") { confirm = .leave(true) } }
                        control("core.stop") { confirm = .leave(false) }
                    } else {
                        control("menu.openRepair") { coordinator.switchPage(to: .repair) }
                    }
                }
                if managed, !model.privacyMode {
                    SettingsRow(s.t("core.portLabel")) {
                        TextField("", text: $port).textFieldStyle(.roundedBorder)
                            .multilineTextAlignment(.trailing).frame(width: 96)
                        control("core.applyPort", disabled: UInt16(port) == nil || UInt16(port) == core?.port || UInt16(port) == 0) {
                            guard let next = UInt16(port), next > 0 else { return }
                            perform { generation in _ = try await model.client.restartCore(generation: generation, port: next) }
                        }
                    }
                }
                SettingsRow(s.t("core.processPref")) {
                    PicoSegmentedControl(options: [
                        PicoSegmentedOption(value: "always", label: s.t("core.processAlways")),
                        PicoSegmentedOption(value: "profile", label: s.t("core.processFollowProfile"))
                    ], selection: settings.coreFindProcessMode) { set("coreFindProcessMode", .string($0)) }
                }
                SettingsRow(s.t("core.geoTitle"), detail: geoDescription, last: true) {
                    control("core.geoUpdate", disabled: geo?["canUpdate"]?.boolValue != true) {
                        perform { generation in geo = try await model.client.updateGeo(generation: generation) }
                    }
                }
            }
            DisclosureGroup(s.t("section.diagnostics") + "  \(core?.diagnostics.count ?? 0) / 12") {
                VStack(alignment: .leading, spacing: 6) {
                    if !model.privacyMode {
                        ForEach(Array((core?.diagnostics ?? []).enumerated()), id: \.offset) { _, line in
                            Text(line).font(PicoTypography.codeMicro).textSelection(.enabled)
                        }
                    }
                    Button(s.t("menu.openRepair")) { coordinator.switchPage(to: .repair) }.buttonStyle(.link)
                }
                .padding(10).frame(maxWidth: .infinity, alignment: .leading)
            }
            .font(PicoTypography.bodyMedium)
            .padding(12).background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 14))
        }
    }

    private var geoDescription: String? {
        geo?["files"]?.arrayValue?.compactMap { file in
            guard let name = file["name"]?.stringValue, let size = file["bytes"]?.uint64Value else { return nil }
            return name + " · " + TrafficFormatters.formatBytes(size)
        }.joined(separator: "    ")
    }

    private var externalGroup: some View {
        SettingsGroup(s.t("settings.section.connection")) {
            SettingsRow(s.t("settings.controllerUrl")) {
                TextField("", text: $model.externalControllerInput).textFieldStyle(.roundedBorder).frame(maxWidth: 265)
                control("settings.scan") {
                    let privacy = model.workspaceStore.privacyGeneration
                    perform { _ in
                        let results = try await model.client.discoverControllers()
                        guard !model.privacyMode, privacy == model.workspaceStore.privacyGeneration else { return }
                        discovered = results
                    }
                }
            }
            ForEach(discovered, id: \.controllerUrl) { backend in
                SettingsRow(backend.name, detail: backend.controllerUrl) {
                    control("settings.fillConfig", disabled: backend.unixOnly) {
                        model.externalControllerInput = backend.controllerUrl
                        model.externalSecretInput = ""
                        discoveredURL = backend.controllerUrl
                    }
                }
            }
            SettingsRow(s.t("settings.secret"), detail: model.externalTestResult, last: true) {
                SecureField("", text: $model.externalSecretInput).textFieldStyle(.roundedBorder).frame(maxWidth: 190)
                control("settings.testConn") {
                    Task { await model.testExternalController(discovered: discoveredURL == model.externalControllerInput) }
                }
                control("settings.save", disabled: model.externalControllerInput.isEmpty) {
                    Task {
                        guard !model.privacyMode else { return }
                        await model.patchSettings(["controllerUrl": .string(model.externalControllerInput),
                                                   "secret": .string(model.externalSecretInput)],
                                                  discovered: discoveredURL == model.externalControllerInput)
                        model.externalSecretInput = ""
                    }
                }
            }
        }
    }

    private var proxyGroup: some View {
        let status = model.sysProxyStatus
        let active = status?.state == .active && status?.osMatchesPico == true
        let conflict = status?.state == .needsRepair || status?.state == .externalModified || status?.conflict != nil
        return SettingsGroup(s.t("sysproxy.title")) {
            SettingsRow(s.t("sysproxy.status." + (status?.state.rawValue ?? "unsupported")),
                        detail: status?.simulated == true ? s.t("sysproxy.simBadge") : nil) {
                if active, !model.privacyMode {
                    Text(s.formatHostPort(status?.activePort, privacyMode: false)).font(PicoTypography.code).foregroundStyle(theme.accent.color)
                    Text(status?.serviceName ?? "").foregroundStyle(theme.labelSecondary.color)
                }
                if conflict {
                    control("menu.openRepair") { coordinator.switchPage(to: .repair) }
                } else {
                    PicoSwitch(isOn: Binding(get: { active }, set: { _ in Task { await model.toggleSystemProxy() } }),
                               disabled: !active && status?.canEnable != true)
                }
            }
            SettingsRow(s.t("sysproxy.guard")) {
                PicoSwitch(isOn: Binding(get: { settings.sysproxyGuard }, set: { set("sysproxyGuard", .bool($0)) }))
            }
            if settings.sysproxyGuard {
                SettingsRow(s.t("sysproxy.guardInterval")) {
                    PicoSegmentedControl(options: [15, 30, 60, 120].map { PicoSegmentedOption(value: $0, label: "\($0)s") },
                                         selection: guardInterval, compact: true) { guardInterval = $0 }
                    TextField("", value: $guardInterval, format: .number).textFieldStyle(.roundedBorder).frame(width: 54)
                    control("settings.save", disabled: !(10...300).contains(guardInterval) || guardInterval == Int(settings.sysproxyGuardIntervalSec)) {
                        set("sysproxyGuardIntervalSec", .int(Int64(guardInterval)))
                    }
                }
            }
            SettingsRow(s.t("sysproxy.autoEnable"), last: model.privacyMode) {
                PicoSwitch(isOn: Binding(get: { settings.sysproxyAutoEnable }, set: { set("sysproxyAutoEnable", .bool($0)) }))
            }
            if !model.privacyMode {
                SettingsRow(s.t("sysproxy.bypass"), last: true) {
                    control("sysproxy.resetBypass") { confirm = .resetBypass }
                    control("sysproxy.saveBypass") {
                        let values = bypass.split(whereSeparator: { $0.isNewline || $0 == "," })
                            .map { JSONValue.string($0.trimmingCharacters(in: .whitespaces)) }
                        set("sysproxyBypass", .array(values))
                    }
                }
                TextEditor(text: $bypass).font(PicoTypography.code)
                    .scrollContentBackground(.hidden).padding(6).frame(height: 66)
                    .background(theme.surfaceControl.color, in: RoundedRectangle(cornerRadius: 8))
                    .padding(.horizontal, 16).padding(.bottom, 12)
            }
        }
    }

    private func tunGroup(_ tun: TunStatus) -> some View {
        SettingsGroup(s.t("tun.title")) {
            SettingsRow(s.t(tun.active ? "tun.on" : "tun.off"), detail: s.t("tun.scope")) {
                PicoSwitch(isOn: Binding(get: { tun.active }, set: { confirm = .tun($0 ? .enable : .disable) }),
                           disabled: !tun.active && (!managed || tun.service != "ready"))
            }
            SettingsRow(s.t("tun.service"), detail: tun.simulated ? s.t("tun.sim") : tun.service, last: true) {
                control("tun.check") {
                    perform { generation in _ = try await model.client.manageTun(action: .check, generation: generation) }
                }
                if tun.service == "missing" {
                    control("tun.install") { confirm = .tun(.install) }
                } else {
                    control("tun.repair", disabled: tun.active) { confirm = .tun(.repair) }
                    control("tun.uninstall", disabled: tun.active) { confirm = .tun(.uninstall) }
                }
            }
        }
    }

    private var latencyGroup: some View {
        SettingsGroup(s.t("settings.section.proxies")) {
            if !model.privacyMode {
                SettingsRow(s.t("settings.delayTestUrl")) {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            TextField("", text: $delayURL).textFieldStyle(.roundedBorder).frame(width: 230)
                            control("settings.save", disabled: delayURL.isEmpty) { set("delayTestUrl", .string(delayURL)) }
                        }
                        HStack {
                            Button("Google 204") { setPreset("http://www.gstatic.com/generate_204") }
                            Button("Cloudflare 204") { setPreset("https://cp.cloudflare.com/generate_204") }
                        }.buttonStyle(.link)
                    }
                }
            }
            SettingsRow(s.t("settings.delayTimeout"), last: true) {
                PicoSegmentedControl(options: [UInt32(3000), 5000, 8000].map {
                    PicoSegmentedOption(value: $0, label: "\($0) ms")
                }, selection: settings.delayTestTimeoutMs) { set("delayTestTimeoutMs", .uint(UInt64($0))) }
            }
        }
    }

    private func setPreset(_ url: String) {
        delayURL = url
        set("delayTestUrl", .string(url))
    }
}
