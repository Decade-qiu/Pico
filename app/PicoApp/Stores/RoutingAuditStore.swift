import Foundation
import Observation

/// Per-row expandable detail state for Routing Audit (`ip_members`, `unknown_app`, `unknown_routing`,
/// `split_paths`, `split_domains`). Paginated independently (max 50/page) using the list's `anchorTs`.
public struct AuditDetailRowState: Sendable, Equatable {
    public let detail: AuditDetail
    public var offset: UInt64 = 0
    public var limit: UInt64 = 50
    public var response: AuditDetailResponse?
    public var isLoading: Bool = false
    public var error: String?

    public var hasMore: Bool {
        guard let resp = response else { return false }
        let shown = max(resp.members.count, max(resp.targets.count, resp.paths.count))
        return Int(offset) + shown < resp.totalCount
    }
}

/// `@MainActor @Observable` store for Routing Audit (`ip_and_unknown` / `match_fallback` / `split_route`).
/// Enforces:
/// - Independent time range & filter controls (default 12h, proxy, all protocols, hidePrivateIps=true, groupByNetwork=false)
/// - 240 ms debounced search (immediate on clear)
/// - Shared `listAnchorTs` across list pagination and expandable row details
/// - Automatic `proxy_and_direct` scope override on `split_route` with previous-scope restoration on leave
/// - `minMixPercent` sent non-zero ONLY on `split_route` (strictly 0 on other tabs)
/// - List page size 50 (core max 100), auto-clamp to last valid page when current page becomes empty
/// - Independent per-row detail pagination (max 50/page), cancellation on collapse, error isolation
@MainActor
@Observable
public final class RoutingAuditStore {
    public static let listPageSize: UInt64 = 50
    public static let detailPageSize: UInt64 = 50
    public static let searchDebounceNs: UInt64 = 240_000_000

    // Independent controls (saved in WindowSessionSnapshot)
    public var activeTab: AuditTabKind = .ipAndUnknown
    public var intent: RangeIntent = .rolling(preset: "12h")
    public var zoom: ExplicitRange?
    public var filterState: TrafficFilterState = TrafficFilterState(scope: .proxy)
    public var hidePrivateIps: Bool = true
    public var groupByNetwork: Bool = false
    public var search: String = ""
    public var minBytes: UInt64 = 0
    public var minMixPercent: UInt8 = 0
    public var offset: UInt64 = 0

    // Applied list state
    public private(set) var listAnchorTs: Int64 = 0
    public private(set) var response: RoutingAuditResponse?
    public private(set) var isLoading: Bool = false
    public private(set) var error: String?

    // Expandable row details keyed by canonical row key
    public private(set) var expandedDetails: [String: AuditDetailRowState] = [:]

    // Scope override bookkeeping for `split_route`
    @ObservationIgnored private var savedScopeBeforeSplit: TrafficScopeValue = .proxy
    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private let clock: any PicoClock
    @ObservationIgnored private let channels = RequestChannelPool()
    @ObservationIgnored private var searchDebounceTask: Task<Void, Never>?
    @ObservationIgnored private var windowGeneration: UInt64 = 1
    @ObservationIgnored private var pageActivationSeq: UInt64 = 1
    @ObservationIgnored private var privacyGeneration: UInt64 = 0
    @ObservationIgnored private var isVisible: Bool = false

    public init(service: any PicoTrafficService, clock: any PicoClock = SystemPicoClock()) {
        self.service = service
        self.clock = clock
        self.listAnchorTs = clock.nowUnixSec
    }

    public var isScopeDisabledForSplitTab: Bool {
        activeTab == .splitRoute
    }

    public var effectiveScopeForQuery: TrafficScopeValue {
        activeTab == .splitRoute ? .proxyAndDirect : filterState.scope
    }

    public var effectiveMinMixPercentForQuery: UInt8 {
        activeTab == .splitRoute ? min(minMixPercent, 100) : 0
    }

    public var currentPageIndex: Int {
        Int(offset / Self.listPageSize)
    }

    public var totalPages: Int {
        guard let total = response?.totalCount, total > 0 else { return 1 }
        return Int((total + Self.listPageSize - 1) / Self.listPageSize)
    }

    // MARK: - Session Persistence

    public func restore(from session: WindowSessionSnapshot) {
        let tab = AuditTabKind.normalize(session.auditTab)
        let savedScope = TrafficScopeValue.normalize(session.auditScope, fallback: .proxy)
        savedScopeBeforeSplit = savedScope
        activeTab = tab
        intent = session.auditIntent
        filterState = TrafficFilterState(
            scope: tab == .splitRoute ? .proxyAndDirect : savedScope,
            protocolFilter: session.auditProtocol,
            chips: []
        )
        search = session.auditSearch
        minBytes = session.auditMinBytes
        minMixPercent = min(session.auditMinMixPercent, 100)
        hidePrivateIps = session.auditHidePrivateIps
        groupByNetwork = session.auditGroupByNetwork
    }

    public func persist(into session: inout WindowSessionSnapshot) {
        session.auditTab = activeTab.rawValue
        session.auditIntent = intent
        session.auditScope = (activeTab == .splitRoute ? savedScopeBeforeSplit : filterState.scope).rawValue
        session.auditProtocol = filterState.protocolFilter
        session.auditSearch = search
        session.auditMinBytes = minBytes
        session.auditMinMixPercent = minMixPercent
        session.auditHidePrivateIps = hidePrivateIps
        session.auditGroupByNetwork = groupByNetwork
    }

    // MARK: - Lifecycle

    public func activate(
        windowGeneration: UInt64,
        pageActivationSeq: UInt64,
        privacyGeneration: UInt64
    ) {
        self.windowGeneration = windowGeneration
        self.pageActivationSeq = pageActivationSeq
        self.privacyGeneration = privacyGeneration
        self.isVisible = true
        if response == nil {
            reloadWithFreshAnchor()
        }
    }

    public func deactivate() {
        isVisible = false
        searchDebounceTask?.cancel()
        searchDebounceTask = nil
        channels.cancelAll()
    }

    public func handlePrivacyChanged(enabled: Bool, newGeneration: UInt64) {
        privacyGeneration = newGeneration
        searchDebounceTask?.cancel()
        searchDebounceTask = nil
        channels.cancelAll()
        collapseAllDetails()
        if enabled {
            search = ""
            filterState.scrubKeywordsForPrivacy()
        }
        if isVisible {
            reloadWithFreshAnchor()
        }
    }

    // MARK: - User Controls

    public func selectTab(_ next: AuditTabKind) {
        guard next != activeTab else { return }
        if next == .splitRoute {
            savedScopeBeforeSplit = filterState.scope
            filterState.scope = .proxyAndDirect
        } else if activeTab == .splitRoute {
            filterState.scope = savedScopeBeforeSplit
        }
        activeTab = next
        reloadWithFreshAnchor()
    }

    public func selectIntent(_ next: RangeIntent) {
        intent = next
        zoom = nil
        reloadWithFreshAnchor()
    }

    public func commitFilterChange() {
        if activeTab != .splitRoute {
            savedScopeBeforeSplit = filterState.scope
        }
        reloadWithFreshAnchor()
    }

    public func setHidePrivateIps(_ hide: Bool) {
        guard hidePrivateIps != hide else { return }
        hidePrivateIps = hide
        reloadWithFreshAnchor()
    }

    public func setGroupByNetwork(_ grouped: Bool) {
        guard groupByNetwork != grouped else { return }
        groupByNetwork = grouped
        reloadWithFreshAnchor()
    }

    public func setMinBytes(_ value: UInt64) {
        guard minBytes != value else { return }
        minBytes = value
        reloadWithFreshAnchor()
    }

    public func setMinMixPercent(_ value: UInt8) {
        let clamped = min(value, 100)
        guard minMixPercent != clamped else { return }
        minMixPercent = clamped
        if activeTab == .splitRoute {
            reloadWithFreshAnchor()
        }
    }

    public func updateSearch(_ query: String, immediate: Bool = false) {
        search = String(query.prefix(256))
        searchDebounceTask?.cancel()
        searchDebounceTask = nil

        let trimmed = search.trimmingCharacters(in: .whitespacesAndNewlines)
        if immediate || trimmed.isEmpty {
            reloadWithFreshAnchor()
            return
        }
        searchDebounceTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: Self.searchDebounceNs)
            guard let self, !Task.isCancelled, self.isVisible else { return }
            self.reloadWithFreshAnchor()
        }
    }

    public func manualRefresh() {
        reloadWithFreshAnchor()
    }

    /// Generates a new anchor timestamp, resets to page 1 (`offset = 0`), clears expanded details, and loads list.
    @discardableResult
    public func reloadWithFreshAnchor() -> Task<Void, Never> {
        listAnchorTs = clock.nowUnixSec
        offset = 0
        collapseAllDetails()
        return loadListPage(offset: 0, reuseAnchor: listAnchorTs)
    }

    /// Navigates list pagination reusing the current `listAnchorTs`.
    @discardableResult
    public func goToPage(offset newOffset: UInt64) -> Task<Void, Never> {
        collapseAllDetails()
        offset = newOffset
        return loadListPage(offset: newOffset, reuseAnchor: listAnchorTs)
    }

    public func buildCurrentRequest(offset overrideOffset: UInt64? = nil, limit overrideLimit: UInt64? = nil) -> RoutingAuditRequest {
        var filter = filterState.toDimensionFilter()
        filter.trafficScope = effectiveScopeForQuery.rawValue
        filter.onlyProxy = effectiveScopeForQuery.onlyProxyFlag
        return RoutingAuditRequest(
            auditTab: activeTab.rawValue,
            intent: intent,
            zoom: zoom,
            anchorTs: listAnchorTs,
            filter: filter,
            hidePrivateIps: hidePrivateIps,
            groupByNetwork: groupByNetwork,
            search: search.trimmingCharacters(in: .whitespacesAndNewlines),
            minBytes: minBytes,
            minMixPercent: effectiveMinMixPercentForQuery,
            offset: overrideOffset ?? offset,
            limit: overrideLimit ?? Self.listPageSize
        )
    }

    @discardableResult
    private func loadListPage(offset pageOffset: UInt64, reuseAnchor: Int64) -> Task<Void, Never> {
        isLoading = true
        error = nil

        let req = buildCurrentRequest(offset: pageOffset, limit: Self.listPageSize)
        let fp = "\(req.auditTab)|\(req.intent)|\(reuseAnchor)|\(pageOffset)|\(req.search)|\(req.minBytes)|\(req.minMixPercent)|\(req.hidePrivateIps)|\(req.groupByNetwork)|\(req.filter.trafficScope ?? "")|\(req.filter.protocolFilter ?? "")"
        let token = channels.begin(
            channel: "audit_list",
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            fingerprint: fp
        )

        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let resp = try await svc.getRoutingAudit(req)
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ) else { return }

                // If current page became empty while totalCount > 0, clamp to last valid page
                let returnedCount = Self.itemCount(in: resp)
                if pageOffset > 0 && returnedCount == 0 && resp.totalCount > 0 {
                    let lastValidOffset = ((resp.totalCount - 1) / Self.listPageSize) * Self.listPageSize
                    self.offset = lastValidOffset
                    self.channels.markCompleted(token)
                    _ = self.loadListPage(offset: lastValidOffset, reuseAnchor: reuseAnchor)
                    return
                }

                self.response = resp
                self.offset = pageOffset
                self.error = nil
                self.isLoading = false
            } catch {
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ) else { return }
                self.error = error.localizedDescription
                self.isLoading = false
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
        return task
    }

    private static func itemCount(in resp: RoutingAuditResponse) -> Int {
        switch AuditTabKind.normalize(resp.auditTab) {
        case .ipAndUnknown:
            return resp.ipUnknown?.ipGroups.count ?? 0
        case .matchFallback:
            return resp.matchItems.count
        case .splitRoute:
            return resp.splitItems.count
        }
    }

    // MARK: - Independent Per-Row Detail Expansion & Pagination

    public static func detailKey(for detail: AuditDetail) -> String {
        switch detail {
        case .ipMembers(let prefix): return "ip_members:\(prefix)"
        case .unknownApp: return "unknown_app"
        case .unknownRouting: return "unknown_routing"
        case .splitPaths(let domain, let side): return "split_paths:\(domain):\(side.rawValue)"
        case .splitDomains(let domain, let side): return "split_domains:\(domain):\(side.rawValue)"
        }
    }

    public func collapseAllDetails() {
        channels.cancel(prefix: "audit_detail:")
        expandedDetails.removeAll()
    }

    public func toggleDetail(_ detail: AuditDetail) {
        // MATCH tab has no separate detail endpoint; guard against invalid detail requests
        guard activeTab != .matchFallback else { return }
        let key = Self.detailKey(for: detail)
        if expandedDetails[key] != nil {
            expandedDetails.removeValue(forKey: key)
            channels.cancel(channel: "audit_detail:\(key)")
            return
        }
        expandedDetails[key] = AuditDetailRowState(detail: detail, offset: 0, limit: Self.detailPageSize, response: nil, isLoading: true, error: nil)
        _ = loadDetail(key: key, detail: detail, detailOffset: 0)
    }

    @discardableResult
    public func paginateDetail(_ detail: AuditDetail, offset newOffset: UInt64) -> Task<Void, Never>? {
        let key = Self.detailKey(for: detail)
        guard expandedDetails[key] != nil else { return nil }
        return loadDetail(key: key, detail: detail, detailOffset: newOffset)
    }

    @discardableResult
    public func retryDetail(_ detail: AuditDetail) -> Task<Void, Never>? {
        let key = Self.detailKey(for: detail)
        guard let st = expandedDetails[key] else { return nil }
        return loadDetail(key: key, detail: detail, detailOffset: st.offset)
    }

    @discardableResult
    private func loadDetail(key: String, detail: AuditDetail, detailOffset: UInt64) -> Task<Void, Never> {
        expandedDetails[key]?.isLoading = true
        expandedDetails[key]?.error = nil
        expandedDetails[key]?.offset = detailOffset

        // Reuse list's exact anchorTs; override inner request offset & limit (<= 50)
        let innerReq = buildCurrentRequest(offset: detailOffset, limit: Self.detailPageSize)
        let params = RoutingAuditDetailParams(request: innerReq, detail: detail)

        let ch = "audit_detail:\(key)"
        let fp = "\(key)|\(listAnchorTs)|\(detailOffset)"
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
                let resp = try await svc.getRoutingAuditDetail(params)
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ), self.expandedDetails[key] != nil else { return }

                self.expandedDetails[key]?.response = resp
                self.expandedDetails[key]?.offset = detailOffset
                self.expandedDetails[key]?.isLoading = false
                self.expandedDetails[key]?.error = nil
            } catch {
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: self.pageActivationSeq,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isVisible
                ), self.expandedDetails[key] != nil else { return }

                // Error stays isolated strictly to this row
                self.expandedDetails[key]?.isLoading = false
                self.expandedDetails[key]?.error = error.localizedDescription
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
        return task
    }

    /// Creates an `EntityInspectorTarget` carrying Routing Audit's own independent context
    /// (NEVER reading Overview's filter!).
    public func makeInspectorTarget(
        entityType: String,
        appId: UInt32? = nil,
        appKey: String? = nil,
        appName: String? = nil,
        domain: String? = nil,
        focusId: String? = nil
    ) -> EntityInspectorTarget {
        var f = filterState.toDimensionFilter()
        f.trafficScope = effectiveScopeForQuery.rawValue
        f.onlyProxy = effectiveScopeForQuery.onlyProxyFlag
        return EntityInspectorTarget(
            entityType: entityType,
            appId: appId,
            appKey: appKey,
            appName: appName,
            domain: domain,
            sourceRoute: .audit,
            sourceIntent: intent,
            sourceZoom: zoom,
            sourceAnchorTs: listAnchorTs,
            sourceFilter: f,
            sourceFocusId: focusId
        )
    }
}
