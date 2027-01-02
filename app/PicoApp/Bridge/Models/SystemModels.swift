import Foundation

public struct MenuMetricColumn: Codable, Sendable, Equatable {
    public let index: Int
    public let caption: String
    public let value: String
    public let width: UInt32
    public let shortWidth: UInt32

    public init(index: Int, caption: String, value: String, width: UInt32, shortWidth: UInt32) {
        self.index = index
        self.caption = caption
        self.value = value
        self.width = width
        self.shortWidth = shortWidth
    }
}

public struct TrayTopApp: Codable, Sendable, Equatable {
    public let name: String
    public let rateBytesPerSec: UInt64
}

public struct TraySnapshot: Codable, Sendable, Equatable {
    public let statusText: String
    public let proxyText: String
    public let directText: String
    public let topAppsText: String
    public let systemSummaryText: String
    public let connected: Bool
    public let canControl: Bool
    public let paused: Bool
    public let privacyMode: Bool
    public let language: String
    public let backendMode: String
    public let todayProxyUp: UInt64
    public let todayProxyDown: UInt64
    public let todayDirectUp: UInt64
    public let todayDirectDown: UInt64
    public let topLiveApps: [TrayTopApp]
    public let sysproxyText: String
    public let sysproxyChecked: Bool
    public let sysproxyEnabled: Bool
    public let sysproxyState: SysProxyDisplayState
    public let sysproxySimulated: Bool
    public let showIcon: Bool
    public let leftClick: String
    public let columns: [MenuMetricColumn]
    public let columnsSummary: String
}

public enum PicoHostEvent: Sendable, Equatable {
    case coreStateChanged(CoreStatus)
    case profilesUpdated(ProfileChangeEvent)
    case sysProxyStateChanged(SysProxyStatus)
    case settingsChanged(settings: AppSettings, loginItemIntent: Bool?, appearanceChanged: Bool)
    case traySnapshotUpdated(TraySnapshot)
    case iconCacheInvalidated(epoch: UInt64)
    case shutdownVetoed(reason: String, sysproxyRestored: Bool, tunReleased: Bool)
    case unknown(String)
}

private struct RawHostEventEnvelope: Decodable {
    let type: String
    let status: JSONValue?
    let change: ProfileChangeEvent?
    let settings: AppSettings?
    let loginItemIntent: Bool?
    let appearanceChanged: Bool?
    let snapshot: TraySnapshot?
    let epoch: UInt64?
    let reason: String?
    let sysproxyRestored: Bool?
    let tunReleased: Bool?
}

extension PicoHostEvent {
    public static func decode(from data: Data, decoder: JSONDecoder = JSONDecoder()) throws -> PicoHostEvent {
        let env = try decoder.decode(RawHostEventEnvelope.self, from: data)
        switch env.type {
        case "coreStateChanged":
            struct CoreEvent: Decodable { let status: CoreStatus }
            return .coreStateChanged(try decoder.decode(CoreEvent.self, from: data).status)
        case "profilesUpdated":
            guard let change = env.change else { return .unknown(env.type) }
            return .profilesUpdated(change)
        case "sysProxyStateChanged":
            struct SpEvent: Decodable { let status: SysProxyStatus }
            return .sysProxyStateChanged(try decoder.decode(SpEvent.self, from: data).status)
        case "settingsChanged":
            guard let settings = env.settings else { return .unknown(env.type) }
            return .settingsChanged(
                settings: settings,
                loginItemIntent: env.loginItemIntent,
                appearanceChanged: env.appearanceChanged ?? false
            )
        case "traySnapshotUpdated":
            guard let snapshot = env.snapshot else { return .unknown(env.type) }
            return .traySnapshotUpdated(snapshot)
        case "iconCacheInvalidated":
            return .iconCacheInvalidated(epoch: env.epoch ?? 0)
        case "shutdownVetoed":
            return .shutdownVetoed(
                reason: env.reason ?? "unknown",
                sysproxyRestored: env.sysproxyRestored ?? false,
                tunReleased: env.tunReleased ?? false
            )
        default:
            return .unknown(env.type)
        }
    }
}

public struct ProcessControl: Codable, Sendable, Equatable {
    public let active: Bool
    public let revision: UInt64

    public init(active: Bool, revision: UInt64) {
        self.active = active
        self.revision = revision
    }
}

public struct ProcessQuery: Codable, Sendable, Equatable {
    public var revision: UInt64
    public var query: String
    public var sortBy: String
    public var desc: Bool
    public var offset: Int
    public var limit: Int

    public init(
        revision: UInt64 = 0,
        query: String = "",
        sortBy: String = "cpu",
        desc: Bool = true,
        offset: Int = 0,
        limit: Int = 80
    ) {
        self.revision = revision
        self.query = query
        self.sortBy = sortBy
        self.desc = desc
        self.offset = offset
        self.limit = limit
    }
}

public struct SavedFilterChip: Codable, Sendable, Equatable {
    public var kind: String
    public var mode: String
    public var stableKey: String
    public var label: String

    public init(kind: String, mode: String = "include", stableKey: String, label: String) {
        self.kind = kind
        self.mode = mode
        self.stableKey = stableKey
        self.label = label
    }
}

public struct SavedCompareCustomStart: Codable, Sendable, Equatable {
    public var date: String
    public var time: String?
    public var utcOffsetSec: Int32?
}

public struct SavedViewConfig: Codable, Sendable, Equatable {
    public var rangeIntent: JSONValue
    public var isFixedDate: Bool
    public var compareMode: String
    public var compareCustomStart: SavedCompareCustomStart?
    public var trafficScope: String
    public var protocolFilter: String?
    public var chips: [SavedFilterChip]

    enum CodingKeys: String, CodingKey {
        case rangeIntent, isFixedDate, compareMode, compareCustomStart, trafficScope
        case protocolFilter = "protocol"
        case chips
    }
}

public struct SavedViewDto: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var group: String
    public var tags: [String]
    public var pinned: Bool
    public var config: SavedViewConfig
    public var createdAt: Int64
    public var updatedAt: Int64
}

public struct QuickSearchItemDto: Codable, Sendable, Equatable {
    public let kind: String
    public let id: UInt32?
    public let stableKey: String
    public let name: String
    public let subLabel: String?
    public let iconCache: String?
}

public enum WaveStreamEvent: Sendable, Equatable {
    case initialized(WaveSubInit)
    case tick(PicoWaveTick)
    case resyncRequired(droppedCount: Int)
    case ended(status: Int32, reason: String)
}

public enum ConnectionsStreamEvent: Sendable, Equatable {
    case waiting
    case snapshot([LiveConnItem])
    case ended(status: Int32, reason: String)
}

public enum MonitorStreamEvent: Sendable, Equatable {
    case initialized(JSONValue)
    case frame(JSONValue)
    case resyncRequired(reason: String)
    case ended(status: Int32, reason: String)
}
