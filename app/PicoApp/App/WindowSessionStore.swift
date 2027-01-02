import Foundation

/// Allowlisted in-memory window controls session preserved across main-window close/reopen.
/// Strictly excludes settings, credentials, secrets, query results, logs (enabled/search/entries/cursor),
/// confirmations, inspectors, raw YAML, and process sampling state.
public struct WindowSessionSnapshot: Codable, Sendable, Equatable {
    // Global route & settings tab
    public var page: String
    public var settingsTab: String

    // Overview controls
    public var overviewRange: String
    public var overviewRangeIntent: RangeIntent
    public var overviewZoom: ExplicitRange?
    public var overviewCompareMode: String
    public var overviewCompareCustomStart: SavedCompareCustomStart?
    public var overviewCompareOverlay: Bool
    public var overviewScope: String
    public var overviewProtocol: String?
    public var overviewChips: [SavedFilterChip]
    // Entity IDs remain valid across window recreation within this running core.
    public var overviewEntityIDs: [String: UInt32]?
    public var overviewDomainMode: String
    public var overviewProxyMode: String
    public var overviewScale: String
    public var overviewPaused: Bool
    public var overviewAnchorTs: Int64?
    public var overviewAppSort: String
    public var overviewDomainSort: String
    public var overviewProxySort: String
    public var overviewRuleSort: String

    // Routing Audit controls
    public var auditTab: String
    public var auditIntent: RangeIntent
    public var auditScope: String
    public var auditProtocol: String?
    public var auditSearch: String
    public var auditMinBytes: UInt64
    public var auditMinMixPercent: UInt8
    public var auditHidePrivateIps: Bool
    public var auditGroupByNetwork: Bool

    // Connections controls
    public var connectionsTab: String
    public var connectionsSearch: String
    public var connectionsProtocol: String?
    public var connectionsOnlyProxy: Bool
    public var connectionsSort: String
    public var connectionsSortDesc: Bool
    public var connectionsPaused: Bool

    // M4 Proxies controls (preserved allowlist)
    public var proxiesSearch: String
    public var proxiesFavorites: Bool

    // M4 System controls (preserved allowlist — never includes processesActive)
    public var systemSeconds: Int
    public var systemNetwork: String
    public var systemOrder: String
    public var systemSearch: String
    public var systemMode: String
    public var systemProcessOrder: String

    public init(
        page: String = "overview",
        settingsTab: String = "general",
        overviewRange: String = "12h",
        overviewRangeIntent: RangeIntent? = nil,
        overviewZoom: ExplicitRange? = nil,
        overviewCompareMode: String = "off",
        overviewCompareCustomStart: SavedCompareCustomStart? = nil,
        overviewCompareOverlay: Bool = true,
        overviewScope: String = "proxy",
        overviewProtocol: String? = nil,
        overviewChips: [SavedFilterChip] = [],
        overviewDomainMode: String = "root",
        overviewProxyMode: String = "exit",
        overviewScale: String = "symlog",
        overviewPaused: Bool = false,
        overviewAnchorTs: Int64? = nil,
        overviewAppSort: String = "total",
        overviewDomainSort: String = "total",
        overviewProxySort: String = "total",
        overviewRuleSort: String = "total",
        auditTab: String = AuditTabKind.ipAndUnknown.rawValue,
        auditIntent: RangeIntent = .rolling(preset: "12h"),
        auditScope: String = "proxy",
        auditProtocol: String? = nil,
        auditSearch: String = "",
        auditMinBytes: UInt64 = 0,
        auditMinMixPercent: UInt8 = 0,
        auditHidePrivateIps: Bool = true,
        auditGroupByNetwork: Bool = false,
        connectionsTab: String = "active",
        connectionsSearch: String = "",
        connectionsProtocol: String? = nil,
        connectionsOnlyProxy: Bool = false,
        connectionsSort: String = "rate",
        connectionsSortDesc: Bool = true,
        connectionsPaused: Bool = false,
        proxiesSearch: String = "",
        proxiesFavorites: Bool = false,
        systemSeconds: Int = 300,
        systemNetwork: String = "all",
        systemOrder: String = "cpu",
        systemSearch: String = "",
        systemMode: String = "overview",
        systemProcessOrder: String = "cpu"
    ) {
        self.page = page
        self.settingsTab = settingsTab
        self.overviewRange = overviewRange
        self.overviewRangeIntent = overviewRangeIntent ?? .rolling(preset: overviewRange)
        self.overviewZoom = overviewZoom
        self.overviewCompareMode = overviewCompareMode
        self.overviewCompareCustomStart = overviewCompareCustomStart
        self.overviewCompareOverlay = overviewCompareOverlay
        self.overviewScope = overviewScope
        self.overviewProtocol = overviewProtocol
        self.overviewChips = overviewChips
        self.overviewDomainMode = overviewDomainMode
        self.overviewProxyMode = overviewProxyMode
        self.overviewScale = overviewScale
        self.overviewPaused = overviewPaused
        self.overviewAnchorTs = overviewAnchorTs
        self.overviewAppSort = overviewAppSort
        self.overviewDomainSort = overviewDomainSort
        self.overviewProxySort = overviewProxySort
        self.overviewRuleSort = overviewRuleSort
        self.auditTab = auditTab
        self.auditIntent = auditIntent
        self.auditScope = auditScope
        self.auditProtocol = auditProtocol
        self.auditSearch = auditSearch
        self.auditMinBytes = auditMinBytes
        self.auditMinMixPercent = auditMinMixPercent
        self.auditHidePrivateIps = auditHidePrivateIps
        self.auditGroupByNetwork = auditGroupByNetwork
        self.connectionsTab = connectionsTab
        self.connectionsSearch = connectionsSearch
        self.connectionsProtocol = connectionsProtocol
        self.connectionsOnlyProxy = connectionsOnlyProxy
        self.connectionsSort = connectionsSort
        self.connectionsSortDesc = connectionsSortDesc
        self.connectionsPaused = connectionsPaused
        self.proxiesSearch = proxiesSearch
        self.proxiesFavorites = proxiesFavorites
        self.systemSeconds = systemSeconds
        self.systemNetwork = systemNetwork
        self.systemOrder = systemOrder
        self.systemSearch = systemSearch
        self.systemMode = systemMode
        self.systemProcessOrder = systemProcessOrder
    }

    public static let validPages: Set<String> = [
        "overview", "audit", "connections", "logs",
        "proxies", "profiles", "system", "settings", "repair",
    ]
    public static let validScopes: Set<String> = ["proxy", "direct", "proxy_and_direct", "all"]
    public static let validProtocols: Set<String> = ["tcp", "udp"]
    public static let validCompareModes: Set<String> = ["off", "previous_period", "custom"]
    public static let validRankSorts: Set<String> = ["total", "up", "down", "delta_desc", "delta_asc"]
    public static let validConnSorts: Set<String> = ["rate", "total", "time"]
    public static let validConnTabs: Set<String> = ["active", "closed"]

    /// Normalizes enums, time ordering, and string bounds strictly according to the A3 allowlist.
    public func sanitized() -> WindowSessionSnapshot {
        var clean = self
        if !Self.validPages.contains(clean.page) {
            clean.page = "overview"
        }
        if !Self.validScopes.contains(clean.overviewScope) {
            clean.overviewScope = "proxy"
        }
        if let proto = clean.overviewProtocol?.lowercased(), Self.validProtocols.contains(proto) {
            clean.overviewProtocol = proto
        } else {
            clean.overviewProtocol = nil
        }
        if !Self.validCompareModes.contains(clean.overviewCompareMode) {
            clean.overviewCompareMode = "off"
        }
        if let zoom = clean.overviewZoom, !zoom.isValid {
            clean.overviewZoom = nil
        }
        if clean.overviewDomainMode != "root" && clean.overviewDomainMode != "full" {
            clean.overviewDomainMode = "root"
        }
        if clean.overviewProxyMode != "exit" && clean.overviewProxyMode != "group" {
            clean.overviewProxyMode = "exit"
        }
        if clean.overviewScale != "symlog" && clean.overviewScale != "linear" {
            clean.overviewScale = "symlog"
        }
        if !Self.validRankSorts.contains(clean.overviewAppSort) { clean.overviewAppSort = "total" }
        if !Self.validRankSorts.contains(clean.overviewDomainSort) { clean.overviewDomainSort = "total" }
        if !Self.validRankSorts.contains(clean.overviewProxySort) { clean.overviewProxySort = "total" }
        if !Self.validRankSorts.contains(clean.overviewRuleSort) { clean.overviewRuleSort = "total" }
        if clean.overviewChips.count > 64 {
            clean.overviewChips = Array(clean.overviewChips.prefix(64))
        }

        if let ids = clean.overviewEntityIDs {
            let allowed = Set(clean.overviewChips.map { $0.kind + ":" + $0.stableKey })
            clean.overviewEntityIDs = ids.filter { allowed.contains($0.key) }
        }

        // Audit normalization (legacy "leak" and unknown values normalize to "ip_and_unknown")
        clean.auditTab = AuditTabKind.normalize(clean.auditTab).rawValue
        if !Self.validScopes.contains(clean.auditScope) {
            clean.auditScope = "proxy"
        }
        if let proto = clean.auditProtocol?.lowercased(), Self.validProtocols.contains(proto) {
            clean.auditProtocol = proto
        } else {
            clean.auditProtocol = nil
        }
        clean.auditSearch = String(clean.auditSearch.prefix(256))
        clean.auditMinMixPercent = min(clean.auditMinMixPercent, 100)

        // Connections normalization
        if !Self.validConnTabs.contains(clean.connectionsTab) {
            clean.connectionsTab = "active"
        }
        clean.connectionsSearch = String(clean.connectionsSearch.prefix(256))
        if let proto = clean.connectionsProtocol?.lowercased(), Self.validProtocols.contains(proto) {
            clean.connectionsProtocol = proto
        } else {
            clean.connectionsProtocol = nil
        }
        if !Self.validConnSorts.contains(clean.connectionsSort) {
            clean.connectionsSort = "rate"
        }

        // M4 controls
        clean.proxiesSearch = String(clean.proxiesSearch.prefix(256))
        clean.systemSearch = String(clean.systemSearch.prefix(256))
        clean.systemSeconds = min(max(clean.systemSeconds, 60), 3600)

        // RangeIntent explicit validation
        if case .explicit(let s, let e) = clean.overviewRangeIntent, e <= s {
            clean.overviewRangeIntent = .rolling(preset: "12h")
            clean.overviewRange = "12h"
        }
        if case .explicit(let s, let e) = clean.auditIntent, e <= s {
            clean.auditIntent = .rolling(preset: "12h")
        }

        return clean
    }

    /// Removes raw user-entered search terms and raw keyword chips when Privacy Mode activates.
    public mutating func scrubRawTextForPrivacy() {
        auditSearch = ""
        connectionsSearch = ""
        proxiesSearch = ""
        systemSearch = ""
        overviewChips.removeAll { $0.kind == "keyword" }
    }
}

/// Shell capability implementing `get_window_session` and `save_window_session` purely in memory.
@MainActor
public final class WindowSessionStore {
    private var session: WindowSessionSnapshot?

    public init() {}

    public func currentSession() -> WindowSessionSnapshot? {
        session
    }

    public func saveSession(_ snapshot: WindowSessionSnapshot) {
        session = snapshot.sanitized()
    }

    public func updateSession(_ mutate: (inout WindowSessionSnapshot) -> Void) {
        var next = session ?? WindowSessionSnapshot()
        mutate(&next)
        session = next.sanitized()
    }

    public func scrubForPrivacy() {
        guard var current = session else { return }
        current.scrubRawTextForPrivacy()
        session = current
    }

    public func clear() {
        session = nil
    }
}
