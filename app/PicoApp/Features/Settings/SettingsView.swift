import SwiftUI

enum SettingsTab: String, CaseIterable {
    case general, connection, menubar, appearance, storage

    init(saved: String?) {
        self = saved == "core" ? .connection : Self(rawValue: saved ?? "") ?? .general
    }
}

struct SettingsView: View {
    @ObservedObject var model: PicoAppModel
    let coordinator: WindowCoordinator
    @Environment(\.picoTheme) private var theme
    @State private var tab: SettingsTab

    init(model: PicoAppModel, coordinator: WindowCoordinator) {
        self.model = model
        self.coordinator = coordinator
        _tab = State(initialValue: SettingsTab(saved: model.sessionStore.currentSession()?.settingsTab))
    }

    var body: some View {
        let s = model.strings
        VStack(spacing: 0) {
            PicoUnifiedTopbar(title: s.t("nav.settings"), sidebarCollapsed: model.workspaceStore.isSidebarCollapsed) {
                EmptyView()
            } rightContent: {
                Spacer(minLength: 0)
                PicoSegmentedControl(
                    options: SettingsTab.allCases.map { PicoSegmentedOption(value: $0, label: s.t("settings.tab." + $0.rawValue)) },
                    selection: tab
                ) { next in
                    tab = next
                    model.sessionStore.updateSession { $0.settingsTab = next.rawValue }
                }
                .fixedSize()
                Spacer(minLength: 0)
                connectionBadge
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    if let error = model.bannerError {
                        Text(model.privacyMode ? s.t("monitor.failed") : error)
                            .font(PicoTypography.control).foregroundStyle(theme.statusDanger.color)
                    }
                    if let settings = model.settings {
                        switch tab {
                        case .general: general(settings)
                        case .connection: ConnectionSettingsView(model: model, coordinator: coordinator, settings: settings)
                        case .menubar: MenuBarSettingsView(model: model, settings: settings.monitor)
                        case .appearance: appearance(settings)
                        case .storage: StorageSettingsView(model: model, settings: settings)
                        }
                    }
                }
                .frame(maxWidth: 668, alignment: .leading)
                .padding(.horizontal, 20).padding(.vertical, 24)
                .frame(maxWidth: .infinity)
            }
            .id(tab)
        }
        .foregroundStyle(theme.labelPrimary.color)
    }

    private var connectionBadge: some View {
        let connected = model.traySnapshot?.connected == true
        let mode = TrafficFormatters.normalizeRoutingMode(model.traySnapshot?.backendMode ?? "").display
        let text = model.strings.t(connected ? "settings.status.connected" : "settings.status.disconnected")
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 5) {
                Circle().frame(width: 6, height: 6)
                Text(connected ? "\(text) · \(mode)" : text).fixedSize()
            }
            Circle().frame(width: 6, height: 6)
        }
        .font(PicoTypography.micro.weight(.medium))
        .padding(.horizontal, 9).padding(.vertical, 4)
        .foregroundStyle(connected ? theme.statusOk.color : theme.labelSecondary.color)
        .background(connected ? theme.statusOkSoft.color : theme.surfaceControl.color, in: Capsule())
        .help(text)
    }

    private func set(_ key: String, _ value: JSONValue) {
        Task { await model.patchSettings([key: value]) }
    }

    private func general(_ settings: AppSettings) -> some View {
        let s = model.strings
        return SettingsGroup(s.t("settings.section.general")) {
            SettingsRow(s.t("settings.language")) {
                PicoSegmentedControl(options: [
                    PicoSegmentedOption(value: "zh", label: "简体中文"),
                    PicoSegmentedOption(value: "en", label: "English")
                ], selection: model.language) { set("language", .string($0)) }
            }
            SettingsRow(s.t("settings.autoStart")) {
                PicoSwitch(isOn: Binding(get: { settings.autoStart }, set: { set("autoStart", .bool($0)) }))
            }
            SettingsRow(s.t("settings.privacyMode")) {
                PicoSwitch(isOn: Binding(get: { settings.privacyMode }, set: { set("privacyMode", .bool($0)) }))
            }
            SettingsRow(s.t("settings.refreshInterval"), last: true) {
                PicoSegmentedControl(
                    options: [UInt32(1), 3, 5, 15, 0].map {
                        PicoSegmentedOption(value: $0, label: $0 == 0 ? s.t("filter.manual") : "\($0)s")
                    },
                    selection: settings.overviewRefreshSec, monospaced: true
                ) { set("overviewRefreshSec", .uint(UInt64($0))) }
                .help(s.t("settings.refreshIntervalDesc"))
            }
        }
    }

    @ViewBuilder
    private func appearance(_ settings: AppSettings) -> some View {
        let s = model.strings
        SettingsGroup(s.t("appearance.section.mode")) {
            SettingsRow(s.t("appearance.mode")) {
                PicoSegmentedControl(options: ["system", "light", "dark"].map {
                    PicoSegmentedOption(value: $0, label: s.t("appearance.mode." + $0))
                }, selection: settings.appearanceMode) { set("appearanceMode", .string($0)) }
            }
            SettingsRow(s.t("appearance.vibrancy")) {
                PicoSegmentedControl(options: ["auto", "on", "off"].map {
                    PicoSegmentedOption(value: $0, label: s.t("appearance.vibrancy." + $0))
                }, selection: settings.vibrancy) { set("vibrancy", .string($0)) }
            }
            SettingsRow(s.t("appearance.accent"), last: true) {
                HStack(spacing: 6) {
                    ForEach(["blue", "sky", "indigo", "purple", "pink", "orange", "green", "graphite"], id: \.self) { id in
                        let color = PicoThemePalette.resolve(mode: settings.appearanceMode, accentId: id, systemDark: theme.isDark).accent.color
                        Button { set("accentId", .string(id)) } label: {
                            Circle().fill(color).frame(width: 20, height: 20)
                                .overlay(Circle().stroke(settings.accentId == id ? color : .clear, lineWidth: 1.5).padding(-3))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(s.t("appearance.accent." + id))
                        .help(s.t("appearance.accent." + id))
                    }
                }
            }
        }

        VStack(alignment: .leading, spacing: 8) {
            Text(s.t("appearance.section.theme")).font(PicoTypography.section).padding(.leading, 4)
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 10) {
                ForEach(["native", "oled", "graphite", "paper"], id: \.self) { id in
                    themePreview(id, active: id == settings.themeId)
                }
            }
        }

        SettingsGroup(s.t("appearance.section.chart")) {
            ForEach(["classic", "blueGreen", "cyanOrange", "violetTeal", "tealRose", "slateAmber", "oliveCopper", "indigoSand"], id: \.self) { id in
                let palette = PicoThemePalette.resolve(chartPaletteId: id, systemDark: theme.isDark)
                Button { set("chartPaletteId", .string(id)) } label: {
                    SettingsRow(s.t("appearance.chart." + id), last: id == "indigoSand") {
                        Capsule().fill(palette.metricDown.color).frame(width: 40, height: 6)
                        Capsule().fill(palette.metricUp.color).frame(width: 40, height: 6)
                        Circle().fill(id == settings.chartPaletteId ? theme.accent.color : theme.rankTrack.color)
                            .frame(width: 8, height: 8)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        Button(s.t("appearance.reset")) {
            Task { await model.patchSettings(["appearanceMode": .string("system"), "themeId": .string("native"),
                                              "accentId": .string("blue"), "vibrancy": .string("auto"), "chartPaletteId": .string("classic")]) }
        }
        .buttonStyle(.link)
    }

    private func themePreview(_ id: String, active: Bool) -> some View {
        let pal = PicoThemePalette.resolve(mode: id == "oled" ? "dark" : "light", themeId: id)
        return Button {
            var patch: [String: JSONValue] = ["themeId": .string(id)]
            if id == "oled" { patch["appearanceMode"] = .string("dark") }
            if id == "paper" { patch["appearanceMode"] = .string("light") }
            Task { await model.patchSettings(patch) }
        } label: {
            VStack(spacing: 8) {
                HStack(spacing: 8) {
                    pal.surfaceSidebar.color.frame(width: 100)
                    VStack(alignment: .leading, spacing: 5) {
                        Capsule().fill(pal.metricDown.color).frame(width: 146, height: 6)
                        Capsule().fill(pal.metricUp.color).frame(width: 100, height: 6)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: 48)
                .background(pal.surfaceCanvas.color)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                HStack {
                    Text(model.strings.t("appearance.theme." + id)).font(PicoTypography.control)
                    Spacer()
                    Circle().fill(pal.accent.color).frame(width: 10, height: 10)
                }
            }
            .padding(12).background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(active ? theme.accent.color : theme.separator.color, lineWidth: active ? 1.5 : 0.5))
        }
        .buttonStyle(.plain)
    }
}

struct SettingsGroup<Content: View>: View {
    @Environment(\.picoTheme) private var theme
    let title: String
    let content: Content
    let actions: AnyView?

    init(_ title: String, actions: AnyView? = nil, @ViewBuilder content: () -> Content) {
        self.title = title
        self.actions = actions
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(title).font(PicoTypography.section)
                Spacer()
                actions
            }
            .font(PicoTypography.control)
            .padding(.horizontal, 4)
            VStack(spacing: 0) { content }
                .frame(maxWidth: .infinity)
                .background(theme.surfaceCard.color)
                .clipShape(RoundedRectangle(cornerRadius: 14))
        }
    }
}

struct SettingsRow<Content: View>: View {
    @Environment(\.picoTheme) private var theme
    let title: String
    let detail: String?
    let last: Bool
    let content: Content

    init(_ title: String, detail: String? = nil, last: Bool = false, @ViewBuilder content: () -> Content) {
        self.title = title
        self.detail = detail
        self.last = last
        self.content = content()
    }

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(PicoTypography.bodyMedium)
                if let detail { Text(detail).font(PicoTypography.control).foregroundStyle(theme.labelSecondary.color) }
            }
            Spacer(minLength: 0)
            content
        }
        .font(PicoTypography.control)
        .padding(.horizontal, 16).padding(.vertical, 12)
        .frame(minHeight: 46)
        .overlay(alignment: .bottom) {
            if !last { Rectangle().fill(theme.separator.color).frame(height: 1) }
        }
    }
}
