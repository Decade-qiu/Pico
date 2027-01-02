import Foundation

// MARK: - Coverage Models

public enum CoverageState: String, Codable, Sendable, Equatable {
    case active
    case paused
    case disconnected
    case partial
    case unknown
    case estimated

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = CoverageState(rawValue: raw) ?? .unknown
    }

    public var isCollected: Bool {
        self == .active || self == .estimated || self == .partial
    }
}

public enum BucketCoverageState: String, Codable, Sendable, Equatable {
    case collected
    case estimated
    case partial
    case uncollected
    case unknown
    case future

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = BucketCoverageState(rawValue: raw) ?? .unknown
    }

    public var isCollected: Bool {
        self == .collected || self == .estimated || self == .partial
    }
}

public struct CoverageDetailSegment: Codable, Sendable, Equatable {
    public let startTs: Int64
    public let endTs: Int64
    public let state: CoverageState
    public let reason: String?

    public init(startTs: Int64, endTs: Int64, state: CoverageState, reason: String? = nil) {
        self.startTs = startTs
        self.endTs = endTs
        self.state = state
        self.reason = reason
    }
}

public struct CoverageGap: Codable, Sendable, Equatable {
    public let startTs: Int64
    public let endTs: Int64
    public let reasons: [String]

    public init(startTs: Int64, endTs: Int64, reasons: [String]) {
        self.startTs = startTs
        self.endTs = endTs
        self.reasons = reasons
    }
}

public struct CoverageGapDetails: Codable, Sendable, Equatable {
    public let totalCount: Int
    public let items: [CoverageGap]

    public init(totalCount: Int, items: [CoverageGap]) {
        self.totalCount = totalCount
        self.items = items
    }
}

public struct CoverageSummaryDto: Codable, Sendable, Equatable {
    public let totalSec: UInt64
    public let activeSec: UInt64
    public let estimatedSec: UInt64
    public let partialSec: UInt64
    public let pausedSec: UInt64
    public let disconnectedSec: UInt64
    public let missingSec: UInt64
    public let unknownSec: UInt64
    public let credibleForCompare: Bool
    public let archivedPrecision: String
    public let quality: String
    public let segments: [CoverageDetailSegment]
    public let segmentsTruncated: Bool
    public let gapDetails: CoverageGapDetails?

    public var coveredSec: UInt64 {
        activeSec &+ estimatedSec &+ partialSec
    }

    public init(
        totalSec: UInt64 = 0,
        activeSec: UInt64 = 0,
        estimatedSec: UInt64 = 0,
        partialSec: UInt64 = 0,
        pausedSec: UInt64 = 0,
        disconnectedSec: UInt64 = 0,
        missingSec: UInt64 = 0,
        unknownSec: UInt64 = 0,
        credibleForCompare: Bool = false,
        archivedPrecision: String = "exact",
        quality: String = "waiting",
        segments: [CoverageDetailSegment] = [],
        segmentsTruncated: Bool = false,
        gapDetails: CoverageGapDetails? = nil
    ) {
        self.totalSec = totalSec
        self.activeSec = activeSec
        self.estimatedSec = estimatedSec
        self.partialSec = partialSec
        self.pausedSec = pausedSec
        self.disconnectedSec = disconnectedSec
        self.missingSec = missingSec
        self.unknownSec = unknownSec
        self.credibleForCompare = credibleForCompare
        self.archivedPrecision = archivedPrecision
        self.quality = quality
        self.segments = segments
        self.segmentsTruncated = segmentsTruncated
        self.gapDetails = gapDetails
    }
}

// MARK: - History Query Requests

public struct HistoryDimensionFilter: Codable, Sendable, Equatable, Hashable {
    public var onlyProxy: Bool
    public var trafficScope: String?
    public var protocolFilter: String?
    public var includeApps: [UInt32]
    public var excludeApps: [UInt32]
    public var includeProcesses: [UInt32]
    public var excludeProcesses: [UInt32]
    public var includeDomains: [String]
    public var excludeDomains: [String]
    public var includeExitNodes: [String]
    public var excludeExitNodes: [String]
    public var includeEntryGroups: [String]
    public var includeRules: [UInt32]
    public var includeKeywords: [String]
    public var excludeKeywords: [String]

    enum CodingKeys: String, CodingKey {
        case onlyProxy
        case trafficScope
        case protocolFilter = "protocol"
        case includeApps, excludeApps
        case includeProcesses, excludeProcesses
        case includeDomains, excludeDomains
        case includeExitNodes, excludeExitNodes
        case includeEntryGroups, includeRules
        case includeKeywords, excludeKeywords
    }

    public init(
        scope: TrafficScopeValue = .proxy,
        protocolFilter: String? = nil,
        includeApps: [UInt32] = [],
        excludeApps: [UInt32] = [],
        includeProcesses: [UInt32] = [],
        excludeProcesses: [UInt32] = [],
        includeDomains: [String] = [],
        excludeDomains: [String] = [],
        includeExitNodes: [String] = [],
        excludeExitNodes: [String] = [],
        includeEntryGroups: [String] = [],
        includeRules: [UInt32] = [],
        includeKeywords: [String] = [],
        excludeKeywords: [String] = []
    ) {
        self.onlyProxy = scope.onlyProxyFlag
        self.trafficScope = scope.rawValue
        self.protocolFilter = protocolFilter
        self.includeApps = includeApps
        self.excludeApps = excludeApps
        self.includeProcesses = includeProcesses
        self.excludeProcesses = excludeProcesses
        self.includeDomains = includeDomains
        self.excludeDomains = excludeDomains
        self.includeExitNodes = includeExitNodes
        self.excludeExitNodes = excludeExitNodes
        self.includeEntryGroups = includeEntryGroups
        self.includeRules = includeRules
        self.includeKeywords = includeKeywords
        self.excludeKeywords = excludeKeywords
    }

    public func toTrafficFilter(startTs: Int64, endTs: Int64, sorts: RankSorts = RankSorts()) -> TrafficFilter {
        var f = TrafficFilter(
            startTs: startTs,
            endTs: endTs,
            onlyProxy: onlyProxy,
            trafficScope: trafficScope
        )
        f.sorts = sorts
        f.protocolFilter = protocolFilter
        f.includeApps = includeApps
        f.excludeApps = excludeApps
        f.includeProcesses = includeProcesses
        f.excludeProcesses = excludeProcesses
        f.includeDomains = includeDomains
        f.excludeDomains = excludeDomains
        f.includeExitNodes = includeExitNodes
        f.excludeExitNodes = excludeExitNodes
        f.includeEntryGroups = includeEntryGroups
        f.includeRules = includeRules
        f.includeKeywords = includeKeywords
        f.excludeKeywords = excludeKeywords
        return f
    }
}

public struct HistoryOverviewRequest: Codable, Sendable, Equatable {
    public var intent: RangeIntent
    public var zoom: ExplicitRange?
    public var compare: CompareConfig
    public var anchorTs: Int64?
    public var filter: HistoryDimensionFilter
    public var domainMode: String
    public var proxyMode: String
    public var pageSize: UInt64?
    public var appSort: String?
    public var domainSort: String?
    public var proxySort: String?
    public var ruleSort: String?

    public init(
        intent: RangeIntent,
        zoom: ExplicitRange? = nil,
        compare: CompareConfig = .off,
        anchorTs: Int64? = nil,
        filter: HistoryDimensionFilter = HistoryDimensionFilter(),
        domainMode: String = "root",
        proxyMode: String = "exit",
        pageSize: UInt64? = 100,
        appSort: String? = "total",
        domainSort: String? = "total",
        proxySort: String? = "total",
        ruleSort: String? = "total"
    ) {
        self.intent = intent
        self.zoom = zoom
        self.compare = compare
        self.anchorTs = anchorTs
        self.filter = filter
        self.domainMode = domainMode
        self.proxyMode = proxyMode
        self.pageSize = pageSize
        self.appSort = appSort
        self.domainSort = domainSort
        self.proxySort = proxySort
        self.ruleSort = ruleSort
    }
}

public struct HistoryDimensionPageRequest: Codable, Sendable, Equatable {
    public var intent: RangeIntent
    public var zoom: ExplicitRange?
    public var compare: CompareConfig
    public var anchorTs: Int64?
    public var filter: HistoryDimensionFilter
    public var dimension: String
    public var domainMode: String
    public var proxyMode: String
    public var sort: String
    public var search: String?
    public var offset: UInt64
    public var limit: UInt64

    public init(
        intent: RangeIntent,
        zoom: ExplicitRange? = nil,
        compare: CompareConfig = .off,
        anchorTs: Int64? = nil,
        filter: HistoryDimensionFilter = HistoryDimensionFilter(),
        dimension: String,
        domainMode: String = "root",
        proxyMode: String = "exit",
        sort: String = "total",
        search: String? = nil,
        offset: UInt64 = 0,
        limit: UInt64 = 100
    ) {
        self.intent = intent
        self.zoom = zoom
        self.compare = compare
        self.anchorTs = anchorTs
        self.filter = filter
        self.dimension = dimension
        self.domainMode = domainMode
        self.proxyMode = proxyMode
        self.sort = sort
        self.search = search
        self.offset = offset
        self.limit = limit
    }
}

public struct BucketInspectRequest: Codable, Sendable, Equatable {
    public var startTs: Int64
    public var endTs: Int64
    public var parentStartTs: Int64?
    public var parentEndTs: Int64?
    public var filter: HistoryDimensionFilter
    public var domainMode: String
    public var proxyMode: String
    public var preferLiveRing: Bool
    public var anchorTs: Int64?

    public init(
        startTs: Int64,
        endTs: Int64,
        parentStartTs: Int64? = nil,
        parentEndTs: Int64? = nil,
        filter: HistoryDimensionFilter = HistoryDimensionFilter(),
        domainMode: String = "root",
        proxyMode: String = "exit",
        preferLiveRing: Bool = false,
        anchorTs: Int64? = nil
    ) {
        self.startTs = startTs
        self.endTs = endTs
        self.parentStartTs = parentStartTs
        self.parentEndTs = parentEndTs
        self.filter = filter
        self.domainMode = domainMode
        self.proxyMode = proxyMode
        self.preferLiveRing = preferLiveRing
        self.anchorTs = anchorTs
    }
}

public struct DomainChildrenParams: Codable, Sendable, Equatable {
    public var filter: TrafficFilter
    public var rootDomain: String
    public var explicitHalfOpen: Bool?

    public init(filter: TrafficFilter, rootDomain: String, explicitHalfOpen: Bool? = nil) {
        self.filter = filter
        self.rootDomain = rootDomain
        self.explicitHalfOpen = explicitHalfOpen
    }
}

public struct AppProcessesParams: Codable, Sendable, Equatable {
    public var filter: TrafficFilter
    public var appId: UInt32
    public var explicitHalfOpen: Bool?

    public init(filter: TrafficFilter, appId: UInt32, explicitHalfOpen: Bool? = nil) {
        self.filter = filter
        self.appId = appId
        self.explicitHalfOpen = explicitHalfOpen
    }
}

// MARK: - History Query Responses

public struct PeriodTotalsDto: Codable, Sendable, Equatable {
    public let proxyUp: UInt64
    public let proxyDown: UInt64
    public let directUp: UInt64
    public let directDown: UInt64
    public let rejectUp: UInt64
    public let rejectDown: UInt64
    public let totalConns: UInt64
    public let activeTotalBytes: UInt64

    public init(
        proxyUp: UInt64 = 0,
        proxyDown: UInt64 = 0,
        directUp: UInt64 = 0,
        directDown: UInt64 = 0,
        rejectUp: UInt64 = 0,
        rejectDown: UInt64 = 0,
        totalConns: UInt64 = 0,
        activeTotalBytes: UInt64 = 0
    ) {
        self.proxyUp = proxyUp
        self.proxyDown = proxyDown
        self.directUp = directUp
        self.directDown = directDown
        self.rejectUp = rejectUp
        self.rejectDown = rejectDown
        self.totalConns = totalConns
        self.activeTotalBytes = activeTotalBytes
    }
}

public struct MetricDeltaDto: Codable, Sendable, Equatable {
    public let current: UInt64
    public let compare: UInt64?
    public let delta: Int64?
    public let deltaPct: Double?
    public let status: String
    public let reason: String?

    public init(
        current: UInt64,
        compare: UInt64?,
        delta: Int64?,
        deltaPct: Double?,
        status: String,
        reason: String?
    ) {
        self.current = current
        self.compare = compare
        self.delta = delta
        self.deltaPct = deltaPct
        self.status = status
        self.reason = reason
    }
}

public struct ProxyShareDeltaDto: Codable, Sendable, Equatable {
    public let currentPct: Double
    public let comparePct: Double?
    public let deltaPp: Double?
    public let status: String
    public let reason: String?

    public init(
        currentPct: Double,
        comparePct: Double?,
        deltaPp: Double?,
        status: String,
        reason: String?
    ) {
        self.currentPct = currentPct
        self.comparePct = comparePct
        self.deltaPp = deltaPp
        self.status = status
        self.reason = reason
    }
}

public struct DeltaRankItem: Codable, Sendable, Equatable, Identifiable {
    public let id: UInt32
    public let stableKey: String
    public let key: String
    public let name: String
    public let subLabel: String?
    public let targetGroup: String?
    public let iconCache: String?
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let totalBytes: UInt64
    public let connCount: UInt64
    public let childCount: UInt64
    public let share: Double
    public let comparableCurrentBytes: UInt64?
    public let compareTotalBytes: UInt64?
    public let compareUpBytes: UInt64?
    public let compareDownBytes: UInt64?
    public let deltaBytes: Int64?
    public let deltaPct: Double?
    public let deltaStatus: String
    public let deltaReason: String?

    public init(
        id: UInt32,
        stableKey: String,
        key: String,
        name: String,
        subLabel: String? = nil,
        targetGroup: String? = nil,
        iconCache: String? = nil,
        upBytes: UInt64,
        downBytes: UInt64,
        totalBytes: UInt64,
        connCount: UInt64,
        childCount: UInt64 = 0,
        share: Double = 0,
        comparableCurrentBytes: UInt64? = nil,
        compareTotalBytes: UInt64? = nil,
        compareUpBytes: UInt64? = nil,
        compareDownBytes: UInt64? = nil,
        deltaBytes: Int64? = nil,
        deltaPct: Double? = nil,
        deltaStatus: String = "off",
        deltaReason: String? = nil
    ) {
        self.id = id
        self.stableKey = stableKey
        self.key = key
        self.name = name
        self.subLabel = subLabel
        self.targetGroup = targetGroup
        self.iconCache = iconCache
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.totalBytes = totalBytes
        self.connCount = connCount
        self.childCount = childCount
        self.share = share
        self.comparableCurrentBytes = comparableCurrentBytes
        self.compareTotalBytes = compareTotalBytes
        self.compareUpBytes = compareUpBytes
        self.compareDownBytes = compareDownBytes
        self.deltaBytes = deltaBytes
        self.deltaPct = deltaPct
        self.deltaStatus = deltaStatus
        self.deltaReason = deltaReason
    }

    public static func fromLiveRankItem(_ item: RankItem) -> DeltaRankItem {
        DeltaRankItem(
            id: item.id,
            stableKey: item.key,
            key: item.key,
            name: item.name,
            subLabel: item.subLabel,
            targetGroup: item.targetGroup,
            iconCache: item.iconCache,
            upBytes: item.upBytes,
            downBytes: item.downBytes,
            totalBytes: item.totalBytes,
            connCount: item.connCount,
            childCount: item.childCount,
            share: item.share
        )
    }
}

public struct OtherSummaryDto: Codable, Sendable, Equatable {
    public let itemCount: UInt64
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let totalBytes: UInt64
    public let connCount: UInt64
    public let share: Double
    public let comparableCurrentBytes: UInt64?
    public let compareTotalBytes: UInt64?
    public let deltaBytes: Int64?

    public init(
        itemCount: UInt64,
        upBytes: UInt64,
        downBytes: UInt64,
        totalBytes: UInt64,
        connCount: UInt64,
        share: Double,
        comparableCurrentBytes: UInt64? = nil,
        compareTotalBytes: UInt64? = nil,
        deltaBytes: Int64? = nil
    ) {
        self.itemCount = itemCount
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.totalBytes = totalBytes
        self.connCount = connCount
        self.share = share
        self.comparableCurrentBytes = comparableCurrentBytes
        self.compareTotalBytes = compareTotalBytes
        self.deltaBytes = deltaBytes
    }
}

public struct RankedDimensionPage: Codable, Sendable, Equatable {
    public let items: [DeltaRankItem]
    public let totalCount: UInt64
    public let offset: UInt64
    public let limit: UInt64
    public let hasMore: Bool
    public let other: OtherSummaryDto?

    public static let empty = RankedDimensionPage(
        items: [],
        totalCount: 0,
        offset: 0,
        limit: 100,
        hasMore: false,
        other: nil
    )

    public init(
        items: [DeltaRankItem],
        totalCount: UInt64,
        offset: UInt64,
        limit: UInt64,
        hasMore: Bool,
        other: OtherSummaryDto?
    ) {
        self.items = items
        self.totalCount = totalCount
        self.offset = offset
        self.limit = limit
        self.hasMore = hasMore
        self.other = other
    }
}

public struct CompareSeriesDto: Codable, Sendable, Equatable {
    public let timestamps: [Int64?]
    public let down: [UInt64?]
    public let up: [UInt64?]
    public let bucketStates: [BucketCoverageState]
    public let bucketReasons: [String?]
    public let comparableMask: [Bool]

    public var isLengthConsistent: Bool {
        let n = timestamps.count
        return down.count == n
            && up.count == n
            && bucketStates.count == n
            && bucketReasons.count == n
            && comparableMask.count == n
    }

    public init(
        timestamps: [Int64?],
        down: [UInt64?],
        up: [UInt64?],
        bucketStates: [BucketCoverageState],
        bucketReasons: [String?],
        comparableMask: [Bool]
    ) {
        self.timestamps = timestamps
        self.down = down
        self.up = up
        self.bucketStates = bucketStates
        self.bucketReasons = bucketReasons
        self.comparableMask = comparableMask
    }
}

public struct CompareSummaryDto: Codable, Sendable, Equatable {
    public let meta: ResolvedCompareMeta
    public let coverage: CoverageSummaryDto
    public let comparableCurrent: PeriodTotalsDto
    public let compareTotals: PeriodTotalsDto
    public let proxyDelta: MetricDeltaDto
    public let directDelta: MetricDeltaDto
    public let activeDelta: MetricDeltaDto
    public let proxyShareDelta: ProxyShareDeltaDto
    public let connsDelta: MetricDeltaDto
    public let series: CompareSeriesDto?
    public let error: String?

    public init(
        meta: ResolvedCompareMeta,
        coverage: CoverageSummaryDto,
        comparableCurrent: PeriodTotalsDto,
        compareTotals: PeriodTotalsDto,
        proxyDelta: MetricDeltaDto,
        directDelta: MetricDeltaDto,
        activeDelta: MetricDeltaDto,
        proxyShareDelta: ProxyShareDeltaDto,
        connsDelta: MetricDeltaDto,
        series: CompareSeriesDto?,
        error: String?
    ) {
        self.meta = meta
        self.coverage = coverage
        self.comparableCurrent = comparableCurrent
        self.compareTotals = compareTotals
        self.proxyDelta = proxyDelta
        self.directDelta = directDelta
        self.activeDelta = activeDelta
        self.proxyShareDelta = proxyShareDelta
        self.connsDelta = connsDelta
        self.series = series
        self.error = error
    }
}

public struct HistoryOverviewSnapshot: Codable, Sendable, Equatable {
    public let range: ResolvedRangeMeta
    public let staleFlushTimeout: Bool
    public let totals: PeriodTotalsDto
    public let earliestTs: Int64?
    public let series: WaveHistoryTuple
    public let bucketEnds: [Int64]
    public let bucketStates: [BucketCoverageState]
    public let bucketReasons: [String?]
    public let coverage: CoverageSummaryDto
    public let compare: CompareSummaryDto?
    public let apps: RankedDimensionPage
    public let domains: RankedDimensionPage
    public let proxies: RankedDimensionPage
    public let rules: RankedDimensionPage

    public var isSeriesConsistent: Bool {
        let n = series.timestamps.count
        guard series.isLengthConsistent,
              series.isTimestampsMonotonic,
              bucketEnds.count == n,
              bucketStates.count == n,
              bucketReasons.count == n
        else { return false }
        for i in 0..<n where bucketEnds[i] < series.timestamps[i] {
            return false
        }
        if let cmp = compare?.series {
            guard cmp.isLengthConsistent, cmp.timestamps.count == n else { return false }
        }
        return true
    }

    public init(
        range: ResolvedRangeMeta,
        staleFlushTimeout: Bool,
        totals: PeriodTotalsDto,
        earliestTs: Int64?,
        series: WaveHistoryTuple,
        bucketEnds: [Int64],
        bucketStates: [BucketCoverageState],
        bucketReasons: [String?],
        coverage: CoverageSummaryDto,
        compare: CompareSummaryDto?,
        apps: RankedDimensionPage,
        domains: RankedDimensionPage,
        proxies: RankedDimensionPage,
        rules: RankedDimensionPage
    ) {
        self.range = range
        self.staleFlushTimeout = staleFlushTimeout
        self.totals = totals
        self.earliestTs = earliestTs
        self.series = series
        self.bucketEnds = bucketEnds
        self.bucketStates = bucketStates
        self.bucketReasons = bucketReasons
        self.coverage = coverage
        self.compare = compare
        self.apps = apps
        self.domains = domains
        self.proxies = proxies
        self.rules = rules
    }
}

public struct BucketInspectionDto: Codable, Sendable, Equatable {
    public let startTs: Int64
    public let endTs: Int64
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let totalBytes: UInt64
    public let connCount: UInt64
    public let dataTier: String
    public let coverageState: BucketCoverageState
    public let coverageReason: String?
    public let coveredSec: UInt64
    public let durationSec: UInt64
    public let topApps: [RankItem]
    public let topDomains: [RankItem]
    public let canZoomDirectly: Bool
    public let suggestedZoomStartTs: Int64
    public let suggestedZoomEndTs: Int64

    public init(
        startTs: Int64,
        endTs: Int64,
        upBytes: UInt64,
        downBytes: UInt64,
        totalBytes: UInt64,
        connCount: UInt64,
        dataTier: String,
        coverageState: BucketCoverageState,
        coverageReason: String?,
        coveredSec: UInt64,
        durationSec: UInt64,
        topApps: [RankItem],
        topDomains: [RankItem],
        canZoomDirectly: Bool,
        suggestedZoomStartTs: Int64,
        suggestedZoomEndTs: Int64
    ) {
        self.startTs = startTs
        self.endTs = endTs
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.totalBytes = totalBytes
        self.connCount = connCount
        self.dataTier = dataTier
        self.coverageState = coverageState
        self.coverageReason = coverageReason
        self.coveredSec = coveredSec
        self.durationSec = durationSec
        self.topApps = topApps
        self.topDomains = topDomains
        self.canZoomDirectly = canZoomDirectly
        self.suggestedZoomStartTs = suggestedZoomStartTs
        self.suggestedZoomEndTs = suggestedZoomEndTs
    }
}

// MARK: - Saved View Chip Resolution

public struct ResolvedSavedChipDto: Codable, Sendable, Equatable {
    public let kind: String
    public let mode: String
    public let id: UInt32?
    public let value: String
    public let stableKey: String
    public let label: String

    public init(kind: String, mode: String, id: UInt32?, value: String, stableKey: String, label: String) {
        self.kind = kind
        self.mode = mode
        self.id = id
        self.value = value
        self.stableKey = stableKey
        self.label = label
    }
}

public struct ResolvedSavedViewChipsDto: Codable, Sendable, Equatable {
    public let resolved: [ResolvedSavedChipDto]
    public let expired: [SavedFilterChip]

    public init(resolved: [ResolvedSavedChipDto], expired: [SavedFilterChip]) {
        self.resolved = resolved
        self.expired = expired
    }
}
