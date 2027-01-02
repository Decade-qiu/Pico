import Foundation

/// Injectable clock for deterministic time-window queries, debouncing, and tests.
public protocol PicoClock: Sendable {
    var nowUnixSec: Int64 { get }
    var nowDate: Date { get }
}

public struct SystemPicoClock: PicoClock {
    public init() {}

    public var nowUnixSec: Int64 {
        Int64(Date().timeIntervalSince1970)
    }

    public var nowDate: Date {
        Date()
    }
}

public final class FixedPicoClock: PicoClock, @unchecked Sendable {
    private let lock = NSLock()
    private var unixSec: Int64

    public init(unixSec: Int64) {
        self.unixSec = unixSec
    }

    public var nowUnixSec: Int64 {
        lock.lock()
        defer { lock.unlock() }
        return unixSec
    }

    public var nowDate: Date {
        Date(timeIntervalSince1970: TimeInterval(nowUnixSec))
    }

    public func set(unixSec: Int64) {
        lock.lock()
        self.unixSec = unixSec
        lock.unlock()
    }

    public func advance(by seconds: Int64) {
        lock.lock()
        self.unixSec += seconds
        lock.unlock()
    }
}

/// Abstract service protocol consumed by Phase 2 & 3 stores so real `PicoCoreClient` and
/// deterministic out-of-order test doubles share the exact same typed contract.
public protocol PicoTrafficService: Sendable {
    func subscribeRealtimeWave(includeHistory: Bool) async throws -> WaveSubscription
    func subscribeConnectionsView(query: ConnViewQuery) async throws -> ConnectionsSubscription
    @discardableResult
    func unsubscribeStream(subId: UInt64) async -> Bool

    func getOverviewSnapshot(_ params: OverviewSnapshotParams) async throws -> OverviewSnapshot
    func getHistoryOverview(_ request: HistoryOverviewRequest) async throws -> HistoryOverviewSnapshot
    func getHistoryDimensionPage(_ request: HistoryDimensionPageRequest) async throws -> RankedDimensionPage
    func inspectTimeBucket(_ request: BucketInspectRequest) async throws -> BucketInspectionDto
    func validateCustomRange(_ params: ValidateCustomRangeParams) async throws -> LocalTimeValidation
    func getDomainChildren(_ params: DomainChildrenParams) async throws -> [RankItem]
    func getAppProcesses(_ params: AppProcessesParams) async throws -> [RankItem]

    func quickSearchEntities(_ params: QuickSearchParams) async throws -> [QuickSearchItemDto]
    func listSavedViews() async throws -> [SavedViewDto]
    func saveSavedView(_ view: SavedViewDto) async throws -> SavedViewDto
    func deleteSavedView(id: String) async throws -> Bool
    func resolveSavedViewChips(_ chips: [SavedFilterChip]) async throws -> ResolvedSavedViewChipsDto

    func getEntityProfile(_ request: EntityProfileRequest) async throws -> EntityProfileResponse
    func getRoutingAudit(_ request: RoutingAuditRequest) async throws -> RoutingAuditResponse
    func getRoutingAuditDetail(_ params: RoutingAuditDetailParams) async throws -> AuditDetailResponse

    func closeConnections(_ params: CloseConnectionsParams) async throws -> UInt32

    func openLogView() async throws -> LogBatch?
    func detachLogView(view: UInt64) async throws
    func controlLogs(cursor: LogCursor, action: LogAction) async throws -> LogBatch?
    func nextLogBatch(cursor: LogCursor) async throws -> LogBatch?

    func getProxiesSnapshot() async throws -> JSONValue
}

extension PicoCoreClient: PicoTrafficService {}
