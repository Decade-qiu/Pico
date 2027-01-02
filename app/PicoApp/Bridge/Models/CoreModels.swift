import Foundation

public enum PicoSource: String, Codable, Sendable, Equatable {
    case unconfigured
    case external
    case managed
    case repair
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = PicoSource(rawValue: raw) ?? .unknown
    }
}

public struct RuntimeCapabilities: Codable, Sendable, Equatable {
    public let isolated: Bool
    public let simulatedSysproxy: Bool
    public let simulatedTun: Bool
    public let allowLoginItem: Bool
    public let allowAutoUpdate: Bool
    public let reason: String

    public init(
        isolated: Bool = true,
        simulatedSysproxy: Bool = true,
        simulatedTun: Bool = true,
        allowLoginItem: Bool = false,
        allowAutoUpdate: Bool = false,
        reason: String = "debug"
    ) {
        self.isolated = isolated
        self.simulatedSysproxy = simulatedSysproxy
        self.simulatedTun = simulatedTun
        self.allowLoginItem = allowLoginItem
        self.allowAutoUpdate = allowAutoUpdate
        self.reason = reason
    }
}

public struct PicoInitConfig: Codable, Sendable, Equatable {
    public let productionRoot: String
    public let overrideDataDir: String?
    public let bundleGeoDir: String
    public let isDevHost: Bool
    public let isTest: Bool

    public init(
        productionRoot: String,
        overrideDataDir: String?,
        bundleGeoDir: String,
        isDevHost: Bool,
        isTest: Bool = false
    ) {
        self.productionRoot = productionRoot
        self.overrideDataDir = overrideDataDir
        self.bundleGeoDir = bundleGeoDir
        self.isDevHost = isDevHost
        self.isTest = isTest
    }
}

public struct PicoInitResult: Codable, Sendable, Equatable {
    public let handle: UInt64
    public let abiVersion: UInt32
    public let dataRoot: String
    public let capabilities: RuntimeCapabilities
    public let settings: AppSettings
    public let coreStatus: CoreStatus
    public let sysproxyStatus: SysProxyStatus
    public let traySnapshot: TraySnapshot
}

public struct TunStatus: Codable, Sendable, Equatable {
    public let service: String
    public let simulated: Bool
    public let active: Bool
    public let error: String?
}

public struct ProfileDraftSummary: Codable, Sendable, Equatable {
    public let id: String
    public let source: String
    public let nodes: Int
    public let groups: Int
    public let rules: Int
    public let providers: Int
    public let overrides: [String]
    public let processMode: String
    public let issue: String?
}

public struct CoreStatus: Codable, Sendable, Equatable {
    public let seq: UInt64
    public let generation: UInt64
    public let source: PicoSource
    public let version: String
    public let instance: String?
    public let revision: String?
    public let draft: ProfileDraftSummary?
    public let active: ProfileDraftSummary?
    public let port: UInt16?
    public let candidatePort: UInt16?
    public let ownerConflict: Bool
    public let ownerOrphan: Bool
    public let busy: Bool
    public let error: String?
    public let statisticsOffline: Bool
    public let canReturn: Bool
    public let diagnostics: [String]
    public let tun: TunStatus
}

public enum SysProxyDisplayState: String, Codable, Sendable, Equatable {
    case unsupported
    case off
    case busy
    case active
    case externalModified
    case needsRepair
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = SysProxyDisplayState(rawValue: raw) ?? .unknown
    }
}

public struct SysProxyConflictInfo: Codable, Sendable, Equatable {
    public let kind: String
    public let serviceName: String
    public let newServiceName: String?
    public let hasPac: Bool
    public let hasAutoDiscovery: Bool
    public let changedFields: [String]
    public let failedSteps: [String]
    public let confirmToken: String?
}

public struct SysProxyStatus: Codable, Sendable, Equatable {
    public let seq: UInt64
    public let supported: Bool
    public let simulated: Bool
    public let desired: Bool
    public let state: SysProxyDisplayState
    public let canEnable: Bool
    public let corePort: UInt16?
    public let activePort: UInt16?
    public let serviceName: String?
    public let osHttpEnabled: Bool
    public let osHttpsEnabled: Bool
    public let osSocksEnabled: Bool
    public let osPacEnabled: Bool
    public let osAutoDiscovery: Bool
    public let osMatchesPico: Bool
    public let guardEnabled: Bool
    public let guardIntervalSec: UInt32
    public let guardPaused: Bool
    public let autoEnableOnStart: Bool
    public let bypass: [String]
    public let hasPendingRecovery: Bool
    public let lastNotice: String?
    public let error: String?
    public let conflict: SysProxyConflictInfo?
}

public struct MonitorNetworkSettings: Codable, Sendable, Equatable {
    public var source: String
    public var mode: String
    public var interfaceKey: String?

    public init(source: String = "mihomo", mode: String = "downloadFirst", interfaceKey: String? = nil) {
        self.source = source
        self.mode = mode
        self.interfaceKey = interfaceKey
    }

    private enum CodingKeys: String, CodingKey {
        case source
        case mode
        case interfaceKey
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.source = (try? c.decodeIfPresent(String.self, forKey: .source)) ?? "mihomo"
        self.mode = (try? c.decodeIfPresent(String.self, forKey: .mode)) ?? "downloadFirst"
        self.interfaceKey = try? c.decodeIfPresent(String.self, forKey: .interfaceKey)
    }
}

public struct MonitorSettings: Codable, Sendable, Equatable {
    public static let defaultOrder: [String] = ["network", "cpu", "memory", "temperature", "disk"]

    public var version: UInt8
    public var showIcon: Bool
    public var enabled: [String]
    public var order: [String]
    public var intervalSec: UInt64
    public var network: MonitorNetworkSettings
    public var memoryMode: String
    public var temperatureSource: String
    public var leftClick: String
    /// Preserves unknown future monitor schema payloads verbatim when `version != 1`.
    public var rawFuture: JSONValue?

    public init(
        version: UInt8 = 1,
        showIcon: Bool = true,
        enabled: [String] = [],
        order: [String] = MonitorSettings.defaultOrder,
        intervalSec: UInt64 = 2,
        network: MonitorNetworkSettings = MonitorNetworkSettings(),
        memoryMode: String = "percent",
        temperatureSource: String = "cpuMax",
        leftClick: String = "showMain",
        rawFuture: JSONValue? = nil
    ) {
        self.version = version
        self.showIcon = showIcon
        self.enabled = enabled
        self.order = order
        self.intervalSec = intervalSec
        self.network = network
        self.memoryMode = memoryMode
        self.temperatureSource = temperatureSource
        self.leftClick = leftClick
        self.rawFuture = rawFuture
    }

    private enum CodingKeys: String, CodingKey {
        case version
        case showIcon
        case enabled
        case order
        case intervalSec
        case network
        case memoryMode
        case temperatureSource
        case leftClick
    }

    public init(from decoder: Decoder) throws {
        let raw = try JSONValue(from: decoder)
        guard case .object(let obj) = raw else {
            self.init()
            return
        }
        if let verVal = obj["version"], verVal.uint64Value != 1 {
            let parsedVer = verVal.uint64Value.map { UInt8(clamping: $0) } ?? 1
            self.init(version: parsedVer, rawFuture: raw)
            return
        }
        let showIcon = obj["showIcon"]?.boolValue ?? true
        let enabled: [String]
        if case .array(let arr) = obj["enabled"] {
            enabled = arr.compactMap(\.stringValue)
        } else {
            enabled = []
        }
        let order: [String]
        if case .array(let arr) = obj["order"] {
            let parsed = arr.compactMap(\.stringValue)
            order = parsed.isEmpty ? Self.defaultOrder : parsed
        } else {
            order = Self.defaultOrder
        }
        let intervalSec = obj["intervalSec"]?.uint64Value ?? 2
        let netObj = obj["network"]
        let network = MonitorNetworkSettings(
            source: netObj?["source"]?.stringValue ?? "mihomo",
            mode: netObj?["mode"]?.stringValue ?? "downloadFirst",
            interfaceKey: netObj?["interfaceKey"]?.stringValue
        )
        let memoryMode = obj["memoryMode"]?.stringValue ?? "percent"
        let temperatureSource = obj["temperatureSource"]?.stringValue ?? "cpuMax"
        let leftClick = obj["leftClick"]?.stringValue ?? "showMain"
        self.init(
            version: 1,
            showIcon: showIcon,
            enabled: enabled,
            order: order,
            intervalSec: intervalSec,
            network: network,
            memoryMode: memoryMode,
            temperatureSource: temperatureSource,
            leftClick: leftClick,
            rawFuture: nil
        )
    }

    public func encode(to encoder: Encoder) throws {
        if let rawFuture {
            try rawFuture.encode(to: encoder)
            return
        }
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(version, forKey: .version)
        try c.encode(showIcon, forKey: .showIcon)
        try c.encode(enabled, forKey: .enabled)
        try c.encode(order, forKey: .order)
        try c.encode(intervalSec, forKey: .intervalSec)
        try c.encode(network, forKey: .network)
        try c.encode(memoryMode, forKey: .memoryMode)
        try c.encode(temperatureSource, forKey: .temperatureSource)
        try c.encode(leftClick, forKey: .leftClick)
    }
}

public struct RecentProxySwitch: Codable, Sendable, Equatable {
    public let group: String
    public let node: String
    public let switchedAt: Int64
}

public struct AppSettings: Codable, Sendable, Equatable {
    public var schemaVersion: UInt32
    public var revision: UInt64
    public var source: PicoSource
    public var controllerUrl: String
    public var socketPath: String?
    public var secret: String
    public var autoStart: Bool
    public var showTraySpeed: Bool
    public var monitor: MonitorSettings
    public var retentionMinuteDays: UInt32
    public var retentionHourDays: UInt32
    public var language: String
    public var overviewRefreshSec: UInt32
    public var delayTestUrl: String
    public var delayTestTimeoutMs: UInt32
    public var hideUnavailableNodes: Bool
    public var proxySortMode: String
    public var privacyMode: Bool
    public var favoriteNodes: [String]
    public var recentProxySwitches: [RecentProxySwitch]
    public var appearanceMode: String
    public var themeId: String
    public var accentId: String
    public var chartPaletteId: String
    public var vibrancy: String
    public var sysproxyAutoEnable: Bool
    public var sysproxyGuard: Bool
    public var sysproxyGuardIntervalSec: UInt32
    public var sysproxyBypass: [String]
    public var coreFindProcessMode: String
}

public struct ShutdownOutcome: Codable, Sendable, Equatable {
    public let outcome: String
    public let warnings: [String]?
    public let reason: String?
    public let sysproxyRestored: Bool?
    public let tunReleased: Bool?

    public var isCommitted: Bool { outcome == "committed" }
    public var isVetoed: Bool { outcome == "vetoed" }
}

public struct DiscoveredBackend: Codable, Sendable, Equatable {
    public let name: String
    public let source: String
    public let controllerUrl: String
    public let socketPath: String?
    public let reachable: Bool
    public let unixOnly: Bool
}

public struct StorageStats: Codable, Sendable, Equatable {
    public let dbBytes: UInt64
    public let dbMainBytes: UInt64
    public let dbWalBytes: UInt64
    public let iconsBytes: UInt64
    public let iconsCount: UInt64
    public let minuteRows: UInt64
    public let hourRows: UInt64
    public let dayRows: UInt64
    public let processRows: UInt64
    public let appCount: UInt64
    public let processCount: UInt64
    public let domainCount: UInt64
    public let proxyCount: UInt64
    public let ruleCount: UInt64
    public let earliestTs: Int64?
}

public struct ActiveRuntimeYaml: Codable, Sendable, Equatable {
    public let yaml: String
    public let mode: String
    public let port: UInt16
    public let revision: String
}

public struct GeoStatus: Codable, Sendable, Equatable {
    public let version: String?
    public let updatedAt: Int64?
    public let files: [JSONValue]?
    public let ready: Bool?
    public let error: String?
}

public enum TunAction: String, Codable, Sendable {
    case check
    case install
    case repair
    case uninstall
    case enable
    case disable
}

public struct ProfileChangeEvent: Codable, Sendable, Equatable {
    public let serial: UInt64
    public let uid: String?
}
