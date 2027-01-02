import SwiftUI

struct StorageSettingsView: View {
    @ObservedObject var model: PicoAppModel
    let settings: AppSettings
    @Environment(\.picoTheme) private var theme
    @State private var stats: StorageStats?
    @State private var minuteDays = 7
    @State private var hourDays = 90
    @State private var busy = false
    @State private var confirm: Maintenance?
    private var s: PicoStrings { model.strings }

    private enum Maintenance: String { case compact, clearIcons }

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            SettingsGroup(s.t("storage.section.overview"), actions: AnyView(
                Button(s.t("filter.refresh"), systemImage: "arrow.clockwise") { Task { await update() } }
                    .buttonStyle(.link)
            )) {
                if let stats { footprint(stats) }
                else if busy { ProgressView().padding() }
                else { Text(s.t("storage.noData")).padding() }
            }
            if let stats { tiers(stats) }
            VStack(alignment: .trailing, spacing: 12) {
                SettingsGroup(s.t("storage.retentionTitle")) {
                    SettingsRow(s.t("storage.retentionMinute")) { dayField($minuteDays, limits: 1...30) }
                    SettingsRow(s.t("storage.retentionHour"), last: true) { dayField($hourDays, limits: 7...365) }
                }
                Button(s.t("settings.save")) {
                    Task {
                        await model.patchSettings(["retentionMinuteDays": .int(Int64(minuteDays)), "retentionHourDays": .int(Int64(hourDays))])
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(!(1...30).contains(minuteDays) || !(7...365).contains(hourDays))
            }
            SettingsGroup(s.t("storage.maintTitle")) {
                SettingsRow(s.t("storage.openDir")) {
                    PicoToolbarPill(action: { _ = model.shellCoordinator.openDataDirectory(at: model.dataRoot) }) {
                        Label(s.t("storage.openDir"), systemImage: "folder")
                    }
                }
                ForEach([Maintenance.compact, .clearIcons], id: \.self) { action in
                    let label = s.t("storage." + action.rawValue)
                    SettingsRow(label, last: action == .clearIcons) {
                        PicoToolbarPill(action: { confirm = action }) {
                            Label(label, systemImage: action == .compact ? "arrow.down.right.and.arrow.up.left" : "trash")
                        }
                    }
                }
            }
        }
        .disabled(busy)
        .task {
            minuteDays = Int(settings.retentionMinuteDays)
            hourDays = Int(settings.retentionHourDays)
            await update()
        }
        .confirmationDialog(s.t("storage." + (confirm?.rawValue ?? "maintTitle")), isPresented: Binding(
            get: { confirm != nil }, set: { if !$0 { confirm = nil } }
        ), titleVisibility: .visible, presenting: confirm) { action in
            Button(s.t("storage." + action.rawValue)) { Task { await update(action) } }
        } message: { action in Text(s.t("storage." + action.rawValue + "Desc")) }
    }

    private func dayField(_ value: Binding<Int>, limits: ClosedRange<Int>) -> some View {
        HStack(spacing: 4) {
            TextField("", value: value, format: .number).multilineTextAlignment(.trailing)
                .textFieldStyle(.roundedBorder).frame(width: 64)
            Stepper("", value: value, in: limits).labelsHidden()
            Text(s.t("storage.daysUnit")).foregroundStyle(theme.labelSecondary.color)
        }
    }

    private func footprint(_ stats: StorageStats) -> some View {
        let total = stats.dbBytes &+ stats.iconsBytes
        let parts = [stats.dbMainBytes, stats.dbWalBytes, stats.iconsBytes]
        let keys = ["storage.dbMain", "storage.dbWal", "storage.iconCache"]
        let colors = [theme.metricDown.color, theme.labelSecondary.color, theme.labelTertiary.color]
        return VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text(s.t("storage.totalFootprint"))
                    Text(TrafficFormatters.formatBytes(total)).font(PicoTypography.kpi).foregroundStyle(theme.labelPrimary.color)
                }
                Spacer()
                VStack(alignment: .trailing, spacing: 5) {
                    Text(s.t("storage.records") + "  " + TrafficFormatters.formatCount(stats.minuteRows &+ stats.hourRows &+ stats.dayRows))
                    if let ts = stats.earliestTs {
                        Text(s.t("storage.since") + "  " + TrafficFormatters.formatShortDateTime(ts: ts, language: model.language, includeYear: true))
                    }
                }
            }
            GeometryReader { geo in
                HStack(spacing: 0) {
                    ForEach(parts.indices, id: \.self) { i in
                        colors[i].frame(width: geo.size.width * TrafficFormatters.barFraction(parts[i], of: total))
                    }
                }
                .clipShape(Capsule())
            }.frame(height: 10)
            HStack(spacing: 12) {
                ForEach(parts.indices, id: \.self) { i in
                    HStack(spacing: 5) {
                        Circle().fill(colors[i]).frame(width: 8, height: 8)
                        Text(s.t(keys[i]) + " " + TrafficFormatters.formatBytes(parts[i]) + (i == 2 ? " (\(stats.iconsCount))" : ""))
                    }
                }
            }
            .lineLimit(1).minimumScaleFactor(0.8)
        }
        .font(PicoTypography.controlMonoDigits).foregroundStyle(theme.labelSecondary.color).padding(16)
    }

    private func tiers(_ stats: StorageStats) -> some View {
        let rows = [stats.minuteRows, stats.hourRows, stats.dayRows, stats.processRows]
        let counts = [stats.appCount, stats.processCount, stats.domainCount, stats.proxyCount, stats.ruleCount]
        return SettingsGroup(s.t("storage.tierTitle")) {
            ForEach(rows.indices, id: \.self) { i in
                SettingsRow(s.t("storage.table." + ["minute", "hour", "day", "process"][i])) {
                    Text(TrafficFormatters.formatCount(rows[i])).foregroundStyle(theme.labelSecondary.color)
                }
            }
            HStack(spacing: 12) {
                ForEach(counts.indices, id: \.self) { i in
                    Text(s.t("storage." + ["apps", "processes", "domains", "proxies", "rules"][i]) + "  " + TrafficFormatters.formatCount(counts[i]))
                }
                Spacer()
            }
            .font(PicoTypography.control).padding(.horizontal, 16).frame(height: 38).background(theme.surfaceSubtle.color)
        }
    }

    private func update(_ action: Maintenance? = nil) async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        do {
            switch action {
            case .compact: stats = try await model.client.compactDatabase()
            case .clearIcons: stats = try await model.client.clearIconCache()
            case nil: stats = try await model.client.getStorageStats()
            }
        } catch {
            if !Task.isCancelled { model.bannerError = s.t("monitor.error") }
        }
    }
}
