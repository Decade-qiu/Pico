import Foundation

/// Allowlisted in-memory window controls session preserved across main-window close/reopen.
/// Strictly excludes settings, credentials, secrets, query results, logs, raw YAML, and process sampling state.
public struct WindowSessionSnapshot: Codable, Sendable, Equatable {
    public var page: String
    public var settingsTab: String
    public var overviewRange: String
    public var overviewScope: String
    public var overviewProtocol: String?
    public var overviewScale: String
    public var auditTab: String
    public var auditSearch: String
    public var connectionsTab: String
    public var connectionsSearch: String
    public var connectionsOnlyProxy: Bool
    public var connectionsSort: String
    public var proxiesSearch: String
    public var systemSeconds: Int
    public var systemOrder: String
    public var systemMode: String

    public init(
        page: String = "overview",
        settingsTab: String = "core",
        overviewRange: String = "12h",
        overviewScope: String = "proxy",
        overviewProtocol: String? = nil,
        overviewScale: String = "symlog",
        auditTab: String = "leak",
        auditSearch: String = "",
        connectionsTab: String = "active",
        connectionsSearch: String = "",
        connectionsOnlyProxy: Bool = false,
        connectionsSort: String = "rate",
        proxiesSearch: String = "",
        systemSeconds: Int = 300,
        systemOrder: String = "cpu",
        systemMode: String = "overview"
    ) {
        self.page = page
        self.settingsTab = settingsTab
        self.overviewRange = overviewRange
        self.overviewScope = overviewScope
        self.overviewProtocol = overviewProtocol
        self.overviewScale = overviewScale
        self.auditTab = auditTab
        self.auditSearch = auditSearch
        self.connectionsTab = connectionsTab
        self.connectionsSearch = connectionsSearch
        self.connectionsOnlyProxy = connectionsOnlyProxy
        self.connectionsSort = connectionsSort
        self.proxiesSearch = proxiesSearch
        self.systemSeconds = systemSeconds
        self.systemOrder = systemOrder
        self.systemMode = systemMode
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
        // Sanitize lengths & allowlist bounds; never stores secrets, logs, or process sampling switches.
        var clean = snapshot
        clean.auditSearch = String(clean.auditSearch.prefix(256))
        clean.connectionsSearch = String(clean.connectionsSearch.prefix(256))
        clean.proxiesSearch = String(clean.proxiesSearch.prefix(256))
        session = clean
    }

    public func clear() {
        session = nil
    }
}
