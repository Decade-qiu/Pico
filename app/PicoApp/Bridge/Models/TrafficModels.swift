import CPicoFFI
import Foundation

public enum PicoRoutingMode: UInt8, Sendable, Equatable, Codable {
    case unknown = 0
    case rule = 1
    case direct = 2
    case global = 3

    public var displayLabel: String {
        switch self {
        case .rule: return "Rule"
        case .direct: return "Direct"
        case .global: return "Global"
        case .unknown: return "Unknown"
        }
    }
}

/// Value-type Swift representation of the fixed 80-byte C ABI `PicoWaveTickV1`.
/// All byte totals and rates stay strictly `UInt64` (never converted through `Double`).
public struct PicoWaveTick: Sendable, Equatable, Codable {
    public let ts: Int64
    public let upRate: UInt64
    public let downRate: UInt64
    public let todayProxyUp: UInt64
    public let todayProxyDown: UInt64
    public let todayDirectUp: UInt64
    public let todayDirectDown: UInt64
    public let activeConns: UInt64
    public let coreMemoryBytes: UInt64
    public let connected: Bool
    public let backendMode: PicoRoutingMode
    public let findProcessOff: Bool

    public init(cTick: PicoWaveTickV1) {
        self.ts = cTick.ts
        self.upRate = cTick.up_rate
        self.downRate = cTick.down_rate
        self.todayProxyUp = cTick.today_proxy_up
        self.todayProxyDown = cTick.today_proxy_down
        self.todayDirectUp = cTick.today_direct_up
        self.todayDirectDown = cTick.today_direct_down
        self.activeConns = cTick.active_conns
        self.coreMemoryBytes = cTick.core_memory_bytes
        self.connected = cTick.connected != 0
        self.backendMode = PicoRoutingMode(rawValue: cTick.backend_mode) ?? .unknown
        self.findProcessOff = cTick.find_process_off != 0
    }

    public init(
        ts: Int64,
        upRate: UInt64,
        downRate: UInt64,
        todayProxyUp: UInt64,
        todayProxyDown: UInt64,
        todayDirectUp: UInt64,
        todayDirectDown: UInt64,
        activeConns: UInt64,
        coreMemoryBytes: UInt64,
        connected: Bool,
        backendMode: PicoRoutingMode,
        findProcessOff: Bool
    ) {
        self.ts = ts
        self.upRate = upRate
        self.downRate = downRate
        self.todayProxyUp = todayProxyUp
        self.todayProxyDown = todayProxyDown
        self.todayDirectUp = todayDirectUp
        self.todayDirectDown = todayDirectDown
        self.activeConns = activeConns
        self.coreMemoryBytes = coreMemoryBytes
        self.connected = connected
        self.backendMode = backendMode
        self.findProcessOff = findProcessOff
    }
}

public struct RealtimeWaveTickJSON: Codable, Sendable, Equatable {
    public let ts: Int64
    public let upRate: UInt64
    public let downRate: UInt64
    public let todayProxyUp: UInt64
    public let todayProxyDown: UInt64
    public let todayDirectUp: UInt64
    public let todayDirectDown: UInt64
    public let activeConns: UInt64
    public let coreMemoryBytes: UInt64
    public let connected: Bool
    public let backendMode: String
    public let findProcessOff: Bool

    public func toWaveTick() -> PicoWaveTick {
        let mode: PicoRoutingMode
        switch backendMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "rule": mode = .rule
        case "direct": mode = .direct
        case "global": mode = .global
        default: mode = .unknown
        }
        return PicoWaveTick(
            ts: ts,
            upRate: upRate,
            downRate: downRate,
            todayProxyUp: todayProxyUp,
            todayProxyDown: todayProxyDown,
            todayDirectUp: todayDirectUp,
            todayDirectDown: todayDirectDown,
            activeConns: activeConns,
            coreMemoryBytes: coreMemoryBytes,
            connected: connected,
            backendMode: mode,
            findProcessOff: findProcessOff
        )
    }
}

public struct WaveHistoryTuple: Codable, Sendable, Equatable {
    public let timestamps: [Int64]
    public let upRates: [UInt64]
    public let downRates: [UInt64]

    public init(timestamps: [Int64], upRates: [UInt64], downRates: [UInt64]) {
        self.timestamps = timestamps
        self.upRates = upRates
        self.downRates = downRates
    }

    public init(from decoder: Decoder) throws {
        var container = try decoder.unkeyedContainer()
        self.timestamps = try container.decode([Int64].self)
        self.upRates = try container.decode([UInt64].self)
        self.downRates = try container.decode([UInt64].self)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.unkeyedContainer()
        try container.encode(timestamps)
        try container.encode(upRates)
        try container.encode(downRates)
    }
}

public struct WaveSubInit: Codable, Sendable, Equatable {
    public let subId: UInt64
    public let initial: RealtimeWaveTickJSON
    public let history: WaveHistoryTuple?
}

public struct ConnViewQuery: Codable, Sendable, Equatable {
    public var tab: String
    public var onlyProxy: Bool
    public var protocolFilter: String?
    public var search: String
    public var sortBy: String
    public var desc: Bool
    public var limit: Int

    enum CodingKeys: String, CodingKey {
        case tab
        case onlyProxy
        case protocolFilter = "protocol"
        case search
        case sortBy
        case desc
        case limit
    }

    public init(
        tab: String = "active",
        onlyProxy: Bool = false,
        protocolFilter: String? = nil,
        search: String = "",
        sortBy: String = "rate",
        desc: Bool = true,
        limit: Int = 200
    ) {
        self.tab = tab
        self.onlyProxy = onlyProxy
        self.protocolFilter = protocolFilter
        self.search = search
        self.sortBy = sortBy
        self.desc = desc
        self.limit = min(max(limit, 1), 1000)
    }
}

public struct LiveConnItem: Codable, Sendable, Equatable, Identifiable {
    public let id: String
    public let appName: String
    public let rawProcess: String
    public let iconCache: String?
    public let target: String
    public let rule: String
    public let exitNode: String
    public let chain: String
    public let isProxy: Bool
    public let protocolName: String
    public let startTs: Int64
    public let upRate: UInt64
    public let downRate: UInt64
    public let upBytes: UInt64
    public let downBytes: UInt64
    public let closedTs: Int64?

    enum CodingKeys: String, CodingKey {
        case id, appName, rawProcess, iconCache, target, rule, exitNode, chain, isProxy
        case protocolName = "protocol"
        case startTs, upRate, downRate, upBytes, downBytes, closedTs
    }
}

public struct RankSorts: Codable, Sendable, Equatable {
    public var app: String?
    public var domain: String?
    public var proxy: String?
    public var rule: String?

    public init(app: String? = nil, domain: String? = nil, proxy: String? = nil, rule: String? = nil) {
        self.app = app
        self.domain = domain
        self.proxy = proxy
        self.rule = rule
    }
}

public struct TrafficFilter: Codable, Sendable, Equatable {
    public var sorts: RankSorts
    public var startTs: Int64
    public var endTs: Int64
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
        case sorts, startTs, endTs, onlyProxy, trafficScope
        case protocolFilter = "protocol"
        case includeApps, excludeApps, includeProcesses, excludeProcesses
        case includeDomains, excludeDomains, includeExitNodes, excludeExitNodes
        case includeEntryGroups, includeRules, includeKeywords, excludeKeywords
    }

    public init(
        startTs: Int64,
        endTs: Int64,
        onlyProxy: Bool = false,
        trafficScope: String? = "all"
    ) {
        self.sorts = RankSorts()
        self.startTs = startTs
        self.endTs = endTs
        self.onlyProxy = onlyProxy
        self.trafficScope = trafficScope
        self.protocolFilter = nil
        self.includeApps = []
        self.excludeApps = []
        self.includeProcesses = []
        self.excludeProcesses = []
        self.includeDomains = []
        self.excludeDomains = []
        self.includeExitNodes = []
        self.excludeExitNodes = []
        self.includeEntryGroups = []
        self.includeRules = []
        self.includeKeywords = []
        self.excludeKeywords = []
    }
}

public struct RankItem: Codable, Sendable, Equatable, Identifiable {
    public let id: UInt32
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
}

public struct SamplingSegment: Codable, Sendable, Equatable {
    public let startTs: Int64
    public let endTs: Int64
}

public struct OverviewSnapshot: Codable, Sendable, Equatable {
    public let proxyUp: UInt64
    public let proxyDown: UInt64
    public let directUp: UInt64
    public let directDown: UInt64
    public let totalConns: UInt64
    public let bucketSec: Int64
    public let earliestTs: Int64?
    public let series: WaveHistoryTuple
    public let topApps: [RankItem]
    public let topDomains: [RankItem]
    public let topProxies: [RankItem]
    public let topRules: [RankItem]
    public let coverage: [SamplingSegment]
}

public struct OffsetCandidate: Codable, Sendable, Equatable {
    public let offsetSec: Int32
    public let label: String
    public let ts: Int64
}

public struct LocalTimeValidation: Codable, Sendable, Equatable {
    public let ok: Bool
    public let startTs: Int64?
    public let endTs: Int64?
    public let requestedEndTs: Int64?
    public let clippedToNow: Bool
    public let errorCode: String?
    public let suggestedStartTime: String?
    public let suggestedEndTime: String?
    public let startOffsetCandidates: [OffsetCandidate]
    public let endOffsetCandidates: [OffsetCandidate]
}

public struct LogCursor: Codable, Sendable, Equatable {
    public let epoch: UInt64
    public let view: UInt64
    public let revision: UInt64
    public let seq: UInt64
}

public enum LogStatus: String, Codable, Sendable, Equatable {
    case off
    case waiting
    case connecting
    case live
    case retrying
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = LogStatus(rawValue: raw) ?? .unknown
    }
}

public enum LogAction: String, Codable, Sendable {
    case start
    case stop
    case clear
}

public struct LogEntry: Codable, Sendable, Equatable {
    public let seq: UInt64
    public let time: Int64
    public let level: String
    public let kind: String
    public let payload: String?
    public let reason: String?
}

public struct LogBatch: Codable, Sendable, Equatable {
    public let cursor: LogCursor
    public let status: LogStatus
    public let first: UInt64
    public let snapshot: Bool
    public let dropped: UInt64
    public let truncated: UInt64
    public let entries: [LogEntry]
}
