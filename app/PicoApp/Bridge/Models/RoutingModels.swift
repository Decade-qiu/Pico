import Foundation

// MARK: - Entity Profile Models

public struct EntityProfileRequest: Codable, Sendable, Equatable {
    public var entityType: String
    public var appId: UInt32?
    public var appKey: String?
    public var appName: String?
    public var domain: String?
    public var intent: RangeIntent
    public var zoom: ExplicitRange?
    public var anchorTs: Int64?
    public var filter: HistoryDimensionFilter

    public init(
        entityType: String,
        appId: UInt32? = nil,
        appKey: String? = nil,
        appName: String? = nil,
        domain: String? = nil,
        intent: RangeIntent,
        zoom: ExplicitRange? = nil,
        anchorTs: Int64? = nil,
        filter: HistoryDimensionFilter = HistoryDimensionFilter()
    ) {
        self.entityType = entityType
        self.appId = appId
        self.appKey = appKey
        self.appName = appName
        self.domain = domain
        self.intent = intent
        self.zoom = zoom
        self.anchorTs = anchorTs
        self.filter = filter
    }
}

public struct ProfileTotalsDto: Codable, Sendable, Equatable {
    public let proxyUp: UInt64
    public let proxyDown: UInt64
    public let directUp: UInt64
    public let directDown: UInt64
    public let rejectUp: UInt64
    public let rejectDown: UInt64
    public let unknownUp: UInt64
    public let unknownDown: UInt64
    public let tcpBytes: UInt64
    public let udpBytes: UInt64
    public let totalBytes: UInt64
    public let totalConns: UInt64

    public init(
        proxyUp: UInt64 = 0,
        proxyDown: UInt64 = 0,
        directUp: UInt64 = 0,
        directDown: UInt64 = 0,
        rejectUp: UInt64 = 0,
        rejectDown: UInt64 = 0,
        unknownUp: UInt64 = 0,
        unknownDown: UInt64 = 0,
        tcpBytes: UInt64 = 0,
        udpBytes: UInt64 = 0,
        totalBytes: UInt64 = 0,
        totalConns: UInt64 = 0
    ) {
        self.proxyUp = proxyUp
        self.proxyDown = proxyDown
        self.directUp = directUp
        self.directDown = directDown
        self.rejectUp = rejectUp
        self.rejectDown = rejectDown
        self.unknownUp = unknownUp
        self.unknownDown = unknownDown
        self.tcpBytes = tcpBytes
        self.udpBytes = udpBytes
        self.totalBytes = totalBytes
        self.totalConns = totalConns
    }
}

public struct DriftSlotSegmentDto: Codable, Sendable, Equatable {
    public let exitNode: String
    public let proxyType: UInt8
    public let bytes: UInt64
    public let share: Double

    public init(exitNode: String, proxyType: UInt8, bytes: UInt64, share: Double) {
        self.exitNode = exitNode
        self.proxyType = proxyType
        self.bytes = bytes
        self.share = share
    }
}

public struct DriftSlotDto: Codable, Sendable, Equatable {
    public let startTs: Int64
    public let endTs: Int64
    public let totalBytes: UInt64
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let coverageState: BucketCoverageState
    public let dominantExit: String?
    public let dominantProxyType: UInt8?
    public let mixed: Bool
    public let segments: [DriftSlotSegmentDto]

    public init(
        startTs: Int64,
        endTs: Int64,
        totalBytes: UInt64,
        upBytes: UInt64,
        downBytes: UInt64,
        coverageState: BucketCoverageState,
        dominantExit: String?,
        dominantProxyType: UInt8?,
        mixed: Bool,
        segments: [DriftSlotSegmentDto]
    ) {
        self.startTs = startTs
        self.endTs = endTs
        self.totalBytes = totalBytes
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.coverageState = coverageState
        self.dominantExit = dominantExit
        self.dominantProxyType = dominantProxyType
        self.mixed = mixed
        self.segments = segments
    }
}

public struct DriftLegendItemDto: Codable, Sendable, Equatable {
    public let exitNode: String
    public let proxyType: UInt8
    public let totalBytes: UInt64
    public let share: Double

    public init(exitNode: String, proxyType: UInt8, totalBytes: UInt64, share: Double) {
        self.exitNode = exitNode
        self.proxyType = proxyType
        self.totalBytes = totalBytes
        self.share = share
    }
}

public struct ObservedRouteDto: Codable, Sendable, Equatable {
    public let ruleFull: String
    public let ruleType: String
    public let chainFull: String
    public let entryGroup: String
    public let exitNode: String
    public let proxyType: UInt8
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let totalBytes: UInt64
    public let tcpBytes: UInt64
    public let udpBytes: UInt64
    public let connCount: UInt64
    public let share: Double

    public init(
        ruleFull: String,
        ruleType: String,
        chainFull: String,
        entryGroup: String,
        exitNode: String,
        proxyType: UInt8,
        upBytes: UInt64,
        downBytes: UInt64,
        totalBytes: UInt64,
        tcpBytes: UInt64,
        udpBytes: UInt64,
        connCount: UInt64,
        share: Double
    ) {
        self.ruleFull = ruleFull
        self.ruleType = ruleType
        self.chainFull = chainFull
        self.entryGroup = entryGroup
        self.exitNode = exitNode
        self.proxyType = proxyType
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.totalBytes = totalBytes
        self.tcpBytes = tcpBytes
        self.udpBytes = udpBytes
        self.connCount = connCount
        self.share = share
    }
}

public struct RelatedEntityDto: Codable, Sendable, Equatable {
    public let id: UInt32?
    public let key: String
    public let name: String
    public let iconCache: String?
    public let isIp: Bool
    public let ipClass: String?
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let totalBytes: UInt64
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let connCount: UInt64
    public let topRule: String?
    public let topExit: String?

    public init(
        id: UInt32?,
        key: String,
        name: String,
        iconCache: String?,
        isIp: Bool,
        ipClass: String?,
        upBytes: UInt64,
        downBytes: UInt64,
        totalBytes: UInt64,
        proxyBytes: UInt64,
        directBytes: UInt64,
        connCount: UInt64,
        topRule: String?,
        topExit: String?
    ) {
        self.id = id
        self.key = key
        self.name = name
        self.iconCache = iconCache
        self.isIp = isIp
        self.ipClass = ipClass
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.totalBytes = totalBytes
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.connCount = connCount
        self.topRule = topRule
        self.topExit = topExit
    }
}

public struct ProfileSubItemDto: Codable, Sendable, Equatable {
    public let id: UInt32?
    public let name: String
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let totalBytes: UInt64
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let connCount: UInt64

    public init(
        id: UInt32?,
        name: String,
        upBytes: UInt64,
        downBytes: UInt64,
        totalBytes: UInt64,
        proxyBytes: UInt64,
        directBytes: UInt64,
        connCount: UInt64
    ) {
        self.id = id
        self.name = name
        self.upBytes = upBytes
        self.downBytes = downBytes
        self.totalBytes = totalBytes
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.connCount = connCount
    }
}

public struct EntityProfileResponse: Codable, Sendable, Equatable {
    public let entityType: String
    public let appId: UInt32?
    public let appKey: String?
    public let displayName: String
    public let iconCache: String?
    public let domain: String?
    public let isIp: Bool
    public let ipClass: String?
    public let range: ResolvedRangeMeta
    public let dataTier: String
    public let semanticsV2Ts: Int64?
    public let crossesSemanticsCutoff: Bool
    public let totals: ProfileTotalsDto
    public let driftSlots: [DriftSlotDto]
    public let driftLegend: [DriftLegendItemDto]
    public let routes: [ObservedRouteDto]
    public let relatedEntities: [RelatedEntityDto]
    public let subItems: [ProfileSubItemDto]
    public let subItemsArchived: Bool

    public init(
        entityType: String,
        appId: UInt32?,
        appKey: String?,
        displayName: String,
        iconCache: String?,
        domain: String?,
        isIp: Bool,
        ipClass: String?,
        range: ResolvedRangeMeta,
        dataTier: String,
        semanticsV2Ts: Int64?,
        crossesSemanticsCutoff: Bool,
        totals: ProfileTotalsDto,
        driftSlots: [DriftSlotDto],
        driftLegend: [DriftLegendItemDto],
        routes: [ObservedRouteDto],
        relatedEntities: [RelatedEntityDto],
        subItems: [ProfileSubItemDto],
        subItemsArchived: Bool
    ) {
        self.entityType = entityType
        self.appId = appId
        self.appKey = appKey
        self.displayName = displayName
        self.iconCache = iconCache
        self.domain = domain
        self.isIp = isIp
        self.ipClass = ipClass
        self.range = range
        self.dataTier = dataTier
        self.semanticsV2Ts = semanticsV2Ts
        self.crossesSemanticsCutoff = crossesSemanticsCutoff
        self.totals = totals
        self.driftSlots = driftSlots
        self.driftLegend = driftLegend
        self.routes = routes
        self.relatedEntities = relatedEntities
        self.subItems = subItems
        self.subItemsArchived = subItemsArchived
    }
}

// MARK: - Routing Audit Models

public enum AuditTabKind: String, Codable, Sendable, Equatable, CaseIterable {
    case ipAndUnknown = "ip_and_unknown"
    case matchFallback = "match_fallback"
    case splitRoute = "split_route"

    public static func normalize(_ raw: String?) -> AuditTabKind {
        guard let raw, let valid = AuditTabKind(rawValue: raw) else {
            return .ipAndUnknown
        }
        return valid
    }
}

public struct RoutingAuditRequest: Codable, Sendable, Equatable {
    public var auditTab: String
    public var intent: RangeIntent
    public var zoom: ExplicitRange?
    public var anchorTs: Int64?
    public var filter: HistoryDimensionFilter
    public var hidePrivateIps: Bool
    public var groupByNetwork: Bool
    public var search: String
    public var minBytes: UInt64
    public var minMixPercent: UInt8
    public var offset: UInt64
    public var limit: UInt64

    public init(
        auditTab: String = AuditTabKind.ipAndUnknown.rawValue,
        intent: RangeIntent = .rolling(preset: "12h"),
        zoom: ExplicitRange? = nil,
        anchorTs: Int64? = nil,
        filter: HistoryDimensionFilter = HistoryDimensionFilter(scope: .proxy),
        hidePrivateIps: Bool = true,
        groupByNetwork: Bool = false,
        search: String = "",
        minBytes: UInt64 = 0,
        minMixPercent: UInt8 = 0,
        offset: UInt64 = 0,
        limit: UInt64 = 50
    ) {
        self.auditTab = AuditTabKind.normalize(auditTab).rawValue
        self.intent = intent
        self.zoom = zoom
        self.anchorTs = anchorTs
        self.filter = filter
        self.hidePrivateIps = hidePrivateIps
        self.groupByNetwork = groupByNetwork
        self.search = search
        self.minBytes = minBytes
        self.minMixPercent = min(minMixPercent, 100)
        self.offset = offset
        self.limit = min(max(limit, 1), 100)
    }
}

public enum AuditSide: String, Codable, Sendable, Equatable {
    case proxy
    case direct
}

/// Wire-compatible tagged enum matching Rust `db::routing::audit::AuditDetail`:
/// `#[serde(tag = "kind", rename_all = "snake_case")]`
public enum AuditDetail: Codable, Sendable, Equatable, Hashable {
    case ipMembers(prefix: String)
    case unknownApp
    case unknownRouting
    case splitPaths(domain: String, side: AuditSide)
    case splitDomains(domain: String, side: AuditSide)

    private enum CodingKeys: String, CodingKey {
        case kind
        case prefix
        case domain
        case side
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "ip_members":
            self = .ipMembers(prefix: try c.decode(String.self, forKey: .prefix))
        case "unknown_app":
            self = .unknownApp
        case "unknown_routing":
            self = .unknownRouting
        case "split_paths":
            self = .splitPaths(
                domain: try c.decode(String.self, forKey: .domain),
                side: try c.decode(AuditSide.self, forKey: .side)
            )
        case "split_domains":
            self = .splitDomains(
                domain: try c.decode(String.self, forKey: .domain),
                side: try c.decode(AuditSide.self, forKey: .side)
            )
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: c,
                debugDescription: "Unknown AuditDetail kind: \(kind)"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .ipMembers(let prefix):
            try c.encode("ip_members", forKey: .kind)
            try c.encode(prefix, forKey: .prefix)
        case .unknownApp:
            try c.encode("unknown_app", forKey: .kind)
        case .unknownRouting:
            try c.encode("unknown_routing", forKey: .kind)
        case .splitPaths(let domain, let side):
            try c.encode("split_paths", forKey: .kind)
            try c.encode(domain, forKey: .domain)
            try c.encode(side, forKey: .side)
        case .splitDomains(let domain, let side):
            try c.encode("split_domains", forKey: .kind)
            try c.encode(domain, forKey: .domain)
            try c.encode(side, forKey: .side)
        }
    }
}

public struct RoutingAuditDetailParams: Codable, Sendable, Equatable {
    public let request: RoutingAuditRequest
    public let detail: AuditDetail

    public init(request: RoutingAuditRequest, detail: AuditDetail) {
        self.request = request
        self.detail = detail
    }
}

public struct AuditPathBriefDto: Codable, Sendable, Equatable {
    public let ruleFull: String
    public let chainFull: String
    public let exitNode: String
    public let totalBytes: UInt64
    public let tcpBytes: UInt64
    public let udpBytes: UInt64

    public init(
        ruleFull: String,
        chainFull: String,
        exitNode: String,
        totalBytes: UInt64,
        tcpBytes: UInt64,
        udpBytes: UInt64
    ) {
        self.ruleFull = ruleFull
        self.chainFull = chainFull
        self.exitNode = exitNode
        self.totalBytes = totalBytes
        self.tcpBytes = tcpBytes
        self.udpBytes = udpBytes
    }
}

public struct SplitRouteAuditItemDto: Codable, Sendable, Equatable {
    public let domain: String
    public let totalBytes: UInt64
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let minorBytes: UInt64
    public let minorShare: Double
    public let concurrentSplit: Bool
    public let proxyTcpBytes: UInt64
    public let proxyUdpBytes: UInt64
    public let directTcpBytes: UInt64
    public let directUdpBytes: UInt64
    public let topAppId: UInt32?
    public let topAppName: String
    public let topAppKey: String
    public let topAppIcon: String?
    public let entryGroups: [String]

    public init(
        domain: String,
        totalBytes: UInt64,
        proxyBytes: UInt64,
        directBytes: UInt64,
        minorBytes: UInt64,
        minorShare: Double,
        concurrentSplit: Bool,
        proxyTcpBytes: UInt64,
        proxyUdpBytes: UInt64,
        directTcpBytes: UInt64,
        directUdpBytes: UInt64,
        topAppId: UInt32?,
        topAppName: String,
        topAppKey: String,
        topAppIcon: String?,
        entryGroups: [String]
    ) {
        self.domain = domain
        self.totalBytes = totalBytes
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.minorBytes = minorBytes
        self.minorShare = minorShare
        self.concurrentSplit = concurrentSplit
        self.proxyTcpBytes = proxyTcpBytes
        self.proxyUdpBytes = proxyUdpBytes
        self.directTcpBytes = directTcpBytes
        self.directUdpBytes = directUdpBytes
        self.topAppId = topAppId
        self.topAppName = topAppName
        self.topAppKey = topAppKey
        self.topAppIcon = topAppIcon
        self.entryGroups = entryGroups
    }
}

public struct MatchFallbackAuditItemDto: Codable, Sendable, Equatable {
    public let domain: String
    public let isIp: Bool
    public let ipClass: String?
    public let matchBytes: UInt64
    public let domainTotalBytes: UInt64
    public let matchShare: Double
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let tcpBytes: UInt64
    public let udpBytes: UInt64
    public let connCount: UInt64
    public let dominantProxyType: UInt8
    public let topAppId: UInt32?
    public let topAppName: String
    public let topAppKey: String
    public let topAppIcon: String?
    public let topAppShare: Double
    public let topChain: String
    public let topExit: String
    public let topEntryGroup: String

    public init(
        domain: String,
        isIp: Bool,
        ipClass: String?,
        matchBytes: UInt64,
        domainTotalBytes: UInt64,
        matchShare: Double,
        proxyBytes: UInt64,
        directBytes: UInt64,
        tcpBytes: UInt64,
        udpBytes: UInt64,
        connCount: UInt64,
        dominantProxyType: UInt8,
        topAppId: UInt32?,
        topAppName: String,
        topAppKey: String,
        topAppIcon: String?,
        topAppShare: Double,
        topChain: String,
        topExit: String,
        topEntryGroup: String
    ) {
        self.domain = domain
        self.isIp = isIp
        self.ipClass = ipClass
        self.matchBytes = matchBytes
        self.domainTotalBytes = domainTotalBytes
        self.matchShare = matchShare
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.tcpBytes = tcpBytes
        self.udpBytes = udpBytes
        self.connCount = connCount
        self.dominantProxyType = dominantProxyType
        self.topAppId = topAppId
        self.topAppName = topAppName
        self.topAppKey = topAppKey
        self.topAppIcon = topAppIcon
        self.topAppShare = topAppShare
        self.topChain = topChain
        self.topExit = topExit
        self.topEntryGroup = topEntryGroup
    }
}

public struct IpMemberDto: Codable, Sendable, Equatable {
    public let ip: String
    public let totalBytes: UInt64
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let tcpBytes: UInt64
    public let udpBytes: UInt64
    public let topExit: String

    public init(
        ip: String,
        totalBytes: UInt64,
        proxyBytes: UInt64,
        directBytes: UInt64,
        tcpBytes: UInt64,
        udpBytes: UInt64,
        topExit: String
    ) {
        self.ip = ip
        self.totalBytes = totalBytes
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.tcpBytes = tcpBytes
        self.udpBytes = udpBytes
        self.topExit = topExit
    }
}

public struct IpGroupAuditItemDto: Codable, Sendable, Equatable {
    public let prefix: String
    public let ipClass: String
    public let isIpv6: Bool
    public let totalBytes: UInt64
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let tcpBytes: UInt64
    public let udpBytes: UInt64
    public let connCount: UInt64
    public let ipCount: UInt64
    public let topExit: String
    public let topChain: String
    public let topAppId: UInt32?
    public let topAppName: String
    public let topAppKey: String
    public let topAppIcon: String?

    public init(
        prefix: String,
        ipClass: String,
        isIpv6: Bool,
        totalBytes: UInt64,
        proxyBytes: UInt64,
        directBytes: UInt64,
        tcpBytes: UInt64,
        udpBytes: UInt64,
        connCount: UInt64,
        ipCount: UInt64,
        topExit: String,
        topChain: String,
        topAppId: UInt32?,
        topAppName: String,
        topAppKey: String,
        topAppIcon: String?
    ) {
        self.prefix = prefix
        self.ipClass = ipClass
        self.isIpv6 = isIpv6
        self.totalBytes = totalBytes
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.tcpBytes = tcpBytes
        self.udpBytes = udpBytes
        self.connCount = connCount
        self.ipCount = ipCount
        self.topExit = topExit
        self.topChain = topChain
        self.topAppId = topAppId
        self.topAppName = topAppName
        self.topAppKey = topAppKey
        self.topAppIcon = topAppIcon
    }
}

public struct UnknownTargetBriefDto: Codable, Sendable, Equatable {
    public let domain: String
    public let totalBytes: UInt64
    public let connCount: UInt64
    public let topExit: String

    public init(domain: String, totalBytes: UInt64, connCount: UInt64, topExit: String) {
        self.domain = domain
        self.totalBytes = totalBytes
        self.connCount = connCount
        self.topExit = topExit
    }
}

public struct UnknownAppSummaryDto: Codable, Sendable, Equatable {
    public let totalBytes: UInt64
    public let totalShare: Double
    public let proxyBytes: UInt64
    public let directBytes: UInt64
    public let connCount: UInt64
    public let targetCount: Int

    public init(
        totalBytes: UInt64 = 0,
        totalShare: Double = 0,
        proxyBytes: UInt64 = 0,
        directBytes: UInt64 = 0,
        connCount: UInt64 = 0,
        targetCount: Int = 0
    ) {
        self.totalBytes = totalBytes
        self.totalShare = totalShare
        self.proxyBytes = proxyBytes
        self.directBytes = directBytes
        self.connCount = connCount
        self.targetCount = targetCount
    }
}

public struct UnknownRoutingSummaryDto: Codable, Sendable, Equatable {
    public let unknownRuleBytes: UInt64
    public let unknownRuleConns: UInt64
    public let unknownExitBytes: UInt64
    public let unknownExitConns: UInt64
    public let targetCount: Int

    public init(
        unknownRuleBytes: UInt64 = 0,
        unknownRuleConns: UInt64 = 0,
        unknownExitBytes: UInt64 = 0,
        unknownExitConns: UInt64 = 0,
        targetCount: Int = 0
    ) {
        self.unknownRuleBytes = unknownRuleBytes
        self.unknownRuleConns = unknownRuleConns
        self.unknownExitBytes = unknownExitBytes
        self.unknownExitConns = unknownExitConns
        self.targetCount = targetCount
    }
}

public struct IpAndUnknownAuditDto: Codable, Sendable, Equatable {
    public let hiddenPrivateIpCount: UInt64
    public let hiddenPrivateIpBytes: UInt64
    public let ipGroups: [IpGroupAuditItemDto]
    public let unknownApp: UnknownAppSummaryDto?
    public let unknownRouting: UnknownRoutingSummaryDto?

    public init(
        hiddenPrivateIpCount: UInt64 = 0,
        hiddenPrivateIpBytes: UInt64 = 0,
        ipGroups: [IpGroupAuditItemDto] = [],
        unknownApp: UnknownAppSummaryDto? = nil,
        unknownRouting: UnknownRoutingSummaryDto? = nil
    ) {
        self.hiddenPrivateIpCount = hiddenPrivateIpCount
        self.hiddenPrivateIpBytes = hiddenPrivateIpBytes
        self.ipGroups = ipGroups
        self.unknownApp = unknownApp
        self.unknownRouting = unknownRouting
    }
}

public struct RoutingAuditResponse: Codable, Sendable, Equatable {
    public let auditTab: String
    public let range: ResolvedRangeMeta
    public let semanticsV2Ts: Int64?
    public let crossesSemanticsCutoff: Bool
    public let scopeIgnoredForAudit: Bool
    public let totalCount: UInt64
    public let hasMore: Bool
    public let splitItems: [SplitRouteAuditItemDto]
    public let matchItems: [MatchFallbackAuditItemDto]
    public let ipUnknown: IpAndUnknownAuditDto?

    public init(
        auditTab: String,
        range: ResolvedRangeMeta,
        semanticsV2Ts: Int64?,
        crossesSemanticsCutoff: Bool,
        scopeIgnoredForAudit: Bool,
        totalCount: UInt64,
        hasMore: Bool,
        splitItems: [SplitRouteAuditItemDto],
        matchItems: [MatchFallbackAuditItemDto],
        ipUnknown: IpAndUnknownAuditDto?
    ) {
        self.auditTab = auditTab
        self.range = range
        self.semanticsV2Ts = semanticsV2Ts
        self.crossesSemanticsCutoff = crossesSemanticsCutoff
        self.scopeIgnoredForAudit = scopeIgnoredForAudit
        self.totalCount = totalCount
        self.hasMore = hasMore
        self.splitItems = splitItems
        self.matchItems = matchItems
        self.ipUnknown = ipUnknown
    }
}

public struct AuditDetailResponse: Codable, Sendable, Equatable {
    public let totalCount: Int
    public let members: [IpMemberDto]
    public let targets: [UnknownTargetBriefDto]
    public let paths: [AuditPathBriefDto]

    public init(
        totalCount: Int = 0,
        members: [IpMemberDto] = [],
        targets: [UnknownTargetBriefDto] = [],
        paths: [AuditPathBriefDto] = []
    ) {
        self.totalCount = totalCount
        self.members = members
        self.targets = targets
        self.paths = paths
    }
}
