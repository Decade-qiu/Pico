import AppKit
import SwiftUI

/// Exact 1:1 replication of original Pico's Overview page (`1-overview-A.png` & `1-overview-long-shot.png`):
/// - Integrated 48pt `PicoUnifiedTopbar`: `Overview` + `● Auto`/`● Paused` pill | `1m 5m 1h 6h 12h`, `Custom ▾`, `Search... ⌘K`, `Filters ▾`, Export, Refresh
/// - Context strip: resolved date span, `+ Compare` / active compare pill, zoom/filter chips, Saved Views, right `● Collected X / Y ⌄`
/// - Responsive 4-card KPI grid (4×1 wide / 2×2 compact) with scope selection highlight, Proxy Share progress bar, Connections scope badge
/// - Main Chart card (`surfaceCard`, radius 14): `● Down  ● Up  [bucketSec]  Drag to zoom · Click point to inspect` + `[Log | Linear]`, dual-axis Canvas, 5pt coverage strip, `View gaps`
/// - 3-tier Rankings section:
///   1. Side-by-side `Applications` & `Domains` cards with `[All | ↓ | ↑]`, 24×24 icons, expandable processes/subdomains, colored proportion bars
///   2. Full-width `Routing Rules` table card with `→ Policy Group` pills, `Fallback` + `Audit >` on Match row, proportion bars
///   3. Full-width `Proxies & Policy Groups` card with stacked proportion bar and compact exit-node grid.
public struct OverviewView: View {
    @Environment(\.picoTheme) private var theme

    @ObservedObject var model: PicoAppModel
    let coordinator: WindowCoordinator
    let overviewStore: OverviewStore
    let waveStore: WaveStore

    @State private var showFilterPopover = false
    @State private var showSavedViews = false
    @State private var showExportPreview = false

    public init(
        model: PicoAppModel,
        coordinator: WindowCoordinator,
        overviewStore: OverviewStore,
        waveStore: WaveStore
    ) {
        self.model = model
        self.coordinator = coordinator
        self.overviewStore = overviewStore
        self.waveStore = waveStore
    }

    public var body: some View {
        let isEn = model.language == "en"
        let s = model.strings
        let snap = overviewStore.snapshot

        GeometryReader { geo in
            let w = geo.size.width
            let compactTime = w < (isEn ? 820 : 860)
            let wideKpi = w >= 880
            let twoColRanks = w + (model.workspaceStore.isSidebarCollapsed ? 74 : (isEn ? 196 : 180)) >= 1024

            VStack(spacing: 0) {
                // 1. Pinned 48pt Unified Topbar
                PicoUnifiedTopbar(
                    title: s.t("nav.overview"),
                    sidebarCollapsed: model.workspaceStore.isSidebarCollapsed
                ) {
                    autoStatusPill(isEn: isEn, s: s)
                } rightContent: {
                    TimeRangePickerView(
                        activeIntent: overviewStore.intent,
                        compact: compactTime,
                        language: model.language,
                        retentionMinuteDays: model.settings?.retentionMinuteDays ?? 7,
                        retentionHourDays: model.settings?.retentionHourDays ?? 90,
                        service: model.client,
                        onSelectIntent: { overviewStore.selectIntent($0) }
                    )

                    if w >= 720 {
                        PicoToolbarPill(action: { model.workspaceStore.isCommandPalettePresented = true }) {
                            HStack(spacing: 6) {
                                Image(systemName: "magnifyingglass")
                                    .font(.system(size: 11.5))
                                    .opacity(0.78)
                                Text(isEn ? "Search…" : "搜索…")
                                    .lineLimit(1)
                                Text("⌘K")
                                    .font(.system(size: 10, weight: .medium, design: .monospaced))
                                    .padding(.horizontal, 4)
                                    .padding(.vertical, 1)
                                    .foregroundStyle(theme.labelTertiary.color)
                                    .background(RoundedRectangle(cornerRadius: 4).fill(theme.surfaceElevated.color))
                            }
                        }
                    } else {
                        PicoIconButton(systemImage: "magnifyingglass", helpText: s.t("cmd.trigger")) {
                            model.workspaceStore.isCommandPalettePresented = true
                        }
                    }

                    filterPillButton(isEn: isEn, s: s)

                    HStack(spacing: 2) {
                        PicoIconButton(
                            systemImage: "square.and.arrow.up",
                            helpText: s.t("export.buttonTooltip"),
                            disabled: snap == nil,
                            action: { showExportPreview = true }
                        )
                        PicoIconButton(
                            systemImage: "arrow.clockwise",
                            helpText: s.t("filter.refresh"),
                            disabled: overviewStore.isRefreshing,
                            action: { overviewStore.manualRefresh() }
                        )
                    }
                }

                // 2. Second-Line Context, Compare & Coverage Strip
                if !overviewStore.currentQueryKey.isLivePreset || !overviewStore.filterState.isDefault
                    || overviewStore.zoom != nil || model.workspaceStore.returnContext != nil {
                    contextStrip(snapshot: snap, isEn: isEn, s: s)
                }

                // 3. Scrollable Main Canvas Body
                ScrollView(.vertical) {
                    VStack(alignment: .leading, spacing: 16) {
                        statusAlerts(isEn: isEn)

                        // 4 KPI Cards (4×1 on wide, 2×2 on compact — matching 1-overview-long-shot & 1-overview-A)
                        kpiGrid(snapshot: snap, fourColumns: wideKpi, isEn: isEn, s: s)

                        // Main Time-Series Chart Card + Coverage Details + Bucket Inspect
                        mainChartCard(snapshot: snap, isEn: isEn, s: s)

                        // 3-Tier Rankings matching 1-overview-long-shot.png
                        if twoColRanks {
                            HStack(alignment: .top, spacing: 16) {
                                dimensionCard(
                                    title: s.t("overview.dim.app"),
                                    dimension: .app,
                                    panel: overviewStore.appPanel,
                                    snapshot: snap,
                                    isEn: isEn
                                )
                                dimensionCard(
                                    title: s.t("overview.dim.domain"),
                                    dimension: .domain,
                                    panel: overviewStore.domainPanel,
                                    snapshot: snap,
                                    isEn: isEn
                                )
                            }
                        } else {
                            dimensionCard(
                                title: s.t("overview.dim.app"),
                                dimension: .app,
                                panel: overviewStore.appPanel,
                                snapshot: snap,
                                isEn: isEn
                            )
                            dimensionCard(
                                title: s.t("overview.dim.domain"),
                                dimension: .domain,
                                panel: overviewStore.domainPanel,
                                snapshot: snap,
                                isEn: isEn
                            )
                        }

                        routingRulesCard(
                            panel: overviewStore.rulePanel,
                            snapshot: snap,
                            isEn: isEn,
                            s: s
                        )

                        proxiesCard(
                            panel: overviewStore.proxyPanel,
                            snapshot: snap,
                            isEn: isEn,
                            s: s
                        )
                    }
                    .padding(.horizontal, 20)
                    .padding(.vertical, 16)
                }
            }
            .background(theme.surfaceCanvas.color)
        }
        .sheet(isPresented: $showSavedViews) {
            SavedViewsSheet(
                store: overviewStore,
                language: model.language,
                privacyMode: model.privacyMode,
                onDismiss: { showSavedViews = false }
            )
        }
        .onChange(of: overviewStore.exportPreviewTrigger) { _, _ in
            if overviewStore.snapshot != nil {
                showExportPreview = true
            }
        }
        .sheet(isPresented: $showExportPreview) {
            if let snap = overviewStore.snapshot {
                ExportPreviewSheet(
                    snapshot: snap,
                    apps: overviewStore.appPanel.page.items,
                    domains: overviewStore.domainPanel.page.items,
                    proxies: overviewStore.proxyPanel.page.items,
                    rules: overviewStore.rulePanel.page.items,
                    privacyMode: model.privacyMode,
                    language: model.language,
                    shellCoordinator: model.shellCoordinator,
                    hostWindow: coordinator.window,
                    onDismiss: { showExportPreview = false }
                )
            }
        }
    }

    // MARK: - Topbar Left & Filter Pills

    @ViewBuilder
    private func autoStatusPill(isEn: Bool, s: PicoStrings) -> some View {
        let paused = overviewStore.isOverviewPaused
        let manual = model.settings?.overviewRefreshSec == 0
        Button {
            if manual { overviewStore.manualRefresh() }
            else { overviewStore.setOverviewPaused(!paused) }
        } label: {
            HStack(spacing: 5) {
                Circle()
                    .fill(paused ? theme.statusWarn.color : theme.statusOk.color)
                    .frame(width: 6, height: 6)
                Text(manual ? (isEn ? "Manual" : "手动") : paused ? (isEn ? "Paused" : "已暂停") : (isEn ? "Auto" : "自动"))
                    .font(PicoTypography.micro)
                    .fontWeight(.medium)
            }
            .foregroundStyle(paused ? theme.statusWarn.color : theme.statusOk.color)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(
                Capsule().fill(paused ? theme.statusWarnSoft.color : theme.statusOkSoft.color)
            )
        }
        .buttonStyle(.plain)
        .help(manual ? s.t("filter.refresh") : paused ? (isEn ? "Resume auto-refresh" : "恢复自动刷新") : (isEn ? "Pause overview auto-refresh" : "暂停概览自动刷新"))
    }

    @ViewBuilder
    private func filterPillButton(isEn: Bool, s: PicoStrings) -> some View {
        let activeCount = overviewStore.filterState.chips.count
            + (overviewStore.filterState.protocolFilter == nil ? 0 : 1)
            + (overviewStore.filterState.scope == .proxy ? 0 : 1)
        PicoToolbarPill(
            active: activeCount > 0,
            action: { showFilterPopover.toggle() }
        ) {
            HStack(spacing: 5) {
                Image(systemName: "line.3.horizontal.decrease")
                    .font(.system(size: 11.5))
                Text(activeCount > 0 ? "\(isEn ? "Filters" : "筛选") (\(activeCount))" : (isEn ? "Filters" : "筛选"))
                    .lineLimit(1)
                Image(systemName: "chevron.down")
                    .font(.system(size: 9.5, weight: .semibold))
                    .opacity(0.7)
            }
        }
        .popover(isPresented: $showFilterPopover, arrowEdge: .bottom) {
            VStack(spacing: 0) {
                TrafficFilterPopoverView(
                    state: Binding(
                        get: { overviewStore.filterState },
                        set: { overviewStore.filterState = $0 }
                    ),
                    language: model.language,
                    privacyMode: model.privacyMode,
                    onCommit: { overviewStore.commitFilterChange() }
                )
                Divider()
                Button {
                    showFilterPopover = false
                    showSavedViews = true
                } label: {
                    Label(isEn ? "Saved Views" : "已保存的视图", systemImage: "bookmark")
                        .font(PicoTypography.control)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .fixedSize(horizontal: true, vertical: false)
        }
    }

    // MARK: - Context Strip (`Jan 1 22:16 – Jan 2 10:15  [+ Compare]  ...  ● Collected 11h 47m / 11h 59m ⌄`)

    @ViewBuilder
    private func contextStrip(snapshot: OverviewAppliedSnapshot?, isEn: Bool, s: PicoStrings) -> some View {
        HStack(spacing: 8) {
            // Return button when navigated from EntityInspector (e.g. Audit -> Overview)
            if let ret = model.workspaceStore.returnContext {
                Button {
                    let source = ret.sourceRoute
                    overviewStore.restore(from: ret.previousOverviewSession)
                    model.workspaceStore.returnContext = nil
                    coordinator.switchPage(to: source)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.left").font(.system(size: 10.5, weight: .semibold))
                        Text(isEn ? "Return" : "返回原页")
                    }
                    .font(PicoTypography.control)
                    .foregroundStyle(theme.labelPrimary.color)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(RoundedRectangle(cornerRadius: 6).fill(theme.surfaceControl.color))
                }
                .buttonStyle(.plain)
            }

            // Resolved Date/Time Span
            if let meta = snapshot?.rangeMeta {
                Text(TrafficFormatters.formatRangeDisplay(startTs: meta.effectiveStartTs, endTs: meta.effectiveEndTs, language: model.language))
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelPrimary.color)
            } else {
                Text(TimeRangeHelpers.label(for: overviewStore.intent, language: model.language))
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelPrimary.color)
            }

            // Zoom Pill
            if let zoom = overviewStore.zoom {
                HStack(spacing: 4) {
                    Text("\(isEn ? "Zoom" : "缩放"): \(TrafficFormatters.formatShortDateTime(ts: zoom.startTs, language: model.language)) – \(TrafficFormatters.formatShortDateTime(ts: zoom.endTs, language: model.language))")
                        .font(PicoTypography.microMonoDigits)
                    Button { overviewStore.resetZoom() } label: {
                        Image(systemName: "xmark").font(.system(size: 9, weight: .bold))
                    }
                    .buttonStyle(.plain)
                }
                .foregroundStyle(theme.accent.color)
                .padding(.horizontal, 7)
                .padding(.vertical, 3)
                .background(RoundedRectangle(cornerRadius: 6).fill(theme.accentSoft.color))
            }

            // Compare Toggle Pill (`+ Compare` / active compare badge with `×`)
            if !overviewStore.currentQueryKey.isLivePreset {
                if overviewStore.compareMode == "off" {
                    Button {
                        overviewStore.setCompare(mode: "previous_period")
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "plus").font(.system(size: 10, weight: .semibold))
                            Text(isEn ? "Compare" : "对比")
                        }
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(RoundedRectangle(cornerRadius: 6).fill(theme.surfaceControl.color))
                    }
                    .buttonStyle(.plain)
                } else {
                    let comparable = snapshot?.compare?.meta.comparable ?? true
                    HStack(spacing: 5) {
                        Text(isEn ? "Comparing Previous" : "对比上一周期")
                            .font(PicoTypography.micro)
                        Button { overviewStore.setCompare(mode: "off") } label: {
                            Image(systemName: "xmark").font(.system(size: 9, weight: .bold))
                        }
                        .buttonStyle(.plain)
                    }
                    .foregroundStyle(comparable ? theme.accent.color : theme.statusWarn.color)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(RoundedRectangle(cornerRadius: 6).fill(comparable ? theme.accentSoft.color : theme.statusWarnSoft.color))
                }
            }

            if let proto = overviewStore.filterState.protocolFilter {
                Button {
                    overviewStore.filterState.protocolFilter = nil
                    overviewStore.commitFilterChange()
                } label: {
                    HStack(spacing: 4) {
                        Text(proto.uppercased())
                        Image(systemName: "xmark").font(.system(size: 9))
                    }
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.accent.color)
                    .padding(.horizontal, 7).padding(.vertical, 3)
                    .background(theme.accentSoft.color, in: RoundedRectangle(cornerRadius: 6))
                }
                .buttonStyle(.plain)
            }
            if !overviewStore.filterState.chips.isEmpty {
                FlowChipsView(chips: overviewStore.filterState.chips, language: model.language, privacyMode: model.privacyMode) { id in
                    overviewStore.filterState.removeChip(id: id)
                    overviewStore.commitFilterChange()
                }
                .frame(height: 22)
                Button(s.t("filter.clearAll")) {
                    overviewStore.filterState.removeAllChips()
                    overviewStore.commitFilterChange()
                }.font(PicoTypography.micro).buttonStyle(.link)
            }
            Spacer(minLength: 0)

            // Right: Coverage summary trigger (`● Collected 11h 47m / 11h 59m ⌄`)
            if let cov = snapshot?.series.coverageSummary, cov.totalSec > 0 {
                let complete = cov.coveredSec >= cov.totalSec
                Button {
                    overviewStore.isCoverageDetailsExpanded.toggle()
                } label: {
                    HStack(spacing: 5) {
                        Circle()
                            .fill(complete ? theme.statusOk.color : theme.statusWarn.color)
                            .frame(width: 6, height: 6)
                        Text(
                            isEn
                                ? "Collected \(TrafficFormatters.formatCoverageDuration(cov.coveredSec, language: model.language)) / \(TrafficFormatters.formatCoverageDuration(cov.totalSec, language: model.language))"
                                : "已采集 \(TrafficFormatters.formatCoverageDuration(cov.coveredSec, language: model.language)) / \(TrafficFormatters.formatCoverageDuration(cov.totalSec, language: model.language))"
                        )
                        .font(PicoTypography.controlMonoDigits)
                        .foregroundStyle(theme.labelSecondary.color)
                        Image(systemName: overviewStore.isCoverageDetailsExpanded ? "chevron.up" : "chevron.down")
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(theme.labelTertiary.color)
                    }
                }
                .buttonStyle(.plain)
            }
        }
        .lineLimit(1)
        .padding(.horizontal, 20)
        .frame(height: 39)
        .background(theme.surfaceSubtle.color)
        .overlay(alignment: .bottom) {
            Rectangle().fill(theme.separator.color).frame(height: 1)
        }
    }

    // MARK: - Alerts & Restrictions

    @ViewBuilder
    private func statusAlerts(isEn: Bool) -> some View {
        if let restriction = overviewStore.tierFilterRestriction {
            HStack(spacing: 10) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(theme.statusWarn.color)
                Text(
                    restriction == "subdomain_archived"
                        ? (isEn ? "Subdomain detail is archived on Hour/Day tiers. Shorten range or clear subdomain filter." : "小时／天层不保留子域细分，请缩短时间范围或移除子域筛选。")
                        : (isEn ? "Process breakdown is unavailable on Day tier. Shorten range or clear process filter." : "天层不提供进程细分，请缩短时间范围或移除进程筛选。")
                )
                .font(PicoTypography.control)
                .foregroundStyle(theme.labelPrimary.color)
                Spacer()
                PicoToolbarPill(action: { overviewStore.selectIntent(.rolling(preset: "12h")) }) {
                    Text(isEn ? "Switch to 12h" : "切回 12h")
                }
                PicoToolbarPill(active: true, action: { overviewStore.removeRestrictedFiltersForTier() }) {
                    Text(isEn ? "Remove Restricted Filter" : "移除受限条件")
                }
            }
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12).fill(theme.statusWarnSoft.color))
        } else if let err = overviewStore.mainError {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.circle.fill").foregroundStyle(theme.statusDanger.color)
                Text(model.privacyMode ? (isEn ? "Query failed (details redacted)" : "查询失败（隐私模式下已隐藏详情）") : err)
                    .font(PicoTypography.control)
                    .foregroundStyle(theme.labelPrimary.color)
                Spacer()
                PicoToolbarPill(action: { overviewStore.manualRefresh() }) {
                    Text(isEn ? "Retry" : "重试")
                }
            }
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12).fill(theme.statusDangerSoft.color))
        }

        if overviewStore.snapshot?.staleFlushTimeout == true {
            HStack(spacing: 8) {
                Image(systemName: "clock.badge.exclamationmark").foregroundStyle(theme.statusWarn.color)
                Text(isEn ? "Recent collector flush timed out; latest seconds may still be pending." : "最新写入刷新超时，最近数秒数据可能尚未落盘。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelPrimary.color)
                Spacer()
                PicoToolbarPill(action: { overviewStore.manualRefresh() }) {
                    Text(isEn ? "Refresh" : "刷新")
                }
            }
            .padding(10)
            .background(RoundedRectangle(cornerRadius: 10).fill(theme.statusWarnSoft.color))
        }
    }

    // MARK: - Traffic totals

    private func kpiGrid(snapshot: OverviewAppliedSnapshot?, fourColumns: Bool, isEn: Bool, s: PicoStrings) -> some View {
        let kpi = snapshot?.kpi ?? .zero
        let scope = overviewStore.filterState.scope
        let down = scope == .proxy ? kpi.proxyDown : (scope == .direct ? kpi.directDown : kpi.proxyDown &+ kpi.directDown)
        let up = scope == .proxy ? kpi.proxyUp : (scope == .direct ? kpi.directUp : kpi.proxyUp &+ kpi.directUp)
        let compare = snapshot?.compare
        let columns = Array(repeating: GridItem(.flexible(minimum: 0), spacing: 12), count: fourColumns ? 4 : 2)
        return LazyVGrid(columns: columns, spacing: 12) {
            trafficCard(isEn ? "Proxy Traffic" : "代理流量", value: TrafficFormatters.formatBytes(kpi.proxyTotal),
                        scope: .proxy, delta: deltaText(compare?.proxyDelta)) {
                transferLine(down: kpi.proxyDown, up: kpi.proxyUp)
            }
            trafficCard(isEn ? "Direct Traffic" : "直连流量", value: TrafficFormatters.formatBytes(kpi.directTotal),
                        scope: .direct, delta: deltaText(compare?.directDelta)) {
                transferLine(down: kpi.directDown, up: kpi.directUp)
            }
            trafficCard(s.t("overview.kpi.proxyShare"), value: kpi.proxyShareText, scope: .all,
                        badge: "\(isEn ? "Total" : "总计") \(TrafficFormatters.formatBytes(kpi.proxyShareDenominator))",
                        delta: compare.map { $0.proxyShareDelta.deltaPp.map { String(format: "%+.1f pp", $0) } ?? "—" }) {
                GeometryReader { geo in
                    let fraction = TrafficFormatters.barFraction(kpi.proxyTotal, of: kpi.proxyShareDenominator)
                    Capsule().fill(theme.rankTrack.color)
                        .overlay(alignment: .leading) {
                            Capsule().fill(theme.accent.color).frame(width: geo.size.width * fraction)
                        }
                }
                .frame(height: 6)
            }
            trafficCard(isEn ? "Connections" : "连接数", value: TrafficFormatters.formatCount(kpi.totalConns),
                        scope: nil, badge: scopeShortBadge(scope, isEn: isEn),
                        delta: deltaText(compare?.connsDelta, count: true)) {
                transferLine(down: down, up: up)
            }
        }
        .redacted(reason: overviewStore.isInitialLoading ? .placeholder : [])
    }

    private func deltaText(_ metric: MetricDeltaDto?, count: Bool = false) -> String? {
        guard let metric else { return nil }
        guard let change = metric.delta else { return "—" }
        let amount = count ? (change > 0 ? "+" : "") + change.formatted() : TrafficFormatters.formatSignedBytes(change)
        return amount + (metric.deltaPct.map { String(format: "  %+.1f%%", $0) } ?? "")
    }

    private func transferLine(down: UInt64, up: UInt64) -> some View {
        HStack(spacing: 8) {
            Text("↓ \(TrafficFormatters.formatBytes(down))").foregroundStyle(theme.listDown.color)
            Text("·").foregroundStyle(theme.labelTertiary.color)
            Text("↑ \(TrafficFormatters.formatBytes(up))").foregroundStyle(theme.listUp.color)
        }
        .font(PicoTypography.microMonoDigits.weight(.medium))
    }

    private func trafficCard<Footer: View>(
        _ title: String, value: String, scope: TrafficScopeValue?, badge: String? = nil, delta: String?,
        @ViewBuilder footer: () -> Footer
    ) -> some View {
        let current = overviewStore.filterState.scope
        let selected = scope == current || (scope == .all && current == .proxyAndDirect)
        let dimmed = (scope == .proxy && current == .direct) || (scope == .direct && current == .proxy)
        let content = VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(title).font(PicoTypography.control).foregroundStyle(theme.labelSecondary.color)
                Spacer(minLength: 0)
                if let badge {
                    if scope == nil {
                        Text(badge).font(PicoTypography.micro.weight(.medium)).foregroundStyle(theme.accent.color)
                            .padding(.horizontal, 6).frame(height: 16)
                            .background(theme.accentSoft.color, in: RoundedRectangle(cornerRadius: 4))
                    } else {
                        Text(badge).font(PicoTypography.controlMonoDigits).foregroundStyle(theme.labelTertiary.color)
                    }
                } else if selected {
                    Circle().fill(theme.accent.color).frame(width: 6, height: 6)
                }
            }
            .frame(height: 18)
            Text(value).font(PicoTypography.kpi).tracking(-0.4)
                .foregroundStyle(scope == .proxy ? theme.listDown.color : theme.labelPrimary.color)
                .frame(height: 31)
            footer().frame(height: 15)
            if let delta {
                Text(delta).font(PicoTypography.microMonoDigits).foregroundStyle(theme.labelSecondary.color).frame(height: 15)
            }
        }
        .lineLimit(1).minimumScaleFactor(0.78)
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(selected ? theme.accent.color : .clear, lineWidth: 1.5))
        .contentShape(RoundedRectangle(cornerRadius: 14))

        return Group {
            if let scope {
                Button {
                    guard current != scope else { return }
                    overviewStore.filterState.scope = scope
                    overviewStore.commitFilterChange()
                } label: { content }
                .buttonStyle(.plain)
                .opacity(dimmed ? 0.72 : 1)
                .accessibilityAddTraits(selected ? .isSelected : [])
            } else {
                content
            }
        }
    }

    private func scopeShortBadge(_ scope: TrafficScopeValue, isEn: Bool) -> String {
        switch scope {
        case .proxy: return isEn ? "Proxy" : "代理"
        case .direct: return isEn ? "Direct" : "直连"
        case .proxyAndDirect: return isEn ? "Proxy+Direct" : "代理+直连"
        case .all: return isEn ? "All" : "全部"
        }
    }

    // MARK: - Main Time-Series Chart Card (1:1 from `1-overview-A.png`)

    @ViewBuilder
    private func mainChartCard(snapshot: OverviewAppliedSnapshot?, isEn: Bool, s: PicoStrings) -> some View {
        let bucketSec = snapshot?.series.bucketSec ?? 900
        VStack(alignment: .leading, spacing: 10) {
            // Card Header: `● Down  ● Up  [15-min buckets]  Drag to zoom · Click point to inspect` | `[Log | Linear]`
            HStack(spacing: 10) {
                HStack(spacing: 5) {
                    Circle().fill(theme.metricDown.color).frame(width: 8, height: 8)
                    Text(isEn ? "Down" : "下载")
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                }
                HStack(spacing: 5) {
                    Circle().fill(theme.metricUp.color).frame(width: 8, height: 8)
                    Text(isEn ? "Up" : "上传")
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                }
                Text(bucketBadgeText(bucketSec: bucketSec, isEn: isEn))
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2.5)
                    .background(RoundedRectangle(cornerRadius: 5).fill(theme.surfaceControl.color))
                Text(isEn ? "Drag to zoom · Click point to inspect" : "拖动缩放 · 点击数据点检视")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelTertiary.color)
                    .lineLimit(1)

                Spacer()
                if snapshot?.series.hasCompareSeries == true {
                    PicoCheckbox(isEn ? "Compare" : "对比", isOn: Binding(
                        get: { overviewStore.compareOverlay },
                        set: { overviewStore.compareOverlay = $0 }
                    ))
                }
                PicoSegmentedControl(
                    options: [
                        PicoSegmentedOption(value: ChartScaleMode.symlog, label: isEn ? "Log" : "对数"),
                        PicoSegmentedOption(value: ChartScaleMode.linear, label: isEn ? "Linear" : "线性"),
                    ],
                    selection: overviewStore.scaleMode,
                    compact: true,
                    onSelect: { overviewStore.scaleMode = $0 }
                )
            }

            if let snap = snapshot {
                TimeSeriesChartView(
                    series: snap.series,
                    scaleMode: overviewStore.scaleMode,
                    showCompare: overviewStore.compareOverlay && snap.series.hasCompareSeries,
                    lockedBucketStartTs: overviewStore.lockedBucketStartTs,
                    isZoomed: overviewStore.zoom != nil,
                    language: model.language,
                    chartHeight: 180,
                    onSelectBucket: { overviewStore.selectBucket(startTs: $0) },
                    onZoomRange: { overviewStore.applyZoom($0) },
                    onResetZoom: { overviewStore.resetZoom() },
                    onToggleCoverageDetails: { overviewStore.isCoverageDetailsExpanded.toggle() }
                )

                if overviewStore.isCoverageDetailsExpanded, let cov = snap.series.coverageSummary {
                    CoverageDetailsPanel(
                        summary: cov,
                        language: model.language,
                        onClose: { overviewStore.isCoverageDetailsExpanded = false }
                    )
                }

                if let lockedTs = overviewStore.lockedBucketStartTs,
                   let idx = snap.series.index(forBucketStartTs: lockedTs) {
                    let pt = snap.series.points[idx]
                    BucketInspectionBar(
                        point: pt,
                        inspection: overviewStore.bucketInspection,
                        isLoading: overviewStore.isInspectingBucket,
                        error: overviewStore.bucketInspectError,
                        language: model.language,
                        privacyMode: model.privacyMode,
                        onZoom: { overviewStore.applyZoom($0) },
                        onInspectApp: { openInspectorForApp(id: $0.id, key: $0.key, name: $0.name) },
                        onInspectDomain: { openInspectorForDomain($0.name) },
                        onClose: { overviewStore.clearBucketLock() }
                    )
                }
            } else if overviewStore.isInitialLoading {
                ProgressView()
                    .frame(maxWidth: .infinity, minHeight: 220)
            } else {
                Text(isEn ? "No traffic data available for this range." : "当前时段暂无流量数据。")
                    .font(PicoTypography.body)
                    .foregroundStyle(theme.labelSecondary.color)
                    .frame(maxWidth: .infinity, minHeight: 190)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .background(RoundedRectangle(cornerRadius: 14).fill(theme.surfaceCard.color))
    }

    private func bucketBadgeText(bucketSec: Int64, isEn: Bool) -> String {
        if bucketSec < 60 {
            return isEn ? "\(bucketSec)-sec buckets" : "\(bucketSec) 秒桶"
        }
        if bucketSec < 3600 {
            let mins = bucketSec / 60
            return isEn ? "\(mins)-min buckets" : "\(mins) 分钟桶"
        }
        if bucketSec < 86400 {
            let hrs = bucketSec / 3600
            return isEn ? "\(hrs)-hour buckets" : "\(hrs) 小时桶"
        }
        return isEn ? "1-day buckets" : "1 天桶"
    }

    // MARK: - Tier 1: Applications & Domains Side-by-Side Cards (`1-overview-long-shot.png`)

    @ViewBuilder
    private func dimensionCard(
        title: String,
        dimension: OverviewDimension,
        panel: DimensionPanelState,
        snapshot: OverviewAppliedSnapshot?,
        isEn: Bool
    ) -> some View {
        let isCompareComparable = snapshot?.compare?.meta.comparable == true
        let topMetricMax: UInt64 = max(1, panel.page.items.map { metricValue(for: $0, sort: panel.sort) }.max() ?? 1)
        let countLabel: String = {
            if panel.liveHasMore100Plus { return "100+" }
            if panel.page.totalCount > UInt64(panel.page.items.count) {
                return "\(panel.page.items.count) / \(panel.page.totalCount)"
            }
            return "\(panel.page.items.count)"
        }()

        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text(title).font(PicoTypography.section).foregroundStyle(theme.labelPrimary.color)
                Text(countLabel).font(PicoTypography.microMonoDigits).foregroundStyle(theme.labelTertiary.color)
                Spacer()
                sortControl(dimension: dimension, currentSort: panel.sort, canDelta: isCompareComparable, isEn: isEn)
            }
            .padding(.horizontal, 16).frame(height: 45)
            Divider()
            ScrollView(.vertical, showsIndicators: false) {
                LazyVStack(spacing: 0) {
                    if panel.page.items.isEmpty {
                        Text(isEn ? "No data in this range." : "当前区间暂无排行记录。")
                            .font(PicoTypography.control).foregroundStyle(theme.labelTertiary.color)
                            .frame(maxWidth: .infinity, minHeight: 380)
                    }
                    ForEach(Array(panel.page.items.enumerated()), id: \.element.stableKey) { idx, item in
                        rankCardRow(item: item, index: idx, dimension: dimension,
                                    sort: panel.sort, maxMetric: topMetricMax, isEn: isEn)
                            .padding(.horizontal, 16)
                            .padding(.vertical, 10)
                        Rectangle().fill(theme.separatorSubtle.color).frame(height: 1)
                    }
                    if let other = panel.page.other {
                        HStack {
                            Text(isEn ? "Other (\(other.itemCount))" : "其余 \(other.itemCount) 项")
                            Spacer()
                            Text(TrafficFormatters.formatBytes(other.totalBytes))
                        }
                        .font(PicoTypography.microMonoDigits)
                        .foregroundStyle(theme.labelSecondary.color).padding(12)
                    }
                    loadMore(panel, dimension: dimension, isEn: isEn)
                }
            }
            .frame(height: 380)
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(theme.surfaceCard.color)
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    @ViewBuilder
    private func loadMore(_ panel: DimensionPanelState, dimension: OverviewDimension, isEn: Bool) -> some View {
        if panel.page.hasMore {
            Button {
                _ = overviewStore.queryDimensionPage(dimension: dimension, appendNextPage: true)
            } label: {
                Text(panel.isLoadingMore ? (isEn ? "Loading…" : "加载中…") : (isEn ? "Load More" : "加载更多"))
                    .font(PicoTypography.control).foregroundStyle(theme.accent.color)
                    .frame(maxWidth: .infinity).padding(.vertical, 8).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(panel.isLoadingMore)
        }
    }

    private func rankFraction(_ item: DeltaRankItem, sort: String, maximum: UInt64) -> CGFloat {
        let bytes = metricValue(for: item, sort: sort)
        guard bytes > 0 else { return 0 }
        let fraction = sort == "down" || sort == "up"
            ? TrafficFormatters.barFraction(bytes, of: maximum) : CGFloat(item.share)
        return min(1, max(0.012, fraction))
    }

    @ViewBuilder
    private func rankCardRow(
        item: DeltaRankItem,
        index: Int,
        dimension: OverviewDimension,
        sort: String,
        maxMetric: UInt64,
        isEn: Bool
    ) -> some View {
        let displayTitle = maskedRankName(item: item, dimension: dimension)
        let primaryVal = metricValue(for: item, sort: sort)
        let ratio = rankFraction(item, sort: sort, maximum: maxMetric)
        let barColor = PicoThemePalette.itemBarColor(at: index)
        let canExpandApp = dimension == .app && item.childCount > 0 && overviewStore.canDrilldownProcesses
        let canExpandDom = dimension == .domain && overviewStore.domainMode == "root" && item.childCount > 0 && overviewStore.canDrilldownSubdomains

        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 10) {
                if dimension == .app {
                    AppIconView(
                        rowIdentity: "ov-app-\(item.id)",
                        cacheKey: item.iconCache,
                        iconsDirectory: model.iconsDirectoryURL,
                        loader: model.shellCoordinator.iconLoader,
                        privacyMode: model.privacyMode,
                        size: 20
                    )
                }

                VStack(alignment: .leading, spacing: 4) {
                    // Line 1: Name + Bytes + Share %
                    HStack(spacing: 8) {
                        Text(displayTitle)
                            .font(dimension == .domain ? PicoTypography.code : PicoTypography.control)
                            .foregroundStyle(theme.labelPrimary.color)
                            .lineLimit(1)

                        Spacer(minLength: 4)

                        Text(TrafficFormatters.formatBytes(primaryVal))
                            .font(PicoTypography.controlMonoDigits)
                            .fontWeight(.semibold)
                            .foregroundStyle(theme.labelPrimary.color)
                        Text(String(format: "%.1f%%", item.share * 100.0))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelTertiary.color)
                            .frame(width: 44, alignment: .trailing)
                    }

                    // Line 2: Processes/Subdomains pill or conn count + Down/Up compact
                    HStack(spacing: 8) {
                        if canExpandApp {
                            Button {
                                overviewStore.toggleAppProcesses(appId: item.id)
                            } label: {
                                HStack(spacing: 3) {
                                    Text(isEn ? "\(item.childCount) processes" : "\(item.childCount) 个进程")
                                    Image(systemName: overviewStore.expandedAppProcesses[item.id] != nil ? "chevron.down" : "chevron.right")
                                        .font(.system(size: 8.5, weight: .semibold))
                                }
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1.5)
                                .background(RoundedRectangle(cornerRadius: 4).fill(theme.surfaceControl.color))
                            }
                            .buttonStyle(.plain)
                        } else if canExpandDom {
                            Button {
                                overviewStore.toggleDomainChildren(rootDomain: item.key)
                            } label: {
                                HStack(spacing: 3) {
                                    Text(isEn ? "\(item.childCount) subdomains" : "\(item.childCount) 个子域")
                                    Image(systemName: overviewStore.expandedDomainChildren[item.key] != nil ? "chevron.down" : "chevron.right")
                                        .font(.system(size: 8.5, weight: .semibold))
                                }
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1.5)
                                .background(RoundedRectangle(cornerRadius: 4).fill(theme.surfaceControl.color))
                            }
                            .buttonStyle(.plain)
                        } else {
                            Text(isEn ? "\(TrafficFormatters.formatCount(item.connCount)) conns" : "\(TrafficFormatters.formatCount(item.connCount)) 连接")
                                .font(PicoTypography.microMonoDigits)
                                .foregroundStyle(theme.labelTertiary.color)
                        }

                        Spacer()

                        HStack(spacing: 6) {
                            Text("↓ \(TrafficFormatters.formatCompactBytes(item.downBytes))")
                                .foregroundStyle(theme.listDown.color)
                            Text("↑ \(TrafficFormatters.formatCompactBytes(item.upBytes))")
                                .foregroundStyle(theme.listUp.color)
                        }
                        .font(PicoTypography.microMonoDigits)
                    }

                    // Line 3: Slim 2.5pt colored proportion bar
                    GeometryReader { g in
                        ZStack(alignment: .leading) {
                            Capsule().fill(theme.rankTrack.color)
                            Capsule()
                                .fill(barColor)
                                .frame(width: g.size.width * ratio)
                        }
                    }
                    .frame(height: 2.5)
                }
            }
            .contentShape(Rectangle())
            .onTapGesture { addFilterChip(for: item, dimension: dimension, exclude: false) }
            .contextMenu {
                Button(isEn ? "Filter by this item" : "仅看此项") {
                    addFilterChip(for: item, dimension: dimension, exclude: false)
                }
                Button(isEn ? "Exclude this item" : "排除此项") {
                    addFilterChip(for: item, dimension: dimension, exclude: true)
                }
                if !model.privacyMode {
                    Button(model.strings.t("ctx.inspectLive")) {
                        coordinator.switchPage(to: .connections)
                        coordinator.pages?.connectionsStore.setTab("active")
                        coordinator.pages?.connectionsStore.updateSearch(item.name, immediate: true)
                    }
                }
                Divider()
                Button(isEn ? "Inspect Profile…" : "查看实体详情…") {
                    if dimension == .app {
                        openInspectorForApp(id: item.id, key: item.stableKey, name: item.name)
                    } else {
                        openInspectorForDomain(item.name)
                    }
                }
            }

            if dimension == .app, let drill = overviewStore.expandedAppProcesses[item.id] {
                drilldownList(drill: drill, isDomain: false, isEn: isEn)
            }
            if dimension == .domain, let drill = overviewStore.expandedDomainChildren[item.key] {
                drilldownList(drill: drill, isDomain: true, isEn: isEn)
            }
        }
    }

    // MARK: - Tier 2: Full-Width Routing Rules Card (`1-overview-long-shot.png`)

    @ViewBuilder
    private func routingRulesCard(
        panel: DimensionPanelState,
        snapshot: OverviewAppliedSnapshot?,
        isEn: Bool,
        s: PicoStrings
    ) -> some View {
        let isCompareComparable = snapshot?.compare?.meta.comparable == true
        let topMetricMax: UInt64 = max(1, panel.page.items.map { metricValue(for: $0, sort: panel.sort) }.max() ?? 1)

        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(isEn ? "Routing Rules" : "分流规则")
                    .font(PicoTypography.section)
                    .foregroundStyle(theme.labelPrimary.color)
                Text("\(panel.page.totalCount)")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelTertiary.color)
                Spacer()
                sortControl(dimension: .rule, currentSort: panel.sort, canDelta: isCompareComparable, isEn: isEn)
            }
            .padding(.horizontal, 16).frame(height: 45)
            Divider()
            ScrollView(.vertical, showsIndicators: false) {
                VStack(spacing: 10) {
                    if panel.page.items.isEmpty {
                        Text(isEn ? "No routing rules recorded." : "暂无规则命中记录。")
                            .font(PicoTypography.control)
                            .foregroundStyle(theme.labelTertiary.color)
                            .frame(maxWidth: .infinity, minHeight: 72)
                    } else {
                        // Table header
                        HStack(spacing: 12) {
                            Text(isEn ? "Rule" : "规则").frame(maxWidth: .infinity, alignment: .leading)
                            Text(isEn ? "Policy Group" : "策略组").frame(width: 170, alignment: .leading)
                            Text(isEn ? "Down / Up" : "下载 / 上传").frame(width: 140, alignment: .trailing)
                            Text(isEn ? "Total & Share" : "总量 / 占比").frame(width: 132, alignment: .trailing)
                        }
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelTertiary.color)
                        .padding(.bottom, 2)

                        Rectangle().fill(theme.separator.color).frame(height: 0.75)

                        LazyVStack(spacing: 14) {
                            ForEach(Array(panel.page.items.enumerated()), id: \.element.stableKey) { idx, item in
                                let primaryVal = metricValue(for: item, sort: panel.sort)
                                let ratio = rankFraction(item, sort: panel.sort, maximum: topMetricMax)
                                let barColor = PicoThemePalette.itemBarColor(at: idx)
                                let isMatch = item.name.trimmingCharacters(in: .whitespacesAndNewlines).uppercased() == "MATCH"

                                VStack(alignment: .leading, spacing: 5) {
                                    HStack(spacing: 12) {
                                        HStack(spacing: 6) {
                                            Button {
                                                addFilterChip(for: item, dimension: .rule, exclude: false)
                                            } label: {
                                                Text(PrivacyRedactor.shared.maskRule(item.name, language: model.language, active: model.privacyMode))
                                                    .font(PicoTypography.code)
                                                    .fontWeight(.medium)
                                                    .foregroundStyle(theme.labelPrimary.color)
                                                    .lineLimit(1)
                                            }
                                            .buttonStyle(.plain)

                                            if isMatch {
                                                Text(isEn ? "Fallback" : "兜底")
                                                    .font(.system(size: 10, weight: .semibold))
                                                    .foregroundStyle(theme.statusWarn.color)
                                                    .padding(.horizontal, 5)
                                                    .padding(.vertical, 1.5)
                                                    .background(RoundedRectangle(cornerRadius: 4).fill(theme.statusWarnSoft.color))

                                                Button {
                                                    coordinator.pages?.routingAuditStore.selectTab(.matchFallback)
                                                    coordinator.switchPage(to: .audit)
                                                } label: {
                                                    HStack(spacing: 2) {
                                                        Text(isEn ? "Audit" : "审计")
                                                        Image(systemName: "chevron.right").font(.system(size: 8.5, weight: .semibold))
                                                    }
                                                    .font(.system(size: 10, weight: .semibold))
                                                    .foregroundStyle(theme.accent.color)
                                                    .padding(.horizontal, 6)
                                                    .padding(.vertical, 1.5)
                                                    .background(RoundedRectangle(cornerRadius: 4).fill(theme.accentSoft.color))
                                                }
                                                .buttonStyle(.plain)
                                            }
                                        }
                                        .frame(maxWidth: .infinity, alignment: .leading)

                                        Group {
                                            if let group = item.targetGroup, !group.isEmpty {
                                                Text("→ \(PrivacyRedactor.shared.maskProxyGroup(group, language: model.language, active: model.privacyMode))")
                                                    .font(PicoTypography.micro)
                                                    .fontWeight(.medium)
                                                    .foregroundStyle(theme.accent.color)
                                                    .lineLimit(1)
                                                    .padding(.horizontal, 8)
                                                    .padding(.vertical, 2.5)
                                                    .background(RoundedRectangle(cornerRadius: 5).fill(theme.accentSoft.color))
                                            } else {
                                                Text("—").font(PicoTypography.micro).foregroundStyle(theme.labelTertiary.color)
                                            }
                                        }
                                        .frame(width: 170, alignment: .leading)

                                        HStack(spacing: 5) {
                                            Text("↓\(TrafficFormatters.formatCompactBytes(item.downBytes))")
                                                .foregroundStyle(theme.listDown.color)
                                            Text("↑\(TrafficFormatters.formatCompactBytes(item.upBytes))")
                                                .foregroundStyle(theme.listUp.color)
                                        }
                                        .font(PicoTypography.microMonoDigits)
                                        .frame(width: 140, alignment: .trailing)

                                        HStack(spacing: 8) {
                                            Text(TrafficFormatters.formatBytes(primaryVal))
                                                .font(PicoTypography.controlMonoDigits)
                                                .fontWeight(.semibold)
                                                .foregroundStyle(theme.labelPrimary.color)
                                            Text(String(format: "%.1f%%", item.share * 100.0))
                                                .font(PicoTypography.microMonoDigits)
                                                .foregroundStyle(theme.labelTertiary.color)
                                                .frame(width: 44, alignment: .trailing)
                                        }
                                        .frame(width: 132, alignment: .trailing)
                                    }

                                    GeometryReader { g in
                                        ZStack(alignment: .leading) {
                                            Capsule().fill(theme.rankTrack.color)
                                            Capsule()
                                                .fill(barColor)
                                                .frame(width: g.size.width * ratio)
                                        }
                                    }
                                    .frame(height: 2.5)
                                }
                            }
                        }
                    }
                    loadMore(panel, dimension: .rule, isEn: isEn)
                }
                .padding(.horizontal, 16).padding(.vertical, 10)
            }
            .frame(height: 310)
        }
        .background(theme.surfaceCard.color)
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    // MARK: - Tier 3: Full-Width Proxies & Policy Groups Card (`1-overview-long-shot.png`)

    @ViewBuilder
    private func proxiesCard(
        panel: DimensionPanelState,
        snapshot: OverviewAppliedSnapshot?,
        isEn: Bool,
        s: PicoStrings
    ) -> some View {
        let isCompareComparable = snapshot?.compare?.meta.comparable == true
        let items = panel.page.items
        let totalSum = max(1, items.reduce(UInt64(0)) { $0 &+ metricValue(for: $1, sort: panel.sort) })

        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(isEn ? "Proxies & Policy Groups" : "出口节点与策略组")
                    .font(PicoTypography.section)
                    .foregroundStyle(theme.labelPrimary.color)
                Text("\(panel.page.totalCount)")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelTertiary.color)
                Spacer()
                sortControl(dimension: .proxy, currentSort: panel.sort, canDelta: isCompareComparable, isEn: isEn)
                PicoSegmentedControl(
                    options: [
                        PicoSegmentedOption(value: "exit", label: isEn ? "Exit Node" : "出口节点"),
                        PicoSegmentedOption(value: "group", label: isEn ? "Policy Group" : "策略组"),
                    ],
                    selection: overviewStore.proxyMode,
                    compact: true,
                    onSelect: { overviewStore.setProxyMode($0) }
                )
            }
            .padding(.horizontal, 16).frame(height: 45)
            Divider()
            ScrollView(.vertical, showsIndicators: false) {
                VStack(spacing: 10) {
                    if items.isEmpty {
                        Text(isEn ? "No proxy nodes recorded." : "暂无节点流量记录。")
                            .font(PicoTypography.control)
                            .foregroundStyle(theme.labelTertiary.color)
                            .frame(maxWidth: .infinity, minHeight: 60)
                    } else {
                        // Full-width stacked colored bar
                        GeometryReader { g in
                            HStack(spacing: 1) {
                                ForEach(Array(items.enumerated()), id: \.element.stableKey) { idx, item in
                                    let val = metricValue(for: item, sort: panel.sort)
                                    let frac = TrafficFormatters.barFraction(val, of: totalSum)
                                    if frac > 0.002 {
                                        Rectangle()
                                            .fill(PicoThemePalette.itemBarColor(at: idx))
                                            .frame(width: max(3, g.size.width * frac))
                                    }
                                }
                            }
                            .clipShape(Capsule())
                        }
                        .frame(height: 10)

                        // Multi-column node cards grid
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 250, maximum: 340), spacing: 10)], spacing: 10) {
                            ForEach(Array(items.enumerated()), id: \.element.stableKey) { idx, item in
                                let col = PicoThemePalette.itemBarColor(at: idx)
                                let val = metricValue(for: item, sort: panel.sort)
                                let ratio = min(1.0, max(0.02, TrafficFormatters.barFraction(val, of: totalSum)))
                                let label = overviewStore.proxyMode == "group"
                                    ? PrivacyRedactor.shared.maskProxyGroup(item.name, language: model.language, active: model.privacyMode)
                                    : PrivacyRedactor.shared.maskProxyNode(item.name, language: model.language, active: model.privacyMode)

                                Button {
                                    addFilterChip(for: item, dimension: .proxy, exclude: false)
                                } label: {
                                    VStack(alignment: .leading, spacing: 7) {
                                        HStack(spacing: 6) {
                                            Circle().fill(col).frame(width: 7, height: 7)
                                            Text(label)
                                                .font(PicoTypography.control)
                                                .fontWeight(.medium)
                                                .foregroundStyle(theme.labelPrimary.color)
                                                .lineLimit(1)
                                            Spacer()
                                            Text(String(format: "%.1f%%", item.share * 100.0))
                                                .font(PicoTypography.microMonoDigits)
                                                .foregroundStyle(theme.labelTertiary.color)
                                        }
                                        HStack {
                                            Text(TrafficFormatters.formatBytes(val))
                                                .font(PicoTypography.controlMonoDigits)
                                                .fontWeight(.semibold)
                                                .foregroundStyle(theme.labelPrimary.color)
                                            Spacer()
                                            HStack(spacing: 5) {
                                                Text("↓\(TrafficFormatters.formatCompactBytes(item.downBytes))")
                                                    .foregroundStyle(theme.listDown.color)
                                                Text("↑\(TrafficFormatters.formatCompactBytes(item.upBytes))")
                                                    .foregroundStyle(theme.listUp.color)
                                            }
                                            .font(PicoTypography.microMonoDigits)
                                        }
                                        GeometryReader { g in
                                            ZStack(alignment: .leading) {
                                                Capsule().fill(theme.rankTrack.color)
                                                Capsule().fill(col).frame(width: max(4, g.size.width * ratio))
                                            }
                                        }
                                        .frame(height: 2.5)
                                    }
                                    .padding(11)
                                    .background(RoundedRectangle(cornerRadius: 10).fill(theme.surfaceSubtle.color))
                                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(theme.separator.color, lineWidth: 0.6))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    loadMore(panel, dimension: .proxy, isEn: isEn)
                }
                .padding(.horizontal, 16).padding(.vertical, 10)
            }
            .frame(height: 172)
        }
        .background(theme.surfaceCard.color)
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    // MARK: - Helpers

    private func sortControl(dimension: OverviewDimension, currentSort: String, canDelta: Bool, isEn: Bool) -> some View {
        var opts: [PicoSegmentedOption<String>] = [
            PicoSegmentedOption(value: "total", label: isEn ? "All" : "总量"),
            PicoSegmentedOption(value: "down", label: "↓"),
            PicoSegmentedOption(value: "up", label: "↑"),
        ]
        if canDelta {
            opts.append(PicoSegmentedOption(value: currentSort == "delta_asc" ? "delta_asc" : "delta_desc", label: "Δ"))
        }
        return PicoSegmentedControl(
            options: opts,
            selection: currentSort,
            compact: true,
            onSelect: { next in
                let chosen = (next == "delta_desc" && currentSort == "delta_desc") ? "delta_asc" : next
                _ = overviewStore.queryDimensionPage(dimension: dimension, sort: chosen)
            }
        )
    }

    private func metricValue(for item: DeltaRankItem, sort: String) -> UInt64 {
        switch sort {
        case "down": return item.downBytes
        case "up": return item.upBytes
        default: return item.totalBytes
        }
    }

    @ViewBuilder
    private func drilldownList(drill: DrilldownState, isDomain: Bool, isEn: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if drill.isLoading {
                ProgressView().controlSize(.small)
            } else if let err = drill.error {
                Text(err).font(PicoTypography.micro).foregroundStyle(theme.statusDanger.color)
            } else {
                ForEach(drill.items) { child in
                    HStack {
                        Text(
                            isDomain
                                ? PrivacyRedactor.shared.maskDomain(child.name, active: model.privacyMode)
                                : PrivacyRedactor.shared.maskProcessName(child.name, stableKey: child.key, language: model.language, active: model.privacyMode)
                        )
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                        .lineLimit(1)
                        Spacer()
                        Text(TrafficFormatters.formatBytes(child.totalBytes))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelTertiary.color)
                    }
                    .contentShape(Rectangle())
                    .onTapGesture {
                        toggleFilter(TrafficFilterChip(kind: isDomain ? .domain : .process,
                                                     entityId: isDomain ? nil : child.id, value: child.key,
                                                     stableKey: child.key, label: child.name))
                    }
                }
            }
        }
        .padding(.leading, 34)
        .padding(.vertical, 4)
    }

    private func maskedRankName(item: DeltaRankItem, dimension: OverviewDimension) -> String {
        let r = PrivacyRedactor.shared
        switch dimension {
        case .app: return r.maskAppName(item.name, stableKey: item.stableKey, language: model.language, active: model.privacyMode)
        case .domain: return r.maskDomain(item.name, active: model.privacyMode)
        case .proxy:
            return overviewStore.proxyMode == "group"
                ? r.maskProxyGroup(item.name, language: model.language, active: model.privacyMode)
                : r.maskProxyNode(item.name, language: model.language, active: model.privacyMode)
        case .rule: return r.maskRule(item.name, language: model.language, active: model.privacyMode)
        }
    }

    private func addFilterChip(for item: DeltaRankItem, dimension: OverviewDimension, exclude: Bool) {
        let kind: FilterChipKind
        switch dimension {
        case .app: kind = .app
        case .domain: kind = .domain
        case .proxy: kind = (overviewStore.proxyMode == "group") ? .entryGroup : .exitNode
        case .rule: kind = .rule
        }
        let chip = TrafficFilterChip(
            kind: kind,
            mode: exclude ? .exclude : .include,
            entityId: (kind == .app || kind == .rule) ? item.id : nil,
            value: item.key,
            stableKey: item.stableKey,
            label: item.name
        )
        toggleFilter(chip)
    }

    private func toggleFilter(_ chip: TrafficFilterChip) {
        if overviewStore.filterState.chips.contains(where: { $0.id == chip.id && $0.mode == chip.mode }) {
            overviewStore.filterState.removeChip(id: chip.id)
        } else {
            overviewStore.filterState.upsertChip(chip)
        }
        overviewStore.commitFilterChange()
    }

    private func openInspectorForApp(id: UInt32, key: String, name: String) {
        model.workspaceStore.openInspector(
            EntityInspectorTarget(
                entityType: "app",
                appId: id,
                appKey: key,
                appName: name,
                sourceRoute: .overview,
                sourceIntent: overviewStore.intent,
                sourceZoom: overviewStore.zoom,
                sourceAnchorTs: overviewStore.snapshot?.anchorTs,
                sourceFilter: overviewStore.filterState.toDimensionFilter()
            )
        )
    }

    private func openInspectorForDomain(_ domain: String) {
        model.workspaceStore.openInspector(
            EntityInspectorTarget(
                entityType: "domain",
                domain: domain,
                sourceRoute: .overview,
                sourceIntent: overviewStore.intent,
                sourceZoom: overviewStore.zoom,
                sourceAnchorTs: overviewStore.snapshot?.anchorTs,
                sourceFilter: overviewStore.filterState.toDimensionFilter()
            )
        )
    }
}
