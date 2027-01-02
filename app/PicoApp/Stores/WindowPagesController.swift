import Foundation
import Observation

/// Window-scoped owner of all Phase 3 traffic analysis page stores (`WaveStore`, `OverviewStore`,
/// `EntityProfileStore`, `RoutingAuditStore`, `ConnectionsStore`, `LogsStore`).
///
/// Created once per `WindowCoordinator` window generation and torn down immediately on close.
/// Binding lifecycle hooks directly on `WorkspaceStore` guarantees identical teardown, stream tracking,
/// wave handoff, and session persistence across BOTH live GUI sessions and headless `XCTest` runs.
@MainActor
public final class WindowPagesController {
    public let waveStore: WaveStore
    public let overviewStore: OverviewStore
    public let entityProfileStore: EntityProfileStore
    public let routingAuditStore: RoutingAuditStore
    public let connectionsStore: ConnectionsStore
    public let logsStore: LogsStore

    private unowned let model: PicoAppModel
    private weak var coordinator: WindowCoordinator?
    private var isTornDown: Bool = false

    public init(
        model: PicoAppModel,
        coordinator: WindowCoordinator,
        service: (any PicoTrafficService)? = nil,
        clock: any PicoClock = SystemPicoClock()
    ) {
        self.model = model
        self.coordinator = coordinator
        let svc: any PicoTrafficService = service ?? model.client

        self.waveStore = WaveStore(service: svc, coordinator: coordinator)
        self.overviewStore = OverviewStore(service: svc, clock: clock)
        self.entityProfileStore = EntityProfileStore(service: svc, clock: clock)
        self.routingAuditStore = RoutingAuditStore(service: svc, clock: clock)
        self.connectionsStore = ConnectionsStore(service: svc, clock: clock)
        self.logsStore = LogsStore(service: svc)

        // Restore allowlisted controls ONLY (never logs, inspector, results, or secrets)
        if let saved = model.sessionStore.currentSession() {
            overviewStore.restore(from: saved)
            routingAuditStore.restore(from: saved)
            connectionsStore.restore(from: saved)
        }
        connectionsStore.updateCoreGeneration(model.coreStatus?.generation ?? 0)
        overviewStore.updateRefreshPreference(model.settings?.overviewRefreshSec ?? 10)

        bindStreamAndLogHooks()
        bindWorkspaceLifecycle()
    }

    private func bindStreamAndLogHooks() {
        connectionsStore.onTrackStream = { [weak coordinator] subId in
            guard let coordinator else { return false }
            return coordinator.trackStreamIfStillActive(
                subId: subId,
                expectedGeneration: coordinator.windowGeneration,
                expectedRoute: .connections
            )
        }
        connectionsStore.onUntrackStream = { [weak coordinator] subId in
            coordinator?.untrackStream(subId: subId)
        }
        connectionsStore.onStaleCoreGeneration = { [weak model] in
            guard let model else { return }
            Task { await model.refreshAll() }
        }
        logsStore.onTrackLogView = { [weak coordinator] viewId in
            coordinator?.trackLogView(viewId: viewId)
        }
        logsStore.onUntrackLogView = { [weak coordinator] _ in
            coordinator?.trackLogView(viewId: nil)
        }
    }

    private func bindWorkspaceLifecycle() {
        let workspace = model.workspaceStore

        workspace.onDismissLockedBucket = { [weak self] in
            guard let self, self.overviewStore.lockedBucketStartTs != nil else { return false }
            self.overviewStore.clearBucketLock()
            return true
        }

        workspace.onRouteDeactivating = { [weak self] leaving in
            self?.handleRouteDeactivating(leaving)
        }

        workspace.onRouteActivated = { [weak self] route, activationSeq in
            self?.handleRouteActivated(route, activationSeq: activationSeq)
        }

        workspace.onLifecycleEvent = { [weak self] event in
            self?.handleLifecycleEvent(event)
        }
    }

    /// Persists ONLY allowlisted controls from all traffic pages into `WindowSessionStore`.
    public func persistControls() {
        model.sessionStore.updateSession { snap in
            overviewStore.persist(into: &snap)
            routingAuditStore.persist(into: &snap)
            connectionsStore.persist(into: &snap)
        }
    }

    /// Opens or updates the shared `EntityProfileInspector`.
    public func syncInspector(with target: EntityInspectorTarget?) {
        guard !isTornDown else { return }
        if let target {
            let isIndependent = (target.sourceRoute != .overview && target.sourceRoute != .audit)
            _ = entityProfileStore.open(
                target,
                windowGeneration: coordinator?.windowGeneration ?? 1,
                privacyGeneration: model.workspaceStore.privacyGeneration,
                default24h: isIndependent
            )
        } else {
            entityProfileStore.clear()
        }
    }

    public func teardown() {
        guard !isTornDown else { return }
        isTornDown = true

        persistControls()
        waveStore.stop()
        overviewStore.deactivate()
        routingAuditStore.deactivate()
        connectionsStore.deactivate()
        logsStore.handleWindowClosed()
        entityProfileStore.clear()

        let workspace = model.workspaceStore
        workspace.onDismissLockedBucket = nil
        workspace.onRouteDeactivating = nil
        workspace.onRouteActivated = nil
        workspace.onLifecycleEvent = nil
    }

    // MARK: - Private Routing & Lifecycle Dispatch

    private func handleRouteDeactivating(_ leaving: PicoRoute) {
        guard !isTornDown else { return }
        persistControls()
        switch leaving {
        case .overview:
            overviewStore.deactivate()
        case .audit:
            routingAuditStore.deactivate()
        case .connections:
            connectionsStore.deactivate()
        case .logs:
            logsStore.deactivate()
        default:
            break
        }
    }

    private func handleRouteActivated(_ route: PicoRoute, activationSeq: UInt64) {
        guard !isTornDown, coordinator?.isWindowVisible == true else { return }
        activateRouteStores(route: route, activationSeq: activationSeq)
    }

    private func activateRouteStores(route: PicoRoute, activationSeq: UInt64) {
        guard !isTornDown, let coordinator, coordinator.isWindowVisible else { return }

        // Single window-scoped WaveStore powers the persistent sidebar live speed card,
        // Connections badge, and Connections realtime wave whenever the window is visible.
        // Stopped immediately on hide/minimize/close (zero leaked subscriptions).
        waveStore.start(includeHistory: true)

        let winGen = coordinator.windowGeneration
        let privGen = model.workspaceStore.privacyGeneration
        let refreshSec = model.settings?.overviewRefreshSec ?? 10

        switch route {
        case .overview:
            overviewStore.activate(
                windowGeneration: winGen,
                pageActivationSeq: activationSeq,
                privacyGeneration: privGen,
                refreshSec: refreshSec
            )
        case .audit:
            routingAuditStore.activate(
                windowGeneration: winGen,
                pageActivationSeq: activationSeq,
                privacyGeneration: privGen
            )
        case .connections:
            connectionsStore.activate(coreGeneration: model.coreStatus?.generation ?? 0)
        case .logs:
            logsStore.activate(privacyMode: model.privacyMode)
        default:
            break
        }
    }

    private func handleLifecycleEvent(_ event: WorkspaceLifecycleEvent) {
        guard !isTornDown else { return }
        switch event {
        case .windowForeground(_, let route):
            activateRouteStores(route: route, activationSeq: model.workspaceStore.pageActivationSeq)
        case .windowBlurred:
            // Visible blurred window keeps active page streams alive (60s process grace only)
            break
        case .windowHidden:
            persistControls()
            waveStore.stop()
            overviewStore.deactivate()
            routingAuditStore.deactivate()
            connectionsStore.deactivate()
            logsStore.deactivate()
            entityProfileStore.clear()
        case .windowClosed:
            teardown()
        case .systemWake(_, let visible):
            guard visible else { return }
            switch model.workspaceStore.activeRoute {
            case .overview:
                overviewStore.manualRefresh()
            case .audit:
                routingAuditStore.manualRefresh()
            default:
                break
            }
        case .routeChanged:
            break
        case .privacyChanged(let enabled, let generation):
            overviewStore.handlePrivacyChanged(enabled: enabled, newGeneration: generation)
            entityProfileStore.handlePrivacyChanged(newGeneration: generation)
            routingAuditStore.handlePrivacyChanged(enabled: enabled, newGeneration: generation)
            connectionsStore.handlePrivacyChanged(enabled: enabled)
            logsStore.handlePrivacyChanged(enabled: enabled)
        case .languageChanged:
            break
        }
    }
}
