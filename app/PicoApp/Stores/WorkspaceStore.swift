import Foundation
import Observation
import SwiftUI

/// Converged main-window navigation routes for M2–M4.
public enum PicoRoute: String, CaseIterable, Identifiable, Sendable, Hashable {
    case overview
    case audit
    case connections
    case logs
    case proxies
    case profiles
    case system
    case settings
    case repair

    public var id: String { rawValue }

    public static var sidebarPrimary: [PicoRoute] {
        [.overview, .audit, .connections, .logs]
    }

    public static var sidebarManagement: [PicoRoute] {
        [.proxies, .profiles, .system, .settings]
    }

    public var systemImage: String {
        switch self {
        case .overview: return "chart.xyaxis.line"
        case .audit: return "shield.lefthalf.filled.badge.checkmark"
        case .connections: return "point.3.connected.trianglepath.dotted"
        case .logs: return "text.alignleft"
        case .proxies: return "globe.asia.australia"
        case .profiles: return "doc.text.magnifyingglass"
        case .system: return "cpu"
        case .settings: return "gearshape"
        case .repair: return "wrench.and.screwdriver"
        }
    }

    public var localizationKey: String {
        switch self {
        case .overview: return "nav.overview"
        case .audit: return "nav.audit"
        case .connections: return "nav.connections"
        case .logs: return "nav.logs"
        case .proxies: return "nav.proxies"
        case .profiles: return "nav.profiles"
        case .system: return "nav.system"
        case .settings: return "nav.settings"
        case .repair: return "menu.openRepair"
        }
    }

    public var isM4Placeholder: Bool {
        switch self {
        case .proxies, .profiles, .system:
            return true
        case .overview, .audit, .connections, .logs, .settings, .repair:
            return false
        }
    }

    public static func from(_ raw: String) -> PicoRoute {
        PicoRoute(rawValue: raw) ?? .overview
    }
}

/// Entity profile target opened in the shared `.inspector(isPresented:)`.
public struct EntityInspectorTarget: Sendable, Equatable, Hashable {
    public let entityType: String // "app" | "domain"
    public let appId: UInt32?
    public let appKey: String?
    public let appName: String?
    public let domain: String?
    public let sourceRoute: PicoRoute
    public let sourceIntent: RangeIntent
    public let sourceZoom: ExplicitRange?
    public let sourceAnchorTs: Int64?
    public let sourceFilter: HistoryDimensionFilter
    public let sourceFocusId: String?

    public init(
        entityType: String,
        appId: UInt32? = nil,
        appKey: String? = nil,
        appName: String? = nil,
        domain: String? = nil,
        sourceRoute: PicoRoute,
        sourceIntent: RangeIntent,
        sourceZoom: ExplicitRange? = nil,
        sourceAnchorTs: Int64? = nil,
        sourceFilter: HistoryDimensionFilter = HistoryDimensionFilter(scope: .proxy),
        sourceFocusId: String? = nil
    ) {
        self.entityType = entityType
        self.appId = appId
        self.appKey = appKey
        self.appName = appName
        self.domain = domain
        self.sourceRoute = sourceRoute
        self.sourceIntent = sourceIntent
        self.sourceZoom = sourceZoom
        self.sourceAnchorTs = sourceAnchorTs
        self.sourceFilter = sourceFilter
        self.sourceFocusId = sourceFocusId
    }

    public var stableKey: String {
        if entityType == "app" {
            return "app:\(appKey ?? appName ?? String(appId ?? 0))"
        }
        return "domain:\(domain ?? "")"
    }
}

/// Snapshot captured when jumping from EntityInspector into Overview filter so the user
/// can cleanly return to the source page (e.g. Routing Audit) with original controls intact.
public struct ReturnContextSnapshot: Sendable, Equatable {
    public let sourceRoute: PicoRoute
    public let previousOverviewSession: WindowSessionSnapshot
    public let sourceFocusId: String?

    public init(
        sourceRoute: PicoRoute,
        previousOverviewSession: WindowSessionSnapshot,
        sourceFocusId: String? = nil
    ) {
        self.sourceRoute = sourceRoute
        self.previousOverviewSession = previousOverviewSession
        self.sourceFocusId = sourceFocusId
    }
}

/// Lifecycle notification emitted by `WorkspaceStore` to active page stores.
public enum WorkspaceLifecycleEvent: Sendable, Equatable {
    case windowForeground(generation: UInt64, route: PicoRoute)
    case windowBlurred(generation: UInt64)
    case windowHidden(generation: UInt64)
    case windowClosed(generation: UInt64)
    case systemWake(generation: UInt64, visible: Bool)
    case routeChanged(from: PicoRoute, to: PicoRoute, activationSeq: UInt64)
    case privacyChanged(enabled: Bool, generation: UInt64)
    case languageChanged(language: String)
}

/// Window-scoped `@Observable` coordinator decoupling high-frequency page state and navigation
/// from low-frequency `PicoAppModel` globals (avoiding `traySnapshot` redrawing pages).
@MainActor
@Observable
public final class WorkspaceStore {
    public var activeRoute: PicoRoute = .overview
    public var sidebarVisibility: NavigationSplitViewVisibility = .all
    var sidebarToggleX: CGFloat = 91
    public var isSidebarCollapsed: Bool = false
    public var isWindowVisible: Bool = false
    public var isWindowFocused: Bool = false
    public var windowGeneration: UInt64 = 0
    public var pageActivationSeq: UInt64 = 0
    public var privacyGeneration: UInt64 = 0

    // Transient overlays (strictly excluded from WindowSessionSnapshot)
    public var isCommandPalettePresented: Bool = false
    public var inspectorTarget: EntityInspectorTarget?
    public var isInspectorPresented: Bool = false
    public var returnContext: ReturnContextSnapshot?
    public var restoredFocusId: String?

    // Escape key hook for currently locked chart bucket (highest view-local priority below inspector)
    @ObservationIgnored public var onDismissLockedBucket: (() -> Bool)?
    @ObservationIgnored public var onRouteDeactivating: ((PicoRoute) -> Void)?
    @ObservationIgnored public var onRouteActivated: ((PicoRoute, UInt64) -> Void)?
    @ObservationIgnored public var onLifecycleEvent: ((WorkspaceLifecycleEvent) -> Void)?

    public init() {}

    /// Navigates through the single converged transition funnel:
    /// 1. Closes transient overlays belonging to the previous page
    /// 2. Deactivates old route so its tasks/streams stop BEFORE target activates
    /// 3. Increments `pageActivationSeq` and notifies target route
    public func transition(to nextRoute: PicoRoute, force: Bool = false) {
        if activeRoute == nextRoute && !force {
            return
        }
        let previous = activeRoute
        isCommandPalettePresented = false
        onRouteDeactivating?(previous)
        activeRoute = nextRoute
        pageActivationSeq &+= 1
        onRouteActivated?(nextRoute, pageActivationSeq)
        onLifecycleEvent?(.routeChanged(from: previous, to: nextRoute, activationSeq: pageActivationSeq))
    }

    public func toggleSidebar() {
        isSidebarCollapsed.toggle()
        sidebarVisibility = isSidebarCollapsed ? .detailOnly : .all
    }

    public func openInspector(_ target: EntityInspectorTarget) {
        inspectorTarget = target
        isInspectorPresented = true
    }

    public func closeInspector() {
        let focusToRestore = inspectorTarget?.sourceFocusId
        isInspectorPresented = false
        inspectorTarget = nil
        restoredFocusId = focusToRestore
    }

    /// Esc priority chain from topmost overlay downward:
    /// 1. Command Palette
    /// 2. Entity Inspector
    /// 3. Locked Chart Bucket
    @discardableResult
    public func handleEscapeKey() -> Bool {
        if isCommandPalettePresented {
            isCommandPalettePresented = false
            return true
        }
        if isInspectorPresented {
            closeInspector()
            return true
        }
        if let dismissBucket = onDismissLockedBucket, dismissBucket() {
            return true
        }
        return false
    }

    public func notifyWindowForeground(generation: UInt64) {
        windowGeneration = generation
        isWindowVisible = true
        isWindowFocused = true
        onLifecycleEvent?(.windowForeground(generation: generation, route: activeRoute))
    }

    public func notifyWindowBlurred(generation: UInt64) {
        windowGeneration = generation
        isWindowFocused = false
        onLifecycleEvent?(.windowBlurred(generation: generation))
    }

    public func notifyWindowHidden(generation: UInt64) {
        windowGeneration = generation
        isWindowVisible = false
        isWindowFocused = false
        isCommandPalettePresented = false
        closeInspector()
        onLifecycleEvent?(.windowHidden(generation: generation))
    }

    public func notifyWindowClosed(generation: UInt64) {
        windowGeneration = generation
        isWindowVisible = false
        isWindowFocused = false
        isCommandPalettePresented = false
        closeInspector()
        returnContext = nil
        pageActivationSeq &+= 1
        onLifecycleEvent?(.windowClosed(generation: generation))
    }

    public func notifySystemWake(generation: UInt64) {
        onLifecycleEvent?(.systemWake(generation: generation, visible: isWindowVisible))
    }

    public func notifyPrivacyChanged(enabled: Bool) {
        privacyGeneration &+= 1
        if enabled {
            isCommandPalettePresented = false
        }
        onLifecycleEvent?(.privacyChanged(enabled: enabled, generation: privacyGeneration))
    }

    public func notifyLanguageChanged(_ language: String) {
        onLifecycleEvent?(.languageChanged(language: language))
    }
}
