import Foundation
import PicoCoreKit

/// Deterministic, controllable test double for `PicoTrafficService` supporting
/// arbitrary out-of-order response resolution, call recording, and stream injection.
public final class MockPicoTrafficService: PicoTrafficService, @unchecked Sendable {
    private let lock = NSLock()
    private var nextSubId: UInt64 = 100

    public var unsubscribedIds: [UInt64] = []
    public var closeConnectionsCalls: [CloseConnectionsParams] = []
    public var overviewCalls: [OverviewSnapshotParams] = []
    public var historyOverviewCalls: [HistoryOverviewRequest] = []
    public var dimensionPageCalls: [HistoryDimensionPageRequest] = []
    public var bucketInspectCalls: [BucketInspectRequest] = []
    public var validateRangeCalls: [ValidateCustomRangeParams] = []
    public var domainChildrenCalls: [DomainChildrenParams] = []
    public var appProcessesCalls: [AppProcessesParams] = []
    public var quickSearchCalls: [QuickSearchParams] = []
    public var entityProfileCalls: [EntityProfileRequest] = []
    public var auditCalls: [RoutingAuditRequest] = []
    public var auditDetailCalls: [RoutingAuditDetailParams] = []
    public var detachLogViewCalls: [UInt64] = []
    public var controlLogCalls: [(LogCursor, LogAction)] = []
    public var nextLogBatchCalls: [LogCursor] = []
    public var connSubQueries: [ConnViewQuery] = []

    public var onSubscribeWave: (@Sendable (Bool, UInt64) async throws -> AsyncStream<WaveStreamEvent>)?
    public var onSubscribeConns: (@Sendable (ConnViewQuery, UInt64) async throws -> AsyncStream<ConnectionsStreamEvent>)?
    public var onOverviewSnapshot: (@Sendable (OverviewSnapshotParams) async throws -> OverviewSnapshot)?
    public var onHistoryOverview: (@Sendable (HistoryOverviewRequest) async throws -> HistoryOverviewSnapshot)?
    public var onHistoryDimensionPage: (@Sendable (HistoryDimensionPageRequest) async throws -> RankedDimensionPage)?
    public var onInspectBucket: (@Sendable (BucketInspectRequest) async throws -> BucketInspectionDto)?
    public var onValidateCustomRange: (@Sendable (ValidateCustomRangeParams) async throws -> LocalTimeValidation)?
    public var onDomainChildren: (@Sendable (DomainChildrenParams) async throws -> [RankItem])?
    public var onAppProcesses: (@Sendable (AppProcessesParams) async throws -> [RankItem])?
    public var onQuickSearch: (@Sendable (QuickSearchParams) async throws -> [QuickSearchItemDto])?
    public var onListSavedViews: (@Sendable () async throws -> [SavedViewDto])?
    public var onSaveSavedView: (@Sendable (SavedViewDto) async throws -> SavedViewDto)?
    public var onDeleteSavedView: (@Sendable (String) async throws -> Bool)?
    public var onResolveSavedViewChips: (@Sendable ([SavedFilterChip]) async throws -> ResolvedSavedViewChipsDto)?
    public var onEntityProfile: (@Sendable (EntityProfileRequest) async throws -> EntityProfileResponse)?
    public var onRoutingAudit: (@Sendable (RoutingAuditRequest) async throws -> RoutingAuditResponse)?
    public var onRoutingAuditDetail: (@Sendable (RoutingAuditDetailParams) async throws -> AuditDetailResponse)?
    public var onCloseConnections: (@Sendable (CloseConnectionsParams) async throws -> UInt32)?
    public var onOpenLogView: (@Sendable () async throws -> LogBatch?)?
    public var onDetachLogView: (@Sendable (UInt64) async throws -> Void)?
    public var onControlLogs: (@Sendable (LogCursor, LogAction) async throws -> LogBatch?)?
    public var onNextLogBatch: (@Sendable (LogCursor) async throws -> LogBatch?)?
    public var onProxiesSnapshot: (@Sendable () async throws -> JSONValue)?

    public init() {}

    public func subscribeRealtimeWave(includeHistory: Bool) async throws -> WaveSubscription {
        let subId: UInt64 = lock.withLock {
            let id = nextSubId
            nextSubId += 1
            return id
        }
        if let handler = onSubscribeWave {
            let stream = try await handler(includeHistory, subId)
            return WaveSubscription(subId: subId, stream: stream)
        }
        return WaveSubscription(subId: subId, stream: AsyncStream { $0.finish() })
    }

    public func subscribeConnectionsView(query: ConnViewQuery) async throws -> ConnectionsSubscription {
        let subId: UInt64 = lock.withLock {
            connSubQueries.append(query)
            let id = nextSubId
            nextSubId += 1
            return id
        }
        if let handler = onSubscribeConns {
            let stream = try await handler(query, subId)
            return ConnectionsSubscription(subId: subId, stream: stream)
        }
        return ConnectionsSubscription(subId: subId, stream: AsyncStream { $0.finish() })
    }

    @discardableResult
    public func unsubscribeStream(subId: UInt64) async -> Bool {
        lock.withLock { unsubscribedIds.append(subId) }
        return true
    }

    public func getOverviewSnapshot(_ params: OverviewSnapshotParams) async throws -> OverviewSnapshot {
        lock.withLock { overviewCalls.append(params) }
        guard let handler = onOverviewSnapshot else {
            throw PicoFFIError.runtime(code: "unmocked_overview")
        }
        return try await handler(params)
    }

    public func getHistoryOverview(_ request: HistoryOverviewRequest) async throws -> HistoryOverviewSnapshot {
        lock.withLock { historyOverviewCalls.append(request) }
        guard let handler = onHistoryOverview else {
            throw PicoFFIError.runtime(code: "unmocked_history_overview")
        }
        return try await handler(request)
    }

    public func getHistoryDimensionPage(_ request: HistoryDimensionPageRequest) async throws -> RankedDimensionPage {
        lock.withLock { dimensionPageCalls.append(request) }
        guard let handler = onHistoryDimensionPage else {
            return .empty
        }
        return try await handler(request)
    }

    public func inspectTimeBucket(_ request: BucketInspectRequest) async throws -> BucketInspectionDto {
        lock.withLock { bucketInspectCalls.append(request) }
        guard let handler = onInspectBucket else {
            throw PicoFFIError.runtime(code: "unmocked_inspect")
        }
        return try await handler(request)
    }

    public func validateCustomRange(_ params: ValidateCustomRangeParams) async throws -> LocalTimeValidation {
        lock.withLock { validateRangeCalls.append(params) }
        guard let handler = onValidateCustomRange else {
            return LocalTimeValidation(ok: true, startTs: 1_700_000_000, endTs: 1_700_003_600)
        }
        return try await handler(params)
    }

    public func getDomainChildren(_ params: DomainChildrenParams) async throws -> [RankItem] {
        lock.withLock { domainChildrenCalls.append(params) }
        return try await onDomainChildren?(params) ?? []
    }

    public func getAppProcesses(_ params: AppProcessesParams) async throws -> [RankItem] {
        lock.withLock { appProcessesCalls.append(params) }
        return try await onAppProcesses?(params) ?? []
    }

    public func quickSearchEntities(_ params: QuickSearchParams) async throws -> [QuickSearchItemDto] {
        lock.withLock { quickSearchCalls.append(params) }
        return try await onQuickSearch?(params) ?? []
    }

    public func listSavedViews() async throws -> [SavedViewDto] {
        try await onListSavedViews?() ?? []
    }

    public func saveSavedView(_ view: SavedViewDto) async throws -> SavedViewDto {
        try await onSaveSavedView?(view) ?? view
    }

    public func deleteSavedView(id: String) async throws -> Bool {
        try await onDeleteSavedView?(id) ?? true
    }

    public func resolveSavedViewChips(_ chips: [SavedFilterChip]) async throws -> ResolvedSavedViewChipsDto {
        try await onResolveSavedViewChips?(chips) ?? ResolvedSavedViewChipsDto(resolved: [], expired: [])
    }

    public func getEntityProfile(_ request: EntityProfileRequest) async throws -> EntityProfileResponse {
        lock.withLock { entityProfileCalls.append(request) }
        guard let handler = onEntityProfile else {
            throw PicoFFIError.runtime(code: "unmocked_entity_profile")
        }
        return try await handler(request)
    }

    public func getRoutingAudit(_ request: RoutingAuditRequest) async throws -> RoutingAuditResponse {
        lock.withLock { auditCalls.append(request) }
        guard let handler = onRoutingAudit else {
            throw PicoFFIError.runtime(code: "unmocked_audit")
        }
        return try await handler(request)
    }

    public func getRoutingAuditDetail(_ params: RoutingAuditDetailParams) async throws -> AuditDetailResponse {
        lock.withLock { auditDetailCalls.append(params) }
        return try await onRoutingAuditDetail?(params) ?? AuditDetailResponse()
    }

    public func closeConnections(_ params: CloseConnectionsParams) async throws -> UInt32 {
        lock.withLock { closeConnectionsCalls.append(params) }
        return try await onCloseConnections?(params) ?? UInt32(params.ids?.count ?? 0)
    }

    public func openLogView() async throws -> LogBatch? {
        try await onOpenLogView?()
    }

    public func detachLogView(view: UInt64) async throws {
        lock.withLock { detachLogViewCalls.append(view) }
        try await onDetachLogView?(view)
    }

    public func controlLogs(cursor: LogCursor, action: LogAction) async throws -> LogBatch? {
        lock.withLock { controlLogCalls.append((cursor, action)) }
        return try await onControlLogs?(cursor, action)
    }

    public func nextLogBatch(cursor: LogCursor) async throws -> LogBatch? {
        lock.withLock { nextLogBatchCalls.append(cursor) }
        return try await onNextLogBatch?(cursor)
    }

    public func getProxiesSnapshot() async throws -> JSONValue {
        try await onProxiesSnapshot?() ?? .object([:])
    }
}
