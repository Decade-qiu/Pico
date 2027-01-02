import SwiftUI

// MARK: - CoverageDetailsPanel

public struct CoverageDetailsPanel: View {
    @Environment(\.picoTheme) private var theme
    public let summary: CoverageSummaryDto
    public let language: String
    public let onClose: () -> Void

    public init(summary: CoverageSummaryDto, language: String, onClose: @escaping () -> Void) {
        self.summary = summary
        self.language = language
        self.onClose = onClose
    }

    public var body: some View {
        let isEn = language == "en"
        let gaps: [MergedUncollectedSpan] = {
            if let gd = summary.gapDetails {
                return gd.items.map {
                    MergedUncollectedSpan(startTs: $0.startTs, endTs: $0.endTs, reasons: $0.reasons)
                }
            }
            return CoverageBarEngine.mergeUncollectedSegments(summary.segments)
        }()

        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(isEn ? "Coverage Details" : "采集覆盖明细")
                    .font(PicoTypography.section)
                Text("· \(TrafficFormatters.formatCoveragePercent(covered: summary.coveredSec, total: summary.totalSec))")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)
                Spacer()
                Text(precisionLabel(summary.archivedPrecision, isEn: isEn))
                    .font(PicoTypography.micro)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(theme.surfaceControl.color, in: Capsule())
                Button { onClose() } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(theme.labelTertiary.color)
                }
                .buttonStyle(.plain)
            }

            HStack(spacing: 14) {
                statChip(isEn ? "Active" : "已采", TrafficFormatters.formatCoverageDuration(summary.activeSec, language: language), theme.statusOk.color)
                if summary.estimatedSec > 0 {
                    statChip(isEn ? "Estimated" : "估算", TrafficFormatters.formatCoverageDuration(summary.estimatedSec, language: language), theme.accent.color)
                }
                if summary.partialSec > 0 {
                    statChip(isEn ? "Partial" : "部分", TrafficFormatters.formatCoverageDuration(summary.partialSec, language: language), theme.statusWarn.color)
                }
                if summary.pausedSec > 0 {
                    statChip(isEn ? "Paused" : "暂停", TrafficFormatters.formatCoverageDuration(summary.pausedSec, language: language), theme.statusWarn.color)
                }
                if summary.disconnectedSec > 0 {
                    statChip(isEn ? "Disconnected" : "断开", TrafficFormatters.formatCoverageDuration(summary.disconnectedSec, language: language), theme.statusDanger.color)
                }
                if summary.unknownSec > 0 {
                    statChip(isEn ? "Unknown" : "未知", TrafficFormatters.formatCoverageDuration(summary.unknownSec, language: language), theme.labelTertiary.color)
                }
            }

            if summary.segmentsTruncated {
                Text(
                    isEn
                        ? "Detailed segment list is truncated; summary totals remain exact."
                        : "明细段列表已截断，上方汇总总时长仍为完整精确值。"
                )
                .font(PicoTypography.micro)
                .foregroundStyle(theme.statusWarn.color)
            }

            if gaps.isEmpty {
                Text(isEn ? "No uncollected gaps in this interval." : "当前区间内无未采集缺口。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelSecondary.color)
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(gaps.prefix(12)) { gap in
                        HStack(spacing: 8) {
                            Text(TrafficFormatters.formatRangeDisplay(startTs: gap.startTs, endTs: gap.endTs, language: language, includeSeconds: true))
                                .font(PicoTypography.microMonoDigits)
                            Text("(\(TrafficFormatters.formatCoverageDuration(gap.durationSec, language: language)))")
                                .font(PicoTypography.microMonoDigits)
                                .foregroundStyle(theme.labelSecondary.color)
                            Spacer()
                            Text(gap.reasons.isEmpty ? (isEn ? "unknown" : "未知") : gap.reasons.joined(separator: ", "))
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.statusWarn.color)
                        }
                    }
                }
            }
        }
        .padding(12)
        .background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.separator.color, lineWidth: 0.75))
    }

    private func statChip(_ label: String, _ value: String, _ color: Color) -> some View {
        HStack(spacing: 4) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text("\(label) \(value)")
                .font(PicoTypography.microMonoDigits)
        }
    }

    private func precisionLabel(_ raw: String, isEn: Bool) -> String {
        switch raw {
        case "hour_archived": return isEn ? "Hourly archived" : "小时归档精度"
        case "day_archived": return isEn ? "Daily archived" : "天归档精度"
        default: return isEn ? "Exact" : "精确"
        }
    }
}

// MARK: - BucketInspectionBar

public struct BucketInspectionBar: View {
    @Environment(\.picoTheme) private var theme
    public let point: TrafficSeriesPoint
    public let inspection: BucketInspectionDto?
    public let isLoading: Bool
    public let error: String?
    public let language: String
    public let privacyMode: Bool
    public let onZoom: (ExplicitRange) -> Void
    public let onInspectApp: (RankItem) -> Void
    public let onInspectDomain: (RankItem) -> Void
    public let onClose: () -> Void

    public init(
        point: TrafficSeriesPoint,
        inspection: BucketInspectionDto?,
        isLoading: Bool,
        error: String?,
        language: String,
        privacyMode: Bool,
        onZoom: @escaping (ExplicitRange) -> Void,
        onInspectApp: @escaping (RankItem) -> Void,
        onInspectDomain: @escaping (RankItem) -> Void,
        onClose: @escaping () -> Void
    ) {
        self.point = point
        self.inspection = inspection
        self.isLoading = isLoading
        self.error = error
        self.language = language
        self.privacyMode = privacyMode
        self.onZoom = onZoom
        self.onInspectApp = onInspectApp
        self.onInspectDomain = onInspectDomain
        self.onClose = onClose
    }

    public var body: some View {
        let isEn = language == "en"
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Text(isEn ? "Bucket Details" : "时间桶明细")
                    .font(PicoTypography.section)
                Text(TrafficFormatters.formatRangeDisplay(startTs: point.startTs, endTs: point.endTs, language: language, includeSeconds: true))
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)
                Text("↓ \(TrafficFormatters.formatBytes(point.downBytes))")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.metricDown.color)
                Text("↑ \(TrafficFormatters.formatBytes(point.upBytes))")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.metricUp.color)
                Spacer()
                if let dto = inspection {
                    Button(
                        dto.canZoomDirectly
                            ? (isEn ? "Analyze Interval" : "分析此区间")
                            : (isEn ? "Expand to 15s" : "展开至 15 秒")
                    ) {
                        onZoom(ExplicitRange(startTs: dto.suggestedZoomStartTs, endTs: dto.suggestedZoomEndTs))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
                Button { onClose() } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(theme.labelTertiary.color)
                }
                .buttonStyle(.plain)
            }

            if !point.isPlottable && point.downBytes == 0 && point.upBytes == 0 {
                Text(isEn ? "No valid collection recorded for this bucket (\(point.reason ?? point.state.rawValue))." : "该时间桶无有效采集记录（\(point.reason ?? point.state.rawValue)）。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.statusWarn.color)
            } else if isLoading {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(isEn ? "Loading bucket details…" : "正在加载该时段明细…")
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                }
            } else if let error {
                Text(error)
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.statusDanger.color)
            } else if let dto = inspection {
                HStack(spacing: 14) {
                    Text(isEn ? "Conns: \(dto.connCount)" : "连接数：\(dto.connCount)")
                        .font(PicoTypography.microMonoDigits)
                    Text(
                        isEn
                            ? "Covered: \(dto.coveredSec)s / \(dto.durationSec)s"
                            : "覆盖：\(dto.coveredSec)s / \(dto.durationSec)s"
                    )
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)
                }

                HStack(alignment: .top, spacing: 16) {
                    if !dto.topApps.isEmpty {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(isEn ? "Top Apps" : "主要应用")
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                            ForEach(dto.topApps.prefix(5)) { app in
                                Button {
                                    onInspectApp(app)
                                } label: {
                                    HStack {
                                        Text(PrivacyRedactor.shared.maskAppName(app.name, stableKey: app.key, language: language, active: privacyMode))
                                            .font(PicoTypography.micro)
                                            .lineLimit(1)
                                        Spacer()
                                        Text(TrafficFormatters.formatBytes(app.totalBytes))
                                            .font(PicoTypography.microMonoDigits)
                                            .foregroundStyle(theme.labelSecondary.color)
                                    }
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }

                    if !dto.topDomains.isEmpty {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(isEn ? "Top Domains" : "主要域名")
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                            ForEach(dto.topDomains.prefix(5)) { dom in
                                Button {
                                    onInspectDomain(dom)
                                } label: {
                                    HStack {
                                        Text(PrivacyRedactor.shared.maskDomain(dom.name, active: privacyMode))
                                            .font(PicoTypography.micro)
                                            .lineLimit(1)
                                        Spacer()
                                        Text(TrafficFormatters.formatBytes(dom.totalBytes))
                                            .font(PicoTypography.microMonoDigits)
                                            .foregroundStyle(theme.labelSecondary.color)
                                    }
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        .padding(12)
        .background(theme.surfaceElevated.color, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.accentBorder.color, lineWidth: 1))
    }
}

// MARK: - SavedViewsSheet

public struct SavedViewsSheet: View {
    @Environment(\.picoTheme) private var theme
    public let store: OverviewStore
    public let language: String
    public let privacyMode: Bool
    public let onDismiss: () -> Void

    @State private var nameInput: String = ""
    @State private var groupInput: String = ""
    @State private var tagsInput: String = ""
    @State private var pinned: Bool = true
    @State private var deleteCandidateId: String?

    public init(store: OverviewStore, language: String, privacyMode: Bool, onDismiss: @escaping () -> Void) {
        self.store = store
        self.language = language
        self.privacyMode = privacyMode
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let isEn = language == "en"
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(isEn ? "Saved Views" : "已保存视图")
                    .font(PicoTypography.title)
                Spacer()
                Button(isEn ? "Close" : "关闭", action: onDismiss)
            }

            // Create new saved view from current controls
            HStack(spacing: 8) {
                TextField(isEn ? "View name" : "视图名称", text: $nameInput)
                    .textFieldStyle(.roundedBorder)
                TextField(isEn ? "Group (optional)" : "分组（可选）", text: $groupInput)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 120)
                TextField(isEn ? "Tags (comma)" : "标签（逗号分隔）", text: $tagsInput)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 130)
                Toggle(isEn ? "Pin" : "置顶", isOn: $pinned)
                    .toggleStyle(.checkbox)
                Button(isEn ? "Save" : "保存") {
                    let tags = tagsInput.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
                    Task {
                        if await store.saveCurrentView(name: nameInput, group: groupInput, tags: tags, pinned: pinned, privacyMode: privacyMode) != nil {
                            nameInput = ""
                            tagsInput = ""
                        }
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(nameInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }

            if let err = store.savedViewsError {
                Text(err)
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.statusDanger.color)
            }

            if let pending = store.pendingSavedViewApplication {
                VStack(alignment: .leading, spacing: 6) {
                    Text(
                        isEn
                            ? "Some saved filter items expired (\(pending.resolved.expired.count)) and will be skipped:"
                            : "该视图有 \(pending.resolved.expired.count) 项筛选实体已失效，确认后仅应用有效项："
                    )
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.statusWarn.color)
                    HStack {
                        Button(isEn ? "Apply Valid Filters" : "应用有效筛选") {
                            store.confirmPendingSavedViewApplication()
                            onDismiss()
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        Button(isEn ? "Cancel" : "取消") {
                            store.cancelPendingSavedViewApplication()
                        }
                        .controlSize(.small)
                    }
                }
                .padding(8)
                .background(theme.statusWarnSoft.color, in: RoundedRectangle(cornerRadius: 6))
            }

            Divider()

            if store.savedViews.isEmpty {
                Text(isEn ? "No saved views yet." : "暂无已保存视图。")
                    .font(PicoTypography.body)
                    .foregroundStyle(theme.labelSecondary.color)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                List {
                    ForEach(store.savedViews) { view in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    if view.pinned {
                                        Image(systemName: "pin.fill").font(.caption2).foregroundStyle(theme.accent.color)
                                    }
                                    Text(view.name).font(PicoTypography.bodyMedium)
                                    if !view.group.isEmpty {
                                        Text(view.group)
                                            .font(PicoTypography.micro)
                                            .padding(.horizontal, 5)
                                            .padding(.vertical, 1)
                                            .background(theme.surfaceControl.color, in: Capsule())
                                    }
                                }
                                Text("\(TimeRangeHelpers.label(for: view.config.rangeIntent, language: language)) · \(view.config.trafficScope) · \(view.config.chips.count) chips")
                                    .font(PicoTypography.micro)
                                    .foregroundStyle(theme.labelSecondary.color)
                            }
                            Spacer()
                            Button(isEn ? "Apply" : "应用") {
                                Task {
                                    await store.beginApplySavedView(view)
                                    if store.pendingSavedViewApplication == nil && store.savedViewsError == nil {
                                        onDismiss()
                                    }
                                }
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)

                            Button(role: .destructive) {
                                deleteCandidateId = view.id
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .frame(minHeight: 180, maxHeight: 280)
            }
        }
        .padding(18)
        .frame(width: 640)
        .task { await store.loadSavedViews() }
        .alert(isEn ? "Delete Saved View?" : "确认删除视图？", isPresented: Binding(
            get: { deleteCandidateId != nil },
            set: { if !$0 { deleteCandidateId = nil } }
        )) {
            Button(isEn ? "Delete" : "删除", role: .destructive) {
                if let id = deleteCandidateId {
                    deleteCandidateId = nil
                    Task { _ = await store.deleteSavedView(id: id) }
                }
            }
            Button(isEn ? "Cancel" : "取消", role: .cancel) {
                deleteCandidateId = nil
            }
        }
    }
}
