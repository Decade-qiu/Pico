import AppKit
import SwiftUI

/// Extracted M1 Core Status, Repair, Import, Appearance & Diagnostics console.
/// Always reachable from the View menu, shutdown veto recovery, PAC conflict alerts, and Settings/Repair route.
public struct CoreStatusView: View {
    @ObservedObject var model: PicoAppModel
    let coordinator: WindowCoordinator

    @State private var showAboutSheet = false

    public init(model: PicoAppModel, coordinator: WindowCoordinator) {
        self.model = model
        self.coordinator = coordinator
    }

    public var body: some View {
        let s = model.strings
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                headerBar(s: s)
                alertBanners(s: s)

                HStack(alignment: .top, spacing: 16) {
                    coreStatusCard(s: s)
                    sysProxyAndTunCard(s: s)
                }

                actionsCard(s: s)
                appearanceAndPrivacyCard(s: s)
                diagnosticsCard(s: s)
            }
            .padding(20)
        }
        .sheet(isPresented: $showAboutSheet) {
            VStack(alignment: .leading, spacing: 12) {
                Text(s.t("action.about"))
                    .font(.title2.bold())
                Text(s.t("about.body"))
                    .font(.body)
                if let ver = model.coreStatus?.version {
                    Text("Mihomo \(ver) · ABI v1")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                HStack {
                    Spacer()
                    Button("OK") { showAboutSheet = false }
                        .keyboardShortcut(.defaultAction)
                }
            }
            .padding(24)
            .frame(width: 380)
        }
    }

    @ViewBuilder
    private func headerBar(s: PicoStrings) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(s.t("menu.openRepair"))
                    .font(.title2.bold())
                HStack(spacing: 8) {
                    Label(
                        model.capabilities.isolated ? s.t("badge.simulated") : s.t("badge.production"),
                        systemImage: model.capabilities.isolated ? "shield.lefthalf.filled" : "checkmark.shield"
                    )
                    .font(.caption.weight(.medium))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(
                        (model.capabilities.isolated ? Color.orange : Color.green).opacity(0.16),
                        in: Capsule()
                    )

                    if model.privacyMode {
                        Label(s.t("badge.privacy"), systemImage: "eye.slash")
                            .font(.caption.weight(.medium))
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(Color.purple.opacity(0.16), in: Capsule())
                    }
                }
            }
            Spacer()
            Button {
                Task { await model.refreshAll() }
            } label: {
                Label(s.t("action.refresh"), systemImage: "arrow.clockwise")
            }
            .disabled(model.isBusyAction)

            Button {
                _ = model.shellCoordinator.openDataDirectory(at: model.dataRoot)
            } label: {
                Label(s.t("action.openDataDir"), systemImage: "folder")
            }

            Button {
                showAboutSheet = true
            } label: {
                Image(systemName: "info.circle")
            }
            .accessibilityLabel(s.t("action.about"))
        }
    }

    @ViewBuilder
    private func alertBanners(s: PicoStrings) -> some View {
        if let notice = model.slowWriteNotice {
            bannerBox(text: notice, tint: .blue, icon: "hourglass")
        }
        if let err = model.bannerError {
            bannerBox(text: err, tint: .red, icon: "exclamationmark.triangle.fill")
        }
        if let veto = model.shutdownVetoReason {
            VStack(alignment: .leading, spacing: 8) {
                bannerBox(
                    text: "\(s.t("warning.shutdownVeto")) (\(model.privacyMode ? "restore_required" : veto))",
                    tint: .red,
                    icon: "hand.raised.fill"
                )
                HStack(spacing: 10) {
                    Button(s.t("action.restoreSysproxy")) {
                        Task { await model.restoreSystemProxy() }
                    }
                    .buttonStyle(.borderedProminent)
                    Button(s.t("action.refresh")) {
                        Task { await model.refreshAll() }
                    }
                    Button(s.t("action.openDataDir")) {
                        _ = model.shellCoordinator.openDataDirectory(at: model.dataRoot)
                    }
                }
            }
        }
        if model.coreStatus?.statisticsOffline == true {
            bannerBox(text: s.t("label.statsOffline"), tint: .orange, icon: "chart.bar.xaxis")
        }
        if model.coreStatus?.source == .unconfigured {
            bannerBox(text: s.t("warning.unconfigured"), tint: .secondary, icon: "sparkles")
        }
        if let conflict = model.sysProxyStatus?.conflict, conflict.kind == "ambiguous_recovery" {
            VStack(alignment: .leading, spacing: 8) {
                bannerBox(text: s.t("warning.ambiguousRecovery"), tint: .orange, icon: "exclamationmark.shield.fill")
                HStack(spacing: 10) {
                    Button(s.t("action.forceRestoreOriginal")) {
                        Task { await model.restoreSystemProxy(forceRestoreAmbiguous: true) }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(model.isBusyAction)

                    Button(s.t("action.keepExternalProxy")) {
                        Task { await model.restoreSystemProxy(forceRestoreAmbiguous: false) }
                    }
                    .disabled(model.isBusyAction)
                }
            }
        }
        if let conflict = model.sysProxyStatus?.conflict, conflict.kind == "pac_conflict" {
            VStack(alignment: .leading, spacing: 8) {
                bannerBox(text: s.t("warning.pacConfirm"), tint: .orange, icon: "network.badge.shield.half.filled")
                HStack(spacing: 10) {
                    if let token = conflict.confirmToken {
                        Button(s.t("action.confirmPac")) {
                            Task { await model.toggleSystemProxy(confirmToken: token) }
                        }
                        .buttonStyle(.borderedProminent)
                    }
                    Button(s.t("action.cancelPac")) {
                        Task { await model.cancelPacConfirmation() }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func bannerBox(text: String, tint: Color, icon: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon)
                .foregroundStyle(tint)
            Text(text)
                .font(.callout)
                .textSelection(.enabled)
            Spacer()
        }
        .padding(10)
        .background(tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder
    private func coreStatusCard(s: PicoStrings) -> some View {
        GroupBox(s.t("section.core")) {
            VStack(alignment: .leading, spacing: 8) {
                infoRow(s.t("label.source"), model.coreStatus?.source.rawValue ?? "—")
                infoRow(s.t("label.version"), model.coreStatus?.version ?? "—")
                infoRow(s.t("label.port"), s.formatHostPort(model.coreStatus?.port, privacyMode: model.privacyMode))
                infoRow(
                    s.t("label.generation"),
                    "gen \(model.coreStatus?.generation ?? 0) · seq \(model.coreStatus?.seq ?? 0)"
                )
                infoRow(
                    s.t("label.stats"),
                    (model.coreStatus?.statisticsOffline ?? false) ? s.t("label.statsOffline") : s.t("label.statsOnline")
                )
                infoRow(s.t("label.dataRoot"), s.redactPath(model.dataRoot, privacyMode: model.privacyMode))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }

    @ViewBuilder
    private func sysProxyAndTunCard(s: PicoStrings) -> some View {
        GroupBox(s.t("section.sysproxy")) {
            VStack(alignment: .leading, spacing: 8) {
                let sp = model.sysProxyStatus
                infoRow(
                    s.t("label.sysproxy"),
                    "\(sp?.state.rawValue ?? "—")\(sp?.simulated == true ? " (sim)" : "")"
                )
                infoRow(
                    s.t("label.mode"),
                    model.traySnapshot?.backendMode ?? "Rule"
                )
                let tun = model.coreStatus?.tun
                infoRow(
                    s.t("label.tun"),
                    "\(tun?.service ?? "—") · \(tun?.active == true ? "ON" : "OFF")\(tun?.simulated == true ? " (sim)" : "")"
                )
                Divider()
                HStack(spacing: 8) {
                    let spActive = sp?.state == .active && (sp?.osMatchesPico ?? false)
                    Button(spActive ? s.t("action.disableSysproxy") : s.t("action.enableSysproxy")) {
                        Task { await model.toggleSystemProxy() }
                    }
                    .disabled(model.isBusyAction || !(sp?.canEnable ?? false || spActive))

                    Button(s.t("action.restoreSysproxy")) {
                        Task { await model.restoreSystemProxy() }
                    }
                    .disabled(model.isBusyAction)
                }

                HStack(spacing: 6) {
                    ForEach(["Rule", "Direct", "Global"], id: \.self) { mode in
                        let selected = (model.traySnapshot?.backendMode ?? "Rule").caseInsensitiveCompare(mode) == .orderedSame
                        Button(mode) {
                            Task { await model.selectMode(mode) }
                        }
                        .buttonStyle(.bordered)
                        .tint(selected ? .accentColor : .secondary)
                        .disabled(model.isBusyAction || !(model.traySnapshot?.canControl ?? false))
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }

    @ViewBuilder
    private func actionsCard(s: PicoStrings) -> some View {
        GroupBox(s.t("section.actions")) {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 10) {
                    Button(s.t("action.importLocal")) {
                        let expectedGen = model.coreStatus?.generation ?? 0
                        Task {
                            if let url = await model.shellCoordinator.pickLocalYAMLFile(
                                title: s.t("action.importLocal"),
                                attachedTo: coordinator.window
                            ) {
                                await model.importLocalProfile(from: url, expectedGeneration: expectedGen)
                            }
                        }
                    }
                    .disabled(model.isBusyAction)

                    Button(s.t("action.activateDraft")) {
                        Task { await model.activateDraft() }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(model.isBusyAction || model.coreStatus?.draft == nil)

                    Button(s.t("action.restartCore")) {
                        Task { await model.restartCoreOnly() }
                    }
                    .disabled(model.isBusyAction || model.coreStatus?.source != .managed)

                    Button((model.traySnapshot?.paused ?? false) ? s.t("action.resume") : s.t("action.pause")) {
                        Task { await model.togglePause() }
                    }
                }

                Divider()

                if model.privacyMode {
                    HStack(spacing: 8) {
                        Image(systemName: "eye.slash")
                            .foregroundStyle(.secondary)
                        Text(s.t("privacy.externalRedacted"))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                } else {
                    HStack(spacing: 8) {
                        TextField("http://127.0.0.1:9090", text: $model.externalControllerInput)
                            .textFieldStyle(.roundedBorder)
                            .frame(maxWidth: 260)
                        SecureField("Secret", text: $model.externalSecretInput)
                            .textFieldStyle(.roundedBorder)
                            .frame(maxWidth: 160)
                        Button(s.t("action.testExternal")) {
                            Task { await model.testExternalController() }
                        }
                        if let res = model.externalTestResult {
                            Text(res)
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }

    @ViewBuilder
    private func appearanceAndPrivacyCard(s: PicoStrings) -> some View {
        GroupBox(s.t("section.appearance")) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 16) {
                    Picker(s.t("language.zh"), selection: Binding(
                        get: { model.language },
                        set: { lang in Task { await model.patchSettings(["language": .string(lang)]) } }
                    )) {
                        Text(s.t("language.zh")).tag("zh")
                        Text(s.t("language.en")).tag("en")
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 160)

                    Picker("", selection: Binding(
                        get: { model.settings?.appearanceMode ?? "system" },
                        set: { mode in Task { await model.patchSettings(["appearanceMode": .string(mode)]) } }
                    )) {
                        Text(s.t("appearance.system")).tag("system")
                        Text(s.t("appearance.light")).tag("light")
                        Text(s.t("appearance.dark")).tag("dark")
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 240)

                    Toggle(s.t("privacy.toggle"), isOn: Binding(
                        get: { model.privacyMode },
                        set: { on in Task { await model.patchSettings(["privacyMode": .bool(on)]) } }
                    ))
                }

                Divider()

                HStack(spacing: 12) {
                    Toggle(s.t("loginItem.enabled"), isOn: Binding(
                        get: { model.settings?.autoStart ?? false },
                        set: { on in Task { await model.patchSettings(["autoStart": .bool(on)]) } }
                    ))
                    if let li = model.loginItemSnapshot {
                        Text(li.simulated ? s.t("loginItem.simulated") : li.authState.rawValue)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(6)
        }
    }

    @ViewBuilder
    private func diagnosticsCard(s: PicoStrings) -> some View {
        GroupBox(s.t("section.diagnostics")) {
            let lines = model.coreStatus?.diagnostics ?? []
            if lines.isEmpty {
                Text(s.t("status.noDiagnostics"))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(6)
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                        Text(model.privacyMode ? "[redacted]" : line)
                            .font(.system(.caption, design: .monospaced))
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(6)
            }
        }
    }

    @ViewBuilder
    private func infoRow(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label)
                .foregroundStyle(.secondary)
                .frame(width: 130, alignment: .leading)
            Text(value)
                .font(.body.monospacedDigit())
                .textSelection(.enabled)
            Spacer()
        }
    }
}
