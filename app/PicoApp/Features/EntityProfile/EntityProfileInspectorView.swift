import SwiftUI

/// Shared resizable right-hand `.inspector` for App & Domain profiles.
/// Reused across Overview rankings, Bucket Inspection, Routing Audit, and Command Palette.
public struct EntityProfileInspectorView: View {
    @Environment(\.picoTheme) private var theme

    let store: EntityProfileStore
    let language: String
    let privacyMode: Bool
    let iconsDirectory: URL?
    let iconLoader: AppIconLoader
    let onPivotTarget: (EntityInspectorTarget) -> Void
    let onFilterInOverview: () -> Void
    let onClose: () -> Void

    public init(
        store: EntityProfileStore,
        language: String,
        privacyMode: Bool,
        iconsDirectory: URL?,
        iconLoader: AppIconLoader,
        onPivotTarget: @escaping (EntityInspectorTarget) -> Void,
        onFilterInOverview: @escaping () -> Void,
        onClose: @escaping () -> Void
    ) {
        self.store = store
        self.language = language
        self.privacyMode = privacyMode
        self.iconsDirectory = iconsDirectory
        self.iconLoader = iconLoader
        self.onPivotTarget = onPivotTarget
        self.onFilterInOverview = onFilterInOverview
        self.onClose = onClose
    }

    public var body: some View {
        let isEn = language == "en"

        VStack(alignment: .leading, spacing: 0) {
            // Sticky Header — always reachable even when window is narrow
            headerBar(isEn: isEn)
            Divider()

            if store.isLoading && store.profile == nil {
                VStack(spacing: 10) {
                    ProgressView()
                    Text(isEn ? "Loading entity profile…" : "正在加载实体详情…")
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let err = store.error, store.profile == nil {
                VStack(spacing: 10) {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.title2)
                        .foregroundStyle(theme.statusDanger.color)
                    Text(privacyMode ? (isEn ? "Failed to load profile." : "加载实体详情失败。") : err)
                        .font(PicoTypography.control)
                        .multilineTextAlignment(.center)
                    Button(isEn ? "Retry" : "重试") {
                        _ = store.retry()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                }
                .padding(20)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let profile = store.profile {
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        if profile.crossesSemanticsCutoff {
                            semanticsBanner(ts: profile.semanticsV2Ts, isEn: isEn)
                        }
                        totalsSection(profile.totals, isEn: isEn)
                        driftChartSection(slots: profile.driftSlots, legend: profile.driftLegend, isEn: isEn)
                        routesSection(profile.routes, isEn: isEn)
                        if !profile.relatedEntities.isEmpty {
                            relatedSection(profile: profile, isEn: isEn)
                        }
                        subItemsSection(profile: profile, isEn: isEn)
                    }
                    .padding(14)
                }
            } else {
                Text(isEn ? "Select an app or domain to inspect." : "选择应用或域名查看分流详情。")
                    .font(PicoTypography.body)
                    .foregroundStyle(theme.labelSecondary.color)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(theme.surfaceCanvas.color)
    }

    // MARK: - Sticky Header

    @ViewBuilder
    private func headerBar(isEn: Bool) -> some View {
        let title = maskedEntityTitle()
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                if store.target?.entityType == "app", let dir = iconsDirectory {
                    AppIconView(
                        rowIdentity: "inspector-\(store.target?.stableKey ?? "")",
                        cacheKey: store.profile?.iconCache,
                        iconsDirectory: dir,
                        loader: iconLoader,
                        privacyMode: privacyMode,
                        size: 22
                    )
                } else if store.target?.entityType == "app" {
                    Image(systemName: "app.fill")
                        .foregroundStyle(theme.accent.color)
                } else {
                    Image(systemName: store.profile?.isIp == true ? "number.square" : "globe")
                        .foregroundStyle(theme.accent.color)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PicoTypography.section)
                        .lineLimit(1)
                    Text(TimeRangeHelpers.label(for: store.activeIntent, language: language))
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                }
                Spacer()
                Button { onClose() } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(theme.labelTertiary.color)
                }
                .buttonStyle(.plain)
                .help(isEn ? "Close Inspector (Esc)" : "关闭检查器 (Esc)")
            }

            HStack(spacing: 8) {
                PicoToolbarPill(active: store.use24hMode) {
                    _ = store.setUse24hMode(!store.use24hMode)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "clock")
                            .font(.system(size: 11))
                        Text(isEn ? "Last 24h" : "最近 24 小时")
                    }
                }

                PicoToolbarPill(active: true, disabled: store.makeOverviewFilterChip() == nil) {
                    onFilterInOverview()
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "line.3.horizontal.decrease")
                            .font(.system(size: 11))
                        Text(isEn ? "Filter in Overview" : "在概览中过滤")
                    }
                }

                if let ruleSpec = reliableRuleSpec() {
                    CopyRuleMenuView(
                        spec: ruleSpec,
                        privacyMode: privacyMode,
                        language: language
                    )
                }
            }
        }
        .padding(12)
    }

    private func maskedEntityTitle() -> String {
        let r = PrivacyRedactor.shared
        if let profile = store.profile {
            if profile.entityType == "app" {
                return r.maskAppName(profile.displayName, stableKey: profile.appKey ?? profile.displayName, language: language, active: privacyMode)
            }
            return r.maskDomain(profile.domain ?? profile.displayName, active: privacyMode)
        }
        if let t = store.target {
            if t.entityType == "app" {
                return r.maskAppName(t.appName ?? t.appKey ?? "App", stableKey: t.stableKey, language: language, active: privacyMode)
            }
            return r.maskDomain(t.domain ?? "", active: privacyMode)
        }
        return ""
    }

    private func reliableRuleSpec() -> ClashRuleSpec? {
        guard let profile = store.profile, profile.totals.totalBytes > 0 else { return nil }
        if profile.entityType == "domain", let dom = profile.domain, !dom.isEmpty, dom != "__UNKNOWN__" {
            if profile.isIp {
                return .ipSingle(dom)
            }
            return .domainSuffix(dom)
        }
        if profile.entityType == "app", !profile.subItems.isEmpty,
           let firstProc = profile.subItems.first?.name,
           !firstProc.isEmpty, firstProc != "__UNKNOWN__" {
            return .process(firstProc)
        }
        return nil
    }

    // MARK: - Totals Breakdown

    @ViewBuilder
    private func totalsSection(_ t: ProfileTotalsDto, isEn: Bool) -> some View {
        let proxyTot = t.proxyUp &+ t.proxyDown
        let directTot = t.directUp &+ t.directDown
        let rejectTot = t.rejectUp &+ t.rejectDown
        let unknownTot = t.unknownUp &+ t.unknownDown

        VStack(alignment: .leading, spacing: 6) {
            Text(isEn ? "Traffic Totals" : "流量汇总")
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)

            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 6) {
                metricBox(isEn ? "Proxy" : "代理", TrafficFormatters.formatBytes(proxyTot), theme.metricDown.color)
                metricBox(isEn ? "Direct" : "直连", TrafficFormatters.formatBytes(directTot), theme.statusOk.color)
                if rejectTot > 0 {
                    metricBox(isEn ? "Reject" : "拒绝", TrafficFormatters.formatBytes(rejectTot), theme.statusDanger.color)
                }
                if unknownTot > 0 {
                    metricBox(isEn ? "Unknown" : "未知", TrafficFormatters.formatBytes(unknownTot), theme.statusWarn.color)
                }
                metricBox("TCP / UDP", "\(TrafficFormatters.formatCompactBytes(t.tcpBytes)) / \(TrafficFormatters.formatCompactBytes(t.udpBytes))", theme.labelPrimary.color)
                metricBox(isEn ? "Connections" : "连接数", TrafficFormatters.formatCount(t.totalConns), theme.labelPrimary.color)
            }
        }
    }

    private func metricBox(_ label: String, _ value: String, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)
            Text(value)
                .font(PicoTypography.controlMonoDigits)
                .foregroundStyle(color)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(theme.separator.color, lineWidth: 0.5))
    }

    // MARK: - Segmented Exit Drift Bar Chart (Real Slot Intervals, up to 48 Slots)

    @ViewBuilder
    private func driftChartSection(slots: [DriftSlotDto], legend: [DriftLegendItemDto], isEn: Bool) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(isEn ? "Exit Distribution Over Time" : "时段出口分布")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelSecondary.color)
                Spacer()
                Text(isEn ? "\(slots.count) slots" : "\(slots.count) 个时段")
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.labelTertiary.color)
            }

            if slots.isEmpty {
                Text(isEn ? "No slot data in this range." : "当前区间无时段分布数据。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelTertiary.color)
            } else {
                let maxBytes = max(slots.map(\.totalBytes).max() ?? 1, 1)
                let colorMap = buildExitColorMap(legend: legend)

                Canvas { ctx, size in
                    let n = slots.count
                    let gap: CGFloat = n > 32 ? 1.0 : 2.0
                    let slotW = max(2.0, (size.width - gap * CGFloat(max(0, n - 1))) / CGFloat(n))
                    for (i, slot) in slots.enumerated() {
                        let x = CGFloat(i) * (slotW + gap)
                        if !slot.coverageState.isCollected && slot.totalBytes == 0 {
                            // Uncollected slot marker along bottom
                            let rect = CGRect(x: x, y: size.height - 3, width: slotW, height: 3)
                            ctx.fill(Path(rect), with: .color(theme.statusWarn.color.opacity(0.45)))
                            continue
                        }
                        if slot.totalBytes == 0 {
                            let rect = CGRect(x: x, y: size.height - 2, width: slotW, height: 2)
                            ctx.fill(Path(rect), with: .color(theme.separator.color))
                            continue
                        }
                        let totalH = max(4.0, size.height * TrafficFormatters.barFraction(slot.totalBytes, of: maxBytes))
                        var curY = size.height
                        let segs = slot.segments.isEmpty
                            ? [DriftSlotSegmentDto(exitNode: slot.dominantExit ?? "OTHER", proxyType: slot.dominantProxyType ?? 0, bytes: slot.totalBytes, share: 1.0)]
                            : slot.segments
                        for seg in segs {
                            let h = max(1.5, totalH * CGFloat(max(0, min(1, seg.share))))
                            let rect = CGRect(x: x, y: max(0, curY - h), width: slotW, height: min(h, curY))
                            let col = colorMap[seg.exitNode] ?? colorForProxyType(seg.proxyType)
                            ctx.fill(Path(rect), with: .color(col))
                            curY -= h
                        }
                    }
                }
                .frame(height: 74)
                .padding(10)
                .background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(theme.separator.color, lineWidth: 0.5))

                if let first = slots.first, let last = slots.last {
                    HStack {
                        Text(TrafficFormatters.formatShortDateTime(ts: first.startTs, language: language))
                        Spacer()
                        Text(TrafficFormatters.formatShortDateTime(ts: last.endTs, language: language))
                    }
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.labelTertiary.color)
                }

                // Legend
                if !legend.isEmpty {
                    VStack(alignment: .leading, spacing: 3) {
                        ForEach(Array(legend.prefix(6).enumerated()), id: \.offset) { _, item in
                            HStack(spacing: 6) {
                                Circle()
                                    .fill(colorMap[item.exitNode] ?? colorForProxyType(item.proxyType))
                                    .frame(width: 7, height: 7)
                                Text(PrivacyRedactor.shared.maskProxyNode(item.exitNode, language: language, active: privacyMode))
                                    .font(PicoTypography.micro)
                                    .lineLimit(1)
                                Spacer()
                                Text(TrafficFormatters.formatBytes(item.totalBytes))
                                    .font(PicoTypography.microMonoDigits)
                                    .foregroundStyle(theme.labelSecondary.color)
                                Text(String(format: "%.1f%%", item.share * 100.0))
                                    .font(PicoTypography.microMonoDigits)
                                    .foregroundStyle(theme.labelTertiary.color)
                                    .frame(width: 44, alignment: .trailing)
                            }
                        }
                    }
                }
            }
        }
    }

    private func buildExitColorMap(legend: [DriftLegendItemDto]) -> [String: Color] {
        let palette: [Color] = [
            theme.metricDown.color,
            theme.statusOk.color,
            theme.metricUp.color,
            theme.accent.color,
            theme.statusWarn.color,
            theme.statusDanger.color,
        ]
        var map: [String: Color] = [:]
        for (i, item) in legend.enumerated() {
            map[item.exitNode] = palette[i % palette.count]
        }
        return map
    }

    private func colorForProxyType(_ type: UInt8) -> Color {
        switch type {
        case 1: return theme.metricDown.color
        case 2: return theme.statusOk.color
        case 3: return theme.statusDanger.color
        default: return theme.statusWarn.color
        }
    }

    // MARK: - Observed Routes

    @ViewBuilder
    private func routesSection(_ routes: [ObservedRouteDto], isEn: Bool) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(isEn ? "Observed Routes (\(routes.count))" : "观测路径（\(routes.count)）")
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)

            if routes.isEmpty {
                Text(isEn ? "No route records." : "暂无分流路径记录。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelTertiary.color)
            } else {
                ForEach(Array(routes.prefix(10).enumerated()), id: \.offset) { _, rt in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack {
                            Text(PrivacyRedactor.shared.maskRule(rt.ruleFull, language: language, active: privacyMode))
                                .font(PicoTypography.micro)
                                .lineLimit(1)
                            Spacer()
                            Text(TrafficFormatters.formatBytes(rt.totalBytes))
                                .font(PicoTypography.microMonoDigits)
                        }
                        HStack {
                            Text("\(PrivacyRedactor.shared.maskProxyGroup(rt.entryGroup, language: language, active: privacyMode)) → \(PrivacyRedactor.shared.maskProxyNode(rt.exitNode, language: language, active: privacyMode))")
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                                .lineLimit(1)
                            Spacer()
                            Text(String(format: "%.1f%%", rt.share * 100.0))
                                .font(PicoTypography.microMonoDigits)
                                .foregroundStyle(theme.labelTertiary.color)
                        }
                    }
                    .padding(7)
                    .background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 6))
                }
            }
        }
    }

    // MARK: - Related Entities (Clickable Pivot)

    @ViewBuilder
    private func relatedSection(profile: EntityProfileResponse, isEn: Bool) -> some View {
        let pivotingToDomain = profile.entityType == "app"
        VStack(alignment: .leading, spacing: 6) {
            Text(pivotingToDomain ? (isEn ? "Top Domains" : "关联域名") : (isEn ? "Top Apps" : "关联应用"))
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)

            ForEach(Array(profile.relatedEntities.prefix(8).enumerated()), id: \.offset) { _, rel in
                Button {
                    guard let cur = store.target else { return }
                    let next = EntityInspectorTarget(
                        entityType: pivotingToDomain ? "domain" : "app",
                        appId: pivotingToDomain ? nil : rel.id,
                        appKey: pivotingToDomain ? nil : rel.key,
                        appName: pivotingToDomain ? nil : rel.name,
                        domain: pivotingToDomain ? rel.name : nil,
                        sourceRoute: cur.sourceRoute,
                        sourceIntent: cur.sourceIntent,
                        sourceZoom: cur.sourceZoom,
                        sourceAnchorTs: cur.sourceAnchorTs,
                        sourceFilter: cur.sourceFilter,
                        sourceFocusId: cur.sourceFocusId
                    )
                    onPivotTarget(next)
                } label: {
                    HStack {
                        Text(
                            pivotingToDomain
                                ? PrivacyRedactor.shared.maskDomain(rel.name, active: privacyMode)
                                : PrivacyRedactor.shared.maskAppName(rel.name, stableKey: rel.key, language: language, active: privacyMode)
                        )
                        .font(PicoTypography.micro)
                        .lineLimit(1)
                        Spacer()
                        Text(TrafficFormatters.formatBytes(rel.totalBytes))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelSecondary.color)
                        Image(systemName: "chevron.right")
                            .font(.caption2)
                            .foregroundStyle(theme.labelTertiary.color)
                    }
                    .padding(.vertical, 4)
                    .padding(.horizontal, 6)
                    .background(theme.surfaceSubtle.color, in: RoundedRectangle(cornerRadius: 5))
                }
                .buttonStyle(.plain)
            }
        }
    }

    // MARK: - Sub-Items (Processes / Subdomains)

    @ViewBuilder
    private func subItemsSection(profile: EntityProfileResponse, isEn: Bool) -> some View {
        let isApp = profile.entityType == "app"
        VStack(alignment: .leading, spacing: 6) {
            Text(isApp ? (isEn ? "Processes" : "关联进程") : (isEn ? "Subdomains" : "子域名"))
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)

            if profile.subItemsArchived {
                Text(
                    isApp
                        ? (isEn ? "Process details are archived on the Day tier." : "天归档精度下不保留进程细分。")
                        : (isEn ? "Subdomain details are archived on Hour/Day tiers." : "小时／天归档精度下不保留子域细分。")
                )
                .font(PicoTypography.micro)
                .foregroundStyle(theme.statusWarn.color)
            } else if profile.subItems.isEmpty {
                Text(isEn ? "No sub-items." : "暂无子项。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelTertiary.color)
            } else {
                ForEach(Array(profile.subItems.prefix(10).enumerated()), id: \.offset) { _, sub in
                    HStack {
                        Text(
                            isApp
                                ? PrivacyRedactor.shared.maskProcessName(sub.name, stableKey: sub.name, language: language, active: privacyMode)
                                : PrivacyRedactor.shared.maskDomain(sub.name, active: privacyMode)
                        )
                        .font(PicoTypography.micro)
                        .lineLimit(1)
                        Spacer()
                        Text(TrafficFormatters.formatBytes(sub.totalBytes))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelSecondary.color)
                    }
                }
            }
        }
    }

    private func semanticsBanner(ts: Int64?, isEn: Bool) -> some View {
        let dateStr = ts.map { TrafficFormatters.formatShortDateTime(ts: $0, language: language) } ?? ""
        return HStack(spacing: 6) {
            Image(systemName: "info.circle").foregroundStyle(theme.statusWarn.color)
            Text(
                isEn
                    ? "Interval spans earlier data before routing attribution v2 (\(dateStr)); unknown labels may reflect legacy history."
                    : "区间跨越分流归因升级节点（\(dateStr)），早期数据中的未知项可能源于历史格式。"
            )
            .font(PicoTypography.micro)
        }
        .padding(8)
        .background(theme.statusWarnSoft.color, in: RoundedRectangle(cornerRadius: 6))
    }
}
