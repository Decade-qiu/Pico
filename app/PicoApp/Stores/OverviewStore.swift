import Foundation
import Observation

// MARK: - Overview State Models

public enum OverviewDimension: String, CaseIterable, Identifiable, Sendable {
    case app
    case domain
    case proxy
    case rule

    public var id: String { rawValue }
}

public struct OverviewQueryKey: Sendable, Equatable, Hashable {
    public let intent: RangeIntent
    public let zoom: ExplicitRange?
    public let compare: CompareConfig
    public let filter: TrafficFilterState
    public let domainMode: String
    public let proxyMode: String
    public let appSort: String
    public let domainSort: String
    public let proxySort: String
    public let ruleSort: String

    public var isLiveOneMinute: Bool {
        zoom == nil && intent == .rolling(preset: "1m")
    }

    public var isLiveFiveMinute: Bool {
        zoom == nil && intent == .rolling(preset: "5m")
    }

    public var isLivePreset: Bool {
        isLiveOneMinute || isLiveFiveMinute
    }

    public var fingerprint: String {
        "\(intent)|\(String(describing: zoom))|\(compare.mode)|\(compare.customStartDate ?? "")|\(filter.scope.rawValue)|\(filter.protocolFilter ?? "")|\(filter.chips.map { [$0.mode.rawValue, $0.id] })|\(domainMode)|\(proxyMode)|\(appSort)|\(domainSort)|\(proxySort)|\(ruleSort)"
    }
}

public struct OverviewKPIState: Sendable, Equatable {
    public let proxyUp: UInt64
    public let proxyDown: UInt64
    public let directUp: UInt64
    public let directDown: UInt64
    public let rejectUp: UInt64
    public let rejectDown: UInt64
    public let totalConns: UInt64
    public let activeTotalBytes: UInt64

    public var proxyTotal: UInt64 { proxyUp &+ proxyDown }
    public var directTotal: UInt64 { directUp &+ directDown }
    /// Denominator strictly equals proxy + direct (excludes reject & unknown).
    public var proxyShareDenominator: UInt64 { proxyTotal &+ directTotal }
    public var proxyShareText: String {
        TrafficFormatters.formatTrafficShare(part: proxyTotal, total: proxyShareDenominator)
    }

    public static let zero = OverviewKPIState(
        proxyUp: 0, proxyDown: 0, directUp: 0, directDown: 0,
        rejectUp: 0, rejectDown: 0, totalConns: 0, activeTotalBytes: 0
    )
}

public struct DimensionPanelState: Sendable, Equatable {
    public var page: RankedDimensionPage = .empty
    public var search: String = ""
    public var sort: String = "total"
    public var isLoadingMore: Bool = false
    public var error: String?
    public var liveHasMore100Plus: Bool = false
}

public struct DrilldownState: Sendable, Equatable {
    public var isLoading: Bool = false
    public var items: [RankItem] = []
    public var error: String?
}

public struct OverviewAppliedSnapshot: Sendable, Equatable {
    public let queryKey: OverviewQueryKey
    public let anchorTs: Int64
    public let isLiveMode: Bool
    public let rangeMeta: ResolvedRangeMeta?
    public let kpi: OverviewKPIState
    public let series: TrafficChartSeries
    public let staleFlushTimeout: Bool
    public let compare: CompareSummaryDto?
    public let dataTier: String
}

/// `@MainActor @Observable` Overview store managing atomic query replacement, exact 1m/5m/history
/// time boundaries, independent per-dimension paging, on-demand drilldowns, locked bucket inspect,
/// saved views, and frozen export generation.
@MainActor
@Observable
public final class OverviewStore {
    // Query controls (saved in WindowSessionSnapshot allowlist)
    public var intent: RangeIntent = .rolling(preset: "12h")
    public var zoom: ExplicitRange?
    public var compareMode: String = "off" // off | previous_period | custom
    public var compareCustomStart: SavedCompareCustomStart?
    public var compareOverlay: Bool = true
    public var filterState: TrafficFilterState = TrafficFilterState(scope: .proxy)
    public var domainMode: String = "root" // root | full
    public var proxyMode: String = "exit" // exit | group
    public var scaleMode: ChartScaleMode = .symlog
    public var isOverviewPaused: Bool = false
    public var anchorTs: Int64 = 0

    // Applied atomic snapshot
    public private(set) var snapshot: OverviewAppliedSnapshot?
    public private(set) var isInitialLoading: Bool = false
    public private(set) var isRefreshing: Bool = false
    public private(set) var mainError: String?
    public private(set) var tierFilterRestriction: String? // subdomain_archived | process_day
    public private(set) var lastSuccessTs: Int64?

    // Four-dimension ranking states
    public var appPanel = DimensionPanelState()
    public var domainPanel = DimensionPanelState()
    public var proxyPanel = DimensionPanelState()
    public var rulePanel = DimensionPanelState()

    // On-demand drilldowns (released on collapse)
    public private(set) var expandedAppProcesses: [UInt32: DrilldownState] = [:]
    public private(set) var expandedDomainChildren: [String: DrilldownState] = [:]

    // Coverage details & locked bucket inspection
    public var isCoverageDetailsExpanded: Bool = false
    public private(set) var lockedBucketStartTs: Int64?
    public private(set) var bucketInspection: BucketInspectionDto?
    public private(set) var isInspectingBucket: Bool = false
    public private(set) var bucketInspectError: String?

    // Saved Views
    public private(set) var savedViews: [SavedViewDto] = []
    public private(set) var savedViewsError: String?
    public private(set) var pendingSavedViewApplication: (view: SavedViewDto, resolved: ResolvedSavedViewChipsDto)?
    public var exportPreviewTrigger: UInt64 = 0

    // Lifecycle & concurrency context
    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private let clock: any PicoClock
    @ObservationIgnored private let channels = RequestChannelPool()
    @ObservationIgnored private var refreshTimerTask: Task<Void, Never>?
    @ObservationIgnored private var windowGeneration: UInt64 = 1
    @ObservationIgnored private var pageActivationSeq: UInt64 = 1
    @ObservationIgnored private var privacyGeneration: UInt64 = 0
    @ObservationIgnored private var isVisible: Bool = false
    @ObservationIgnored private var overviewRefreshSec: UInt32 = 10
    @ObservationIgnored private var lastBucketInspectKey: String = ""
    @ObservationIgnored private var lastDrilldownRefreshAt: Int64 = 0

    public init(service: any PicoTrafficService, clock: any PicoClock = SystemPicoClock()) {
        self.service = service
        self.clock = clock
        self.anchorTs = clock.nowUnixSec
    }

    public var currentCompareConfig: CompareConfig {
        guard !currentQueryKey.isLivePreset, compareMode != "off" else {
            return .off
        }
        return CompareConfig(
            mode: compareMode,
            customStartDate: compareCustomStart?.date,
            customStartTime: compareCustomStart?.time,
            customStartUtcOffsetSec: compareCustomStart?.utcOffsetSec
        )
    }

    public var currentQueryKey: OverviewQueryKey {
        OverviewQueryKey(
            intent: intent,
            zoom: zoom,
            compare: (zoom == nil && intent.isLivePreset) ? .off : CompareConfig(
                mode: compareMode,
                customStartDate: compareCustomStart?.date,
                customStartTime: compareCustomStart?.time,
                customStartUtcOffsetSec: compareCustomStart?.utcOffsetSec
            ),
            filter: filterState,
            domainMode: domainMode,
            proxyMode: proxyMode,
            appSort: appPanel.sort,
            domainSort: domainPanel.sort,
            proxySort: proxyPanel.sort,
            ruleSort: rulePanel.sort
        )
    }

    public var effectiveDataTier: String {
        snapshot?.dataTier ?? (currentQueryKey.isLivePreset ? "second" : "minute")
    }

    public var canDrilldownProcesses: Bool {
        effectiveDataTier != "day"
    }

    public var canDrilldownSubdomains: Bool {
        effectiveDataTier == "second" || effectiveDataTier == "minute"
    }

    // MARK: - Exact Time Window Boundaries (Verified by T06)

    /// Computes inclusive `[start, end]` live bounds for `1m` (`[T-59, T]`) and `5m` (`[floor(T/5)*5 - 59*5, T]`).
    public static func liveWindowBounds(nowTs: Int64, isFiveMinute: Bool) -> (startTs: Int64, endTs: Int64) {
        if isFiveMinute {
            let rem = ((nowTs % 5) + 5) % 5
            let currentBucketStart = nowTs - rem
            return (currentBucketStart - 59 * 5, nowTs)
        } else {
            return (nowTs - 59, nowTs)
        }
    }

    /// Computes drilldown `TrafficFilter` bounds and `explicitHalfOpen` flag:
    /// - Live: parent `TrafficFilter` with `explicitHalfOpen = false`
    /// - History: `[effectiveStartTs, isFixedHistory ? effectiveEndTs : cutoffTs + 1]` with `explicitHalfOpen = true`
    public func drilldownBounds() -> (startTs: Int64, endTs: Int64, explicitHalfOpen: Bool) {
        if let snap = snapshot, !snap.isLiveMode, let meta = snap.rangeMeta {
            let end = meta.isFixedHistory ? meta.effectiveEndTs : (meta.cutoffTs + 1)
            return (meta.effectiveStartTs, end, true)
        }
        let bounds = Self.liveWindowBounds(nowTs: anchorTs, isFiveMinute: currentQueryKey.isLiveFiveMinute)
        return (bounds.startTs, bounds.endTs, false)
    }

    // MARK: - Session Restore & Persistence

    public func restore(from session: WindowSessionSnapshot) {
        intent = session.overviewRangeIntent
        zoom = session.overviewZoom
        compareMode = session.overviewCompareMode
        compareCustomStart = session.overviewCompareCustomStart
        compareOverlay = session.overviewCompareOverlay
        let scope = TrafficScopeValue.normalize(session.overviewScope, fallback: .proxy)
        let chips = session.overviewChips.compactMap { saved -> TrafficFilterChip? in
            guard let kind = FilterChipKind(rawValue: saved.kind) else { return nil }
            return TrafficFilterChip(
                kind: kind,
                mode: saved.mode == "exclude" ? .exclude : .include,
                entityId: session.overviewEntityIDs?[saved.kind + ":" + saved.stableKey],
                value: saved.stableKey,
                stableKey: saved.stableKey,
                label: saved.label
            )
        }
        filterState = TrafficFilterState(scope: scope, protocolFilter: session.overviewProtocol, chips: chips)
        domainMode = session.overviewDomainMode
        proxyMode = session.overviewProxyMode
        scaleMode = ChartScaleMode(rawValue: session.overviewScale) ?? .symlog
        isOverviewPaused = session.overviewPaused
        anchorTs = session.overviewAnchorTs ?? clock.nowUnixSec
        appPanel.sort = session.overviewAppSort
        domainPanel.sort = session.overviewDomainSort
        proxyPanel.sort = session.overviewProxySort
        rulePanel.sort = session.overviewRuleSort
    }

    public func persist(into session: inout WindowSessionSnapshot) {
        session.overviewRange = intent.rollingPreset ?? "custom"
        session.overviewRangeIntent = intent
        session.overviewZoom = zoom
        session.overviewCompareMode = compareMode
        session.overviewCompareCustomStart = compareCustomStart
        session.overviewCompareOverlay = compareOverlay
        session.overviewScope = filterState.scope.rawValue
        session.overviewProtocol = filterState.protocolFilter
        session.overviewChips = filterState.chips.map { $0.toSavedChip() }
        session.overviewEntityIDs = filterState.chips.reduce(into: [:]) { ids, chip in
            if let entityId = chip.entityId { ids[chip.id] = entityId }
        }
        session.overviewDomainMode = domainMode
        session.overviewProxyMode = proxyMode
        session.overviewScale = scaleMode.rawValue
        session.overviewPaused = isOverviewPaused
        session.overviewAnchorTs = isOverviewPaused ? anchorTs : nil
        session.overviewAppSort = appPanel.sort
        session.overviewDomainSort = domainPanel.sort
        session.overviewProxySort = proxyPanel.sort
        session.overviewRuleSort = rulePanel.sort
    }

    // MARK: - Lifecycle Events

    public func activate(
        windowGeneration: UInt64,
        pageActivationSeq: UInt64,
        privacyGeneration: UInt64,
        refreshSec: UInt32
    ) {
        self.windowGeneration = windowGeneration
        self.pageActivationSeq = pageActivationSeq
        self.privacyGeneration = privacyGeneration
        self.overviewRefreshSec = refreshSec
        self.isVisible = true
        if !isOverviewPaused {
            anchorTs = clock.nowUnixSec
        }
        reloadMain(automatic: false, conditionChanged: snapshot?.queryKey != currentQueryKey)
        scheduleAutoRefreshTimer()
    }

    public func deactivate() {
        isVisible = false
        stopAutoRefreshTimer()
        channels.cancelAll()
    }

    public func handlePrivacyChanged(enabled: Bool, newGeneration: UInt64) {
        privacyGeneration = newGeneration
        channels.cancelAll()
        if enabled {
            filterState.scrubKeywordsForPrivacy()
            appPanel.search = ""
            domainPanel.search = ""
            proxyPanel.search = ""
            rulePanel.search = ""
        }
        if isVisible {
            reloadMain(automatic: false, conditionChanged: true)
        }
    }

    public func updateRefreshPreference(_ sec: UInt32) {
        overviewRefreshSec = sec
        scheduleAutoRefreshTimer()
    }

    // MARK: - User Actions

    public func selectIntent(_ next: RangeIntent) {
        intent = next
        zoom = nil
        clearBucketLock()
        if next.isLivePreset {
            compareMode = "off"
        }
        anchorTs = clock.nowUnixSec
        reloadMain(automatic: false, conditionChanged: true)
        scheduleAutoRefreshTimer()
    }

    public func applyZoom(_ range: ExplicitRange) {
        guard range.isValid else { return }
        zoom = range
        clearBucketLock()
        reloadMain(automatic: false, conditionChanged: true)
        scheduleAutoRefreshTimer()
    }

    public func resetZoom() {
        guard zoom != nil else { return }
        zoom = nil
        clearBucketLock()
        reloadMain(automatic: false, conditionChanged: true)
        scheduleAutoRefreshTimer()
    }

    public func setCompare(mode: String, customStart: SavedCompareCustomStart? = nil) {
        guard !currentQueryKey.isLivePreset else {
            compareMode = "off"
            return
        }
        compareMode = mode
        if let customStart { compareCustomStart = customStart }
        reloadMain(automatic: false, conditionChanged: true)
        scheduleAutoRefreshTimer()
    }

    public func setOverviewPaused(_ paused: Bool) {
        isOverviewPaused = paused
        if paused {
            stopAutoRefreshTimer()
        } else {
            anchorTs = clock.nowUnixSec
            reloadMain(automatic: false, conditionChanged: false)
            scheduleAutoRefreshTimer()
        }
    }

    public func manualRefresh() {
        if !isOverviewPaused {
            anchorTs = clock.nowUnixSec
        }
        reloadMain(automatic: false, conditionChanged: false)
    }

    public func commitFilterChange() {
        clearBucketLock()
        expandedAppProcesses.removeAll()
        expandedDomainChildren.removeAll()
        reloadMain(automatic: false, conditionChanged: true)
    }

    public func setDomainMode(_ mode: String) {
        guard mode == "root" || mode == "full", domainMode != mode else { return }
        domainMode = mode
        expandedDomainChildren.removeAll()
        reloadMain(automatic: false, conditionChanged: true)
    }

    public func setProxyMode(_ mode: String) {
        guard mode == "exit" || mode == "group", proxyMode != mode else { return }
        proxyMode = mode
        reloadMain(automatic: false, conditionChanged: true)
    }

    /// Explicitly resolves a tier-filter restriction (`subdomain_archived` or `process_day`)
    /// ONLY on user click (never silently relaxes filters!).
    public func removeRestrictedFiltersForTier() {
        guard let restriction = tierFilterRestriction else { return }
        if restriction == "subdomain_archived" {
            domainMode = "root"
            filterState.chips.removeAll { $0.kind == .domain }
        } else if restriction == "process_day" {
            filterState.chips.removeAll { $0.kind == .process }
        }
        tierFilterRestriction = nil
        reloadMain(automatic: false, conditionChanged: true)
    }

    // MARK: - Main Query Execution

    @discardableResult
    public func reloadMain(automatic: Bool, conditionChanged: Bool) -> Task<Void, Never> {
        let key = currentQueryKey
        if conditionChanged {
            // Invalidate all dimension pagination, drilldowns, and bucket inspection channels
            channels.cancel(prefix: "dim:")
            channels.cancel(prefix: "drill:")
            clearBucketLock()
            expandedAppProcesses.removeAll()
            expandedDomainChildren.removeAll()
            tierFilterRestriction = nil
            mainError = nil
            if snapshot == nil {
                isInitialLoading = true
            }
        }
        if snapshot == nil {
            isInitialLoading = true
        }
        isRefreshing = true

        let queryAnchor = isOverviewPaused ? anchorTs : (automatic ? clock.nowUnixSec : anchorTs)
        if !isOverviewPaused {
            anchorTs = queryAnchor
        }

        let token = channels.begin(
            channel: "main",
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            fingerprint: key.fingerprint
        )

        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                if key.isLivePreset {
                    let bounds = Self.liveWindowBounds(nowTs: queryAnchor, isFiveMinute: key.isLiveFiveMinute)
                    let sorts = RankSorts(
                        app: key.appSort,
                        domain: key.domainSort,
                        proxy: key.proxySort,
                        rule: key.ruleSort
                    )
                    let tf = key.filter.toDimensionFilter().toTrafficFilter(
                        startTs: bounds.startTs,
                        endTs: bounds.endTs,
                        sorts: sorts
                    )
                    let liveSnap = try await svc.getOverviewSnapshot(
                        OverviewSnapshotParams(
                            filter: tf,
                            domainMode: key.domainMode,
                            proxyMode: key.proxyMode,
                            automatic: automatic ? true : nil
                        )
                    )
                    guard self.channels.isValid(
                        token,
                        windowGeneration: self.windowGeneration,
                        pageActivationSeq: self.pageActivationSeq,
                        privacyGeneration: self.privacyGeneration,
                        isVisible: self.isVisible
                    ) else { return }

                    switch TrafficChartSeries.from(live: liveSnap, isOneMinute: key.isLiveOneMinute) {
                    case .failure:
                        self.mainError = "series_malformed"
                    case .success(let series):
                        let kpi = OverviewKPIState(
                            proxyUp: liveSnap.proxyUp,
                            proxyDown: liveSnap.proxyDown,
                            directUp: liveSnap.directUp,
                            directDown: liveSnap.directDown,
                            rejectUp: 0,
                            rejectDown: 0,
                            totalConns: liveSnap.totalConns,
                            activeTotalBytes: liveSnap.proxyUp &+ liveSnap.proxyDown &+ liveSnap.directUp &+ liveSnap.directDown
                        )
                        self.snapshot = OverviewAppliedSnapshot(
                            queryKey: key,
                            anchorTs: queryAnchor,
                            isLiveMode: true,
                            rangeMeta: nil,
                            kpi: kpi,
                            series: series,
                            staleFlushTimeout: false,
                            compare: nil,
                            dataTier: "second"
                        )
                        self.applyLiveRankings(liveSnap)
                        self.mainError = nil
                        self.tierFilterRestriction = nil
                        self.lastSuccessTs = self.clock.nowUnixSec
                        self.refreshExpandedDrilldownsIfThrottled()
                    }
                } else {
                    let req = HistoryOverviewRequest(
                        intent: key.intent,
                        zoom: key.zoom,
                        compare: key.compare,
                        anchorTs: queryAnchor,
                        filter: key.filter.toDimensionFilter(),
                        domainMode: key.domainMode,
                        proxyMode: key.proxyMode,
                        pageSize: 100,
                        appSort: key.appSort,
                        domainSort: key.domainSort,
                        proxySort: key.proxySort,
                        ruleSort: key.ruleSort
                    )
                    let histSnap = try await svc.getHistoryOverview(req)
                    guard self.channels.isValid(
                        token,
                        windowGeneration: self.windowGeneration,
                        pageActivationSeq: self.pageActivationSeq,
                        privacyGeneration: self.privacyGeneration,
                        isVisible: self.isVisible
                    ) else { return }

                    switch TrafficChartSeries.from(history: histSnap) {
                    case .failure:
                        self.mainError = "series_malformed"
                    case .success(let series):
                        let kpi = OverviewKPIState(
                            proxyUp: histSnap.totals.proxyUp,
                            proxyDown: histSnap.totals.proxyDown,
                            directUp: histSnap.totals.directUp,
                            directDown: histSnap.totals.directDown,
                            rejectUp: histSnap.totals.rejectUp,
                            rejectDown: histSnap.totals.rejectDown,
                            totalConns: histSnap.totals.totalConns,
                            activeTotalBytes: histSnap.totals.activeTotalBytes
                        )
                        self.snapshot = OverviewAppliedSnapshot(
                            queryKey: key,
                            anchorTs: histSnap.range.cutoffTs,
                            isLiveMode: false,
                            rangeMeta: histSnap.range,
                            kpi: kpi,
                            series: series,
                            staleFlushTimeout: histSnap.staleFlushTimeout,
                            compare: histSnap.compare,
                            dataTier: histSnap.range.dataTier
                        )
                        self.applyHistoryRankings(histSnap)
                        self.mainError = nil
                        self.tierFilterRestriction = nil
                        self.lastSuccessTs = self.clock.nowUnixSec
                        // Clear locked bucket if it moved out of range
                        if let locked = self.lockedBucketStartTs,
                           series.index(forBucketStartTs: locked) == nil {
                            self.clearBucketLock()
                        }
                        self.refreshExpandedDrilldownsIfThrottled()
                    }
                }
            } catch {
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ) else { return }

                if conditionChanged {
                    // Never pair stale numbers from previous conditions with new header
                    self.snapshot = nil
                }
                if case let ffiErr as PicoFFIError = error, case .business(let code) = ffiErr {
                    if code.contains("subdomain_archived") {
                        self.tierFilterRestriction = "subdomain_archived"
                    } else if code.contains("process_day") {
                        self.tierFilterRestriction = "process_day"
                    }
                    self.mainError = code
                } else {
                    self.mainError = error.localizedDescription
                }
            }

            if self.channels.isValid(
                token,
                windowGeneration: self.windowGeneration,
                pageActivationSeq: self.pageActivationSeq,
                privacyGeneration: self.privacyGeneration,
                isVisible: true
            ) {
                self.isInitialLoading = false
                self.isRefreshing = false
                self.channels.markCompleted(token)
            }
        }
        channels.attach(task: task, to: token)
        return task
    }

    private func applyLiveRankings(_ live: OverviewSnapshot) {
        func adapt(_ raw: [RankItem]) -> (RankedDimensionPage, Bool) {
            let has100Plus = raw.count > 100
            let capped = Array(raw.prefix(100)).map(DeltaRankItem.fromLiveRankItem)
            let page = RankedDimensionPage(
                items: capped,
                totalCount: UInt64(capped.count),
                offset: 0,
                limit: 100,
                hasMore: false,
                other: nil
            )
            return (page, has100Plus)
        }
        let (aPage, aPlus) = adapt(live.topApps)
        appPanel.page = aPage; appPanel.liveHasMore100Plus = aPlus; appPanel.error = nil
        let (dPage, dPlus) = adapt(live.topDomains)
        domainPanel.page = dPage; domainPanel.liveHasMore100Plus = dPlus; domainPanel.error = nil
        let (pPage, pPlus) = adapt(live.topProxies)
        proxyPanel.page = pPage; proxyPanel.liveHasMore100Plus = pPlus; proxyPanel.error = nil
        let (rPage, rPlus) = adapt(live.topRules)
        rulePanel.page = rPage; rulePanel.liveHasMore100Plus = rPlus; rulePanel.error = nil
    }

    private func applyHistoryRankings(_ hist: HistoryOverviewSnapshot) {
        appPanel.page = hist.apps; appPanel.liveHasMore100Plus = false; appPanel.error = nil
        domainPanel.page = hist.domains; domainPanel.liveHasMore100Plus = false; domainPanel.error = nil
        proxyPanel.page = hist.proxies; proxyPanel.liveHasMore100Plus = false; proxyPanel.error = nil
        rulePanel.page = hist.rules; rulePanel.liveHasMore100Plus = false; rulePanel.error = nil
    }

    // MARK: - Independent History Dimension Search / Sort / Pagination

    public func panel(for dim: OverviewDimension) -> DimensionPanelState {
        switch dim {
        case .app: return appPanel
        case .domain: return domainPanel
        case .proxy: return proxyPanel
        case .rule: return rulePanel
        }
    }

    private func mutatePanel(_ dim: OverviewDimension, _ body: (inout DimensionPanelState) -> Void) {
        switch dim {
        case .app: body(&appPanel)
        case .domain: body(&domainPanel)
        case .proxy: body(&proxyPanel)
        case .rule: body(&rulePanel)
        }
    }

    @discardableResult
    public func queryDimensionPage(
        dimension: OverviewDimension,
        sort: String? = nil,
        search: String? = nil,
        appendNextPage: Bool = false
    ) -> Task<Void, Never>? {
        if let sort { mutatePanel(dimension) { $0.sort = sort } }
        if let search { mutatePanel(dimension) { $0.search = search } }

        // Live presets don't paginate via history dimension API; trigger live reload on sort change
        guard let snap = snapshot, !snap.isLiveMode else {
            if sort != nil {
                return reloadMain(automatic: false, conditionChanged: false)
            }
            return nil
        }

        let panelState = panel(for: dimension)
        let nextOffset: UInt64 = appendNextPage ? UInt64(panelState.page.items.count) : 0
        let cutoffAnchor = snap.rangeMeta?.cutoffTs ?? snap.anchorTs
        let channelName = "dim:\(dimension.rawValue)"
        let fp = "\(snap.queryKey.fingerprint)|\(dimension.rawValue)|\(panelState.sort)|\(panelState.search)|\(nextOffset)"

        mutatePanel(dimension) { $0.isLoadingMore = true; $0.error = nil }

        let token = channels.begin(
            channel: channelName,
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            fingerprint: fp
        )

        let req = HistoryDimensionPageRequest(
            intent: snap.queryKey.intent,
            zoom: snap.queryKey.zoom,
            compare: snap.queryKey.compare,
            anchorTs: cutoffAnchor,
            filter: snap.queryKey.filter.toDimensionFilter(),
            dimension: dimension.rawValue,
            domainMode: snap.queryKey.domainMode,
            proxyMode: snap.queryKey.proxyMode,
            sort: panelState.sort,
            search: panelState.search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : panelState.search,
            offset: nextOffset,
            limit: 100
        )

        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let page = try await svc.getHistoryDimensionPage(req)
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ) else { return }

                self.mutatePanel(dimension) { st in
                    if appendNextPage {
                        var seen = Set(st.page.items.map(\.stableKey))
                        var merged = st.page.items
                        for item in page.items where seen.insert(item.stableKey).inserted {
                            merged.append(item)
                        }
                        st.page = RankedDimensionPage(
                            items: merged,
                            totalCount: page.totalCount,
                            offset: 0,
                            limit: page.limit,
                            hasMore: page.hasMore,
                            other: page.other
                        )
                    } else {
                        st.page = page
                    }
                    st.isLoadingMore = false
                    st.error = nil
                }
            } catch {
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ) else { return }
                self.mutatePanel(dimension) { st in
                    st.isLoadingMore = false
                    st.error = error.localizedDescription
                }
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
        return task
    }

    // MARK: - Bucket Inspection (By Bucket `startTs` Identity)

    public func clearBucketLock() {
        lockedBucketStartTs = nil
        bucketInspection = nil
        bucketInspectError = nil
        isInspectingBucket = false
        lastBucketInspectKey = ""
        channels.cancel(channel: "bucket_inspect")
    }

    public func selectBucket(startTs: Int64?) {
        guard let startTs else {
            clearBucketLock()
            return
        }
        guard let snap = snapshot,
              let idx = snap.series.index(forBucketStartTs: startTs)
        else {
            clearBucketLock()
            return
        }
        let point = snap.series.points[idx]
        lockedBucketStartTs = point.startTs
        bucketInspectError = nil

        // Future buckets never query; zero-byte uncollected/unknown show local reason without IPC
        if point.state == .future || (!point.isPlottable && point.downBytes == 0 && point.upBytes == 0) {
            channels.cancel(channel: "bucket_inspect")
            isInspectingBucket = false
            bucketInspection = nil
            lastBucketInspectKey = ""
            return
        }

        let dedupKey = "\(snap.queryKey.fingerprint)|\(point.startTs)|\(point.endTs)|\(point.downBytes)|\(point.upBytes)"
        if dedupKey == lastBucketInspectKey, bucketInspection != nil {
            return
        }
        lastBucketInspectKey = dedupKey
        isInspectingBucket = true

        let token = channels.begin(
            channel: "bucket_inspect",
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            fingerprint: dedupKey
        )

        let req = BucketInspectRequest(
            startTs: point.startTs,
            endTs: point.endTs,
            parentStartTs: snap.series.effectiveStartTs,
            parentEndTs: snap.series.effectiveEndTs,
            filter: snap.queryKey.filter.toDimensionFilter(),
            domainMode: snap.queryKey.domainMode,
            proxyMode: snap.queryKey.proxyMode,
            preferLiveRing: snap.isLiveMode || snap.dataTier == "second",
            anchorTs: snap.anchorTs
        )

        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let dto = try await svc.inspectTimeBucket(req)
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ), self.lockedBucketStartTs == point.startTs else { return }
                self.bucketInspection = dto
                self.bucketInspectError = nil
                self.isInspectingBucket = false
            } catch {
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ), self.lockedBucketStartTs == point.startTs else { return }
                self.bucketInspectError = error.localizedDescription
                self.isInspectingBucket = false
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
    }

    // MARK: - On-Demand Drilldowns (App Processes & Domain Children)

    public func toggleAppProcesses(appId: UInt32) {
        guard canDrilldownProcesses else { return }
        if expandedAppProcesses[appId] != nil {
            expandedAppProcesses.removeValue(forKey: appId)
            channels.cancel(channel: "drill:app:\(appId)")
            return
        }
        loadAppProcesses(appId: appId)
    }

    public func toggleDomainChildren(rootDomain: String) {
        guard canDrilldownSubdomains else { return }
        if expandedDomainChildren[rootDomain] != nil {
            expandedDomainChildren.removeValue(forKey: rootDomain)
            channels.cancel(channel: "drill:dom:\(rootDomain)")
            return
        }
        loadDomainChildren(rootDomain: rootDomain)
    }

    private func refreshExpandedDrilldownsIfThrottled() {
        let now = clock.nowUnixSec
        guard now - lastDrilldownRefreshAt >= 10 else { return }
        lastDrilldownRefreshAt = now
        if canDrilldownProcesses {
            for appId in expandedAppProcesses.keys {
                loadAppProcesses(appId: appId)
            }
        } else {
            expandedAppProcesses.removeAll()
        }
        if canDrilldownSubdomains {
            for root in expandedDomainChildren.keys {
                loadDomainChildren(rootDomain: root)
            }
        } else {
            expandedDomainChildren.removeAll()
        }
    }

    private func loadAppProcesses(appId: UInt32) {
        let bounds = drilldownBounds()
        let tf = filterState.toDimensionFilter().toTrafficFilter(startTs: bounds.startTs, endTs: bounds.endTs)
        let ch = "drill:app:\(appId)"
        let fp = "\(currentQueryKey.fingerprint)|\(appId)|\(bounds.startTs)|\(bounds.endTs)"
        expandedAppProcesses[appId] = DrilldownState(isLoading: true, items: expandedAppProcesses[appId]?.items ?? [], error: nil)

        let token = channels.begin(
            channel: ch,
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            fingerprint: fp
        )
        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let rows = try await svc.getAppProcesses(
                    AppProcessesParams(filter: tf, appId: appId, explicitHalfOpen: bounds.explicitHalfOpen)
                )
                guard self.channels.isValid(token, windowGeneration: self.windowGeneration, pageActivationSeq: self.pageActivationSeq, privacyGeneration: self.privacyGeneration, isVisible: self.isVisible),
                      self.expandedAppProcesses[appId] != nil
                else { return }
                self.expandedAppProcesses[appId] = DrilldownState(isLoading: false, items: rows, error: nil)
            } catch {
                guard self.channels.isValid(token, windowGeneration: self.windowGeneration, pageActivationSeq: self.pageActivationSeq, privacyGeneration: self.privacyGeneration, isVisible: self.isVisible),
                      self.expandedAppProcesses[appId] != nil
                else { return }
                self.expandedAppProcesses[appId] = DrilldownState(isLoading: false, items: [], error: error.localizedDescription)
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
    }

    private func loadDomainChildren(rootDomain: String) {
        let bounds = drilldownBounds()
        let tf = filterState.toDimensionFilter().toTrafficFilter(startTs: bounds.startTs, endTs: bounds.endTs)
        let ch = "drill:dom:\(rootDomain)"
        let fp = "\(currentQueryKey.fingerprint)|\(rootDomain)|\(bounds.startTs)|\(bounds.endTs)"
        expandedDomainChildren[rootDomain] = DrilldownState(isLoading: true, items: expandedDomainChildren[rootDomain]?.items ?? [], error: nil)

        let token = channels.begin(
            channel: ch,
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            fingerprint: fp
        )
        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let rows = try await svc.getDomainChildren(
                    DomainChildrenParams(filter: tf, rootDomain: rootDomain, explicitHalfOpen: bounds.explicitHalfOpen)
                )
                guard self.channels.isValid(token, windowGeneration: self.windowGeneration, pageActivationSeq: self.pageActivationSeq, privacyGeneration: self.privacyGeneration, isVisible: self.isVisible),
                      self.expandedDomainChildren[rootDomain] != nil
                else { return }
                self.expandedDomainChildren[rootDomain] = DrilldownState(isLoading: false, items: rows, error: nil)
            } catch {
                guard self.channels.isValid(token, windowGeneration: self.windowGeneration, pageActivationSeq: self.pageActivationSeq, privacyGeneration: self.privacyGeneration, isVisible: self.isVisible),
                      self.expandedDomainChildren[rootDomain] != nil
                else { return }
                self.expandedDomainChildren[rootDomain] = DrilldownState(isLoading: false, items: [], error: error.localizedDescription)
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
    }

    // MARK: - Saved Views

    public func loadSavedViews() async {
        do {
            savedViews = try await service.listSavedViews()
            savedViewsError = nil
        } catch {
            savedViewsError = error.localizedDescription
        }
    }

    public func saveCurrentView(
        id: String = "",
        name: String,
        group: String,
        tags: [String],
        pinned: Bool,
        privacyMode: Bool
    ) async -> SavedViewDto? {
        // Never persist privacy aliases or raw keyword chips entered under privacy
        let cleanChips = filterState.chips
            .filter { !(privacyMode && $0.kind == .keyword) }
            .map { $0.toSavedChip() }

        let dto = SavedViewDto(
            id: id,
            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
            group: group.trimmingCharacters(in: .whitespacesAndNewlines),
            tags: Array(tags.prefix(12)),
            pinned: pinned,
            config: SavedViewConfig(
                rangeIntent: intent,
                compareMode: compareMode,
                compareCustomStart: compareCustomStart,
                trafficScope: filterState.scope.rawValue,
                protocolFilter: filterState.protocolFilter,
                chips: cleanChips
            )
        )
        do {
            let committed = try await service.saveSavedView(dto)
            if let idx = savedViews.firstIndex(where: { $0.id == committed.id }) {
                savedViews[idx] = committed
            } else {
                savedViews.insert(committed, at: 0)
            }
            savedViewsError = nil
            return committed
        } catch {
            savedViewsError = error.localizedDescription
            return nil
        }
    }

    public func deleteSavedView(id: String) async -> Bool {
        do {
            let ok = try await service.deleteSavedView(id: id)
            if ok {
                savedViews.removeAll { $0.id == id }
            }
            savedViewsError = nil
            return ok
        } catch {
            savedViewsError = error.localizedDescription
            return false
        }
    }

    /// Resolves saved filter chips before applying. If any chips expired, populates `pendingSavedViewApplication`
    /// so the UI can warn the user and ask for confirmation before applying only valid chips.
    public func beginApplySavedView(_ view: SavedViewDto) async {
        do {
            let resolution = try await service.resolveSavedViewChips(view.config.chips)
            if resolution.expired.isEmpty {
                commitSavedViewApplication(view: view, resolved: resolution)
            } else {
                pendingSavedViewApplication = (view, resolution)
            }
            savedViewsError = nil
        } catch {
            // Failure preserves current filter intact
            savedViewsError = error.localizedDescription
        }
    }

    public func confirmPendingSavedViewApplication() {
        guard let pending = pendingSavedViewApplication else { return }
        pendingSavedViewApplication = nil
        commitSavedViewApplication(view: pending.view, resolved: pending.resolved)
    }

    public func cancelPendingSavedViewApplication() {
        pendingSavedViewApplication = nil
    }

    private func commitSavedViewApplication(view: SavedViewDto, resolved: ResolvedSavedViewChipsDto) {
        intent = view.config.rangeIntent
        zoom = nil
        compareMode = view.config.rangeIntent.isLivePreset ? "off" : view.config.compareMode
        compareCustomStart = view.config.compareCustomStart
        let scope = TrafficScopeValue.normalize(view.config.trafficScope, fallback: .proxy)
        let chips = resolved.resolved.compactMap(TrafficFilterChip.fromResolved)
        filterState = TrafficFilterState(scope: scope, protocolFilter: view.config.protocolFilter, chips: chips)
        anchorTs = clock.nowUnixSec
        clearBucketLock()
        reloadMain(automatic: false, conditionChanged: true)
        scheduleAutoRefreshTimer()
    }

    // MARK: - Auto-Refresh Timer Scheduling

    private func stopAutoRefreshTimer() {
        refreshTimerTask?.cancel()
        refreshTimerTask = nil
    }

    public func computeRefreshIntervalSec() -> UInt64? {
        guard isVisible, !isOverviewPaused else { return nil }
        let key = currentQueryKey
        if key.isLiveOneMinute {
            return 1
        }
        guard overviewRefreshSec > 0 else { return nil }
        if key.isLiveFiveMinute {
            return UInt64(overviewRefreshSec)
        }
        // Fixed history or zoomed range stops auto-refresh
        if key.zoom != nil || key.intent.isFixedDate || (snapshot?.rangeMeta?.isFixedHistory == true) {
            return nil
        }
        let pref = UInt64(overviewRefreshSec)
        if key.compare.mode != "off" {
            return max(60, pref)
        }
        return max(5, pref)
    }

    private func scheduleAutoRefreshTimer() {
        stopAutoRefreshTimer()
        guard let intervalSec = computeRefreshIntervalSec() else { return }
        refreshTimerTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: intervalSec * 1_000_000_000)
                guard let self, !Task.isCancelled, self.isVisible, !self.isOverviewPaused else { break }
                // Skip timer tick while previous main request is still running
                guard !self.isRefreshing else { continue }
                self.reloadMain(automatic: true, conditionChanged: false)
            }
        }
    }
}
