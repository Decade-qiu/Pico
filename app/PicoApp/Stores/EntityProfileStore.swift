import Foundation
import Observation

/// `@MainActor @Observable` store backing the shared `EntityProfileInspectorView`.
/// Preserves the caller's exact time range, zoom, anchor, and filter context (never leaking
/// Overview's filter when opened from Routing Audit), supports an isolated 24-hour toggle
/// without mutating the parent page, cancels stale requests on entity switch, and releases
/// all data on close or hide.
@MainActor
@Observable
public final class EntityProfileStore {
    public private(set) var target: EntityInspectorTarget?
    public private(set) var profile: EntityProfileResponse?
    public private(set) var isLoading: Bool = false
    public private(set) var error: String?
    public private(set) var use24hMode: Bool = false

    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private let clock: any PicoClock
    @ObservationIgnored private let channels = RequestChannelPool()
    @ObservationIgnored private var windowGeneration: UInt64 = 1
    @ObservationIgnored private var privacyGeneration: UInt64 = 0
    @ObservationIgnored private var isOpen: Bool = false

    public init(service: any PicoTrafficService, clock: any PicoClock = SystemPicoClock()) {
        self.service = service
        self.clock = clock
    }

    public var activeIntent: RangeIntent {
        if use24hMode {
            return .rolling(preset: "24h")
        }
        return target?.sourceIntent ?? .rolling(preset: "24h")
    }

    public var activeZoom: ExplicitRange? {
        use24hMode ? nil : target?.sourceZoom
    }

    /// Opens or pivots to a new entity target, cancelling any in-flight request immediately.
    @discardableResult
    public func open(
        _ newTarget: EntityInspectorTarget,
        windowGeneration: UInt64,
        privacyGeneration: UInt64,
        default24h: Bool = false
    ) -> Task<Void, Never> {
        self.windowGeneration = windowGeneration
        self.privacyGeneration = privacyGeneration
        self.target = newTarget
        self.use24hMode = default24h
        self.isOpen = true
        self.profile = nil
        self.error = nil
        return loadCurrentTarget()
    }

    /// Toggles the isolated "Last 24 Hours" view without touching the parent page's range.
    /// Toggling back off restores the source target's exact interval, zoom, and anchor.
    @discardableResult
    public func setUse24hMode(_ enabled: Bool) -> Task<Void, Never>? {
        guard target != nil, use24hMode != enabled else { return nil }
        use24hMode = enabled
        return loadCurrentTarget()
    }

    @discardableResult
    public func retry() -> Task<Void, Never>? {
        guard target != nil, isOpen else { return nil }
        return loadCurrentTarget()
    }

    /// Releases inspector data and invalidates all pending requests on close or window hide.
    public func clear() {
        isOpen = false
        channels.cancelAll()
        target = nil
        profile = nil
        isLoading = false
        error = nil
        use24hMode = false
    }

    public func handlePrivacyChanged(newGeneration: UInt64) {
        privacyGeneration = newGeneration
        channels.cancelAll()
        if isOpen, target != nil {
            profile = nil
            _ = loadCurrentTarget()
        }
    }

    /// Builds a `TrafficFilterChip` for the currently inspected entity to apply in Overview.
    public func makeOverviewFilterChip() -> TrafficFilterChip? {
        guard let target else { return nil }
        if target.entityType == "app" {
            let key = profile?.appKey ?? target.appKey ?? target.appName ?? ""
            let name = profile?.displayName ?? target.appName ?? key
            let appId = profile?.appId ?? target.appId
            guard !key.isEmpty || appId != nil else { return nil }
            return TrafficFilterChip(
                kind: .app,
                mode: .include,
                entityId: appId,
                value: key,
                stableKey: key,
                label: name
            )
        } else {
            let dom = profile?.domain ?? target.domain ?? ""
            guard !dom.isEmpty, dom != "__UNKNOWN__" else { return nil }
            return TrafficFilterChip(
                kind: .domain,
                mode: .include,
                entityId: nil,
                value: dom,
                stableKey: dom,
                label: dom
            )
        }
    }

    /// Jumps from the inspector into Overview with the inspected entity filtered, saving
    /// a one-step `ReturnContextSnapshot` so the user can return to the source page intact.
    public func filterInOverview(
        workspace: WorkspaceStore,
        overviewStore: OverviewStore,
        sessionStore: WindowSessionStore
    ) {
        guard let target, let chip = makeOverviewFilterChip() else { return }

        // Capture current Overview state for clean restoration when returning to source route
        var prevOverview = sessionStore.currentSession() ?? WindowSessionSnapshot()
        overviewStore.persist(into: &prevOverview)
        if target.sourceRoute != .overview {
            workspace.returnContext = ReturnContextSnapshot(
                sourceRoute: target.sourceRoute,
                previousOverviewSession: prevOverview,
                sourceFocusId: target.sourceFocusId
            )
        }

        // Carry source range, protocol, and selected entity chip into Overview
        overviewStore.intent = activeIntent
        overviewStore.zoom = activeZoom
        let scope = TrafficScopeValue.normalize(target.sourceFilter.trafficScope, fallback: .proxy)
        var newFilter = TrafficFilterState(
            scope: scope,
            protocolFilter: target.sourceFilter.protocolFilter,
            chips: []
        )
        newFilter.upsertChip(chip)
        overviewStore.filterState = newFilter
        workspace.closeInspector()
        clear()
        workspace.transition(to: .overview, force: true)
    }

    @discardableResult
    private func loadCurrentTarget() -> Task<Void, Never> {
        guard let currentTarget = target else {
            return Task {}
        }
        isLoading = true
        error = nil

        let intentToUse = activeIntent
        let zoomToUse = activeZoom
        let anchorToUse: Int64? = use24hMode ? clock.nowUnixSec : (currentTarget.sourceAnchorTs ?? clock.nowUnixSec)
        let req = EntityProfileRequest(
            entityType: currentTarget.entityType,
            appId: currentTarget.appId,
            appKey: currentTarget.appKey,
            appName: currentTarget.appName,
            domain: currentTarget.domain,
            intent: intentToUse,
            zoom: zoomToUse,
            anchorTs: anchorToUse,
            filter: currentTarget.sourceFilter
        )

        let fp = "\(currentTarget.stableKey)|\(use24hMode)|\(intentToUse)|\(String(describing: zoomToUse))"
        let token = channels.begin(
            channel: "entity_profile",
            windowGeneration: windowGeneration,
            pageActivationSeq: 1,
            privacyGeneration: privacyGeneration,
            fingerprint: fp
        )

        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let resp = try await svc.getEntityProfile(req)
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: 1,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isOpen
                ), self.target?.stableKey == currentTarget.stableKey else {
                    return
                }
                self.profile = resp
                self.error = nil
                self.isLoading = false
            } catch {
                guard self.channels.isValid(
                    token,
                    windowGeneration: self.windowGeneration,
                    pageActivationSeq: 1,
                    privacyGeneration: self.privacyGeneration,
                    isVisible: self.isOpen
                ), self.target?.stableKey == currentTarget.stableKey else {
                    return
                }
                self.error = error.localizedDescription
                self.isLoading = false
            }
            self.channels.markCompleted(token)
        }
        channels.attach(task: task, to: token)
        return task
    }
}
