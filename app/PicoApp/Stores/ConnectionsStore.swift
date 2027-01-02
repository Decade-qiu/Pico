import Foundation
import Observation

/// Stable table row wrapping `LiveConnItem` with composite identity `(id, startTs, closedTs)`
/// so Mihomo connection-ID reuse or active->closed transitions never collide in `NativeDataTable`.
public struct ConnectionTableRow: Identifiable, Equatable, Sendable {
    public let id: String
    public let item: LiveConnItem

    public init(item: LiveConnItem) {
        self.id = "\(item.id)#\(item.startTs)#\(item.closedTs ?? 0)"
        self.item = item
    }
}

public enum ConnectionsStreamState: Sendable, Equatable {
    case idle
    case waiting
    case active
    case ended(reason: String)
}

public enum DisconnectScope: Sendable, Equatable {
    case single(targetLabel: String)
    case selected(count: Int)
    case filteredResults(count: Int)
}

/// Frozen, deduplicated disconnect confirmation expiring after 3 seconds.
/// Strictly binds to frozen IDs, queryVersion, and CoreStatus.generation so newly arriving
/// connections or stale contexts can NEVER be disconnected.
public struct PendingDisconnectConfirmation: Sendable, Equatable {
    public let scope: DisconnectScope
    public let ids: [String]
    public let frozenRowIds: Set<String>
    public let queryVersion: UInt64
    public let coreGeneration: UInt64
    public let createdAtSec: Int64
    public let expiresAtSec: Int64

    public init(
        scope: DisconnectScope,
        ids: [String],
        frozenRowIds: Set<String>,
        queryVersion: UInt64,
        coreGeneration: UInt64,
        createdAtSec: Int64,
        expiresAtSec: Int64
    ) {
        self.scope = scope
        self.ids = ids
        self.frozenRowIds = frozenRowIds
        self.queryVersion = queryVersion
        self.coreGeneration = coreGeneration
        self.createdAtSec = createdAtSec
        self.expiresAtSec = expiresAtSec
    }
}

public struct DisconnectFeedback: Sendable, Equatable {
    public let closedCount: UInt32
    public let requestedCount: Int
    public let isStale: Bool
    public let errorMessage: String?
}

/// `@MainActor @Observable` Connections page store implementing:
/// - Single bounded connection stream per active query (default 300 rows, max 1,000, closed ring 300)
/// - 180 ms debounced search (immediate on clear), full-snapshot replacement (no accumulation)
/// - Distinct `.waiting` vs `.snapshot([])` vs `.ended` states
/// - Pause keeping current rows & unsubscribing (with one-shot fetch-then-unsubscribe when paused empty or filter changed)
/// - Safe disconnect strictly for live active rows with frozen deduplicated non-empty `[String]` IDs,
///   3-second confirmation expiry, context re-verification, non-interruptible write guard, and `.stale` recovery.
@MainActor
@Observable
public final class ConnectionsStore {
    public static let defaultLimit: Int = 300
    public static let maxLimit: Int = 1_000
    public static let searchDebounceNs: UInt64 = 180_000_000
    public static let confirmDurationSec: Int64 = 3

    // Controls (persisted in WindowSessionSnapshot allowlist)
    public var tab: String = "active" // "active" | "closed"
    public var onlyProxy: Bool = false
    public var protocolFilter: String? = nil // nil | "tcp" | "udp"
    public var search: String = ""
    public var sortBy: String = "rate" // "rate" | "total" | "time"
    public var desc: Bool = true
    public var limit: Int = defaultLimit
    public var isPaused: Bool = false

    // Live data & stream state
    public private(set) var rows: [ConnectionTableRow] = []
    public private(set) var streamState: ConnectionsStreamState = .idle
    public var selectedRowIds: Set<String> = []
    public private(set) var queryVersion: UInt64 = 1
    public private(set) var currentCoreGeneration: UInt64 = 0

    // Safe disconnect confirmation & feedback (excluded from WindowSessionSnapshot)
    public private(set) var pendingConfirmation: PendingDisconnectConfirmation?
    public private(set) var isClosingConnections: Bool = false
    public private(set) var disconnectFeedback: DisconnectFeedback?

    // Stream tracking hooks for WindowCoordinator
    @ObservationIgnored public var onTrackStream: ((UInt64) -> Bool)?
    @ObservationIgnored public var onUntrackStream: ((UInt64) -> Void)?
    @ObservationIgnored public var onStaleCoreGeneration: (() -> Void)?

    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private let clock: any PicoClock
    @ObservationIgnored private var streamTask: Task<Void, Never>?
    @ObservationIgnored private var searchDebounceTask: Task<Void, Never>?
    @ObservationIgnored private var confirmExpiryTask: Task<Void, Never>?
    @ObservationIgnored private var activeSubId: UInt64?
    @ObservationIgnored private var streamSeq: UInt64 = 0
    @ObservationIgnored private var isVisible: Bool = false

    public init(service: any PicoTrafficService, clock: any PicoClock = SystemPicoClock()) {
        self.service = service
        self.clock = clock
    }

    public var isActiveTab: Bool {
        tab == "active"
    }

    public var isPossiblyTruncated: Bool {
        rows.count >= limit || (tab == "closed" && rows.count >= 300)
    }

    public var canDisconnectNow: Bool {
        isActiveTab && !isPaused && !isClosingConnections
    }

    public var activeStreamId: UInt64? { activeSubId }

    public var currentQuery: ConnViewQuery {
        ConnViewQuery(
            tab: tab,
            onlyProxy: onlyProxy,
            protocolFilter: protocolFilter,
            search: search.trimmingCharacters(in: .whitespacesAndNewlines),
            sortBy: sortBy,
            desc: desc,
            limit: min(max(limit, 1), Self.maxLimit)
        )
    }

    // MARK: - Session Persistence

    public func restore(from session: WindowSessionSnapshot) {
        tab = (session.connectionsTab == "closed") ? "closed" : "active"
        search = session.connectionsSearch
        protocolFilter = session.connectionsProtocol
        onlyProxy = session.connectionsOnlyProxy
        sortBy = WindowSessionSnapshot.validConnSorts.contains(session.connectionsSort) ? session.connectionsSort : "rate"
        desc = session.connectionsSortDesc
        isPaused = session.connectionsPaused
    }

    public func persist(into session: inout WindowSessionSnapshot) {
        session.connectionsTab = tab
        session.connectionsSearch = search
        session.connectionsProtocol = protocolFilter
        session.connectionsOnlyProxy = onlyProxy
        session.connectionsSort = sortBy
        session.connectionsSortDesc = desc
        session.connectionsPaused = isPaused
    }

    // MARK: - Lifecycle

    public func updateCoreGeneration(_ generation: UInt64) {
        if currentCoreGeneration != generation {
            currentCoreGeneration = generation
            cancelPendingConfirmation()
        }
    }

    public func activate(coreGeneration: UInt64) {
        currentCoreGeneration = coreGeneration
        isVisible = true
        disconnectFeedback = nil
        if isPaused {
            if rows.isEmpty {
                startSubscription(oneShot: true)
            }
        } else {
            startSubscription(oneShot: false)
        }
    }

    public func deactivate() {
        isVisible = false
        searchDebounceTask?.cancel()
        searchDebounceTask = nil
        cancelPendingConfirmation()
        stopSubscription()
    }

    public func handlePrivacyChanged(enabled: Bool) {
        cancelPendingConfirmation()
        searchDebounceTask?.cancel()
        searchDebounceTask = nil
        if enabled {
            search = ""
        }
        if isVisible {
            rebuildQueryAndRefresh()
        }
    }

    // MARK: - Controls

    public func setTab(_ nextTab: String) {
        let normalized = (nextTab == "closed") ? "closed" : "active"
        guard tab != normalized else { return }
        tab = normalized
        selectedRowIds.removeAll()
        rebuildQueryAndRefresh()
    }

    public func setOnlyProxy(_ value: Bool) {
        guard onlyProxy != value else { return }
        onlyProxy = value
        rebuildQueryAndRefresh()
    }

    public func setProtocol(_ proto: String?) {
        let norm = (proto == "tcp" || proto == "udp") ? proto : nil
        guard protocolFilter != norm else { return }
        protocolFilter = norm
        rebuildQueryAndRefresh()
    }

    public func setSort(by key: String, descending: Bool) {
        let validKey = WindowSessionSnapshot.validConnSorts.contains(key) ? key : "rate"
        guard sortBy != validKey || desc != descending else { return }
        sortBy = validKey
        desc = descending
        rebuildQueryAndRefresh()
    }

    public func setLimit(_ newLimit: Int) {
        let clamped = min(max(newLimit, 50), Self.maxLimit)
        guard limit != clamped else { return }
        limit = clamped
        rebuildQueryAndRefresh()
    }

    public func updateSearch(_ text: String, immediate: Bool = false) {
        search = String(text.prefix(256))
        searchDebounceTask?.cancel()
        searchDebounceTask = nil
        cancelPendingConfirmation()

        let trimmed = search.trimmingCharacters(in: .whitespacesAndNewlines)
        if immediate || trimmed.isEmpty {
            rebuildQueryAndRefresh()
            return
        }
        searchDebounceTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: Self.searchDebounceNs)
            guard let self, !Task.isCancelled, self.isVisible else { return }
            self.rebuildQueryAndRefresh()
        }
    }

    /// Pauses or resumes the connections view ONLY (never calls core global `setPaused`).
    public func setPaused(_ paused: Bool) {
        guard isPaused != paused else { return }
        isPaused = paused
        cancelPendingConfirmation()
        if paused {
            stopSubscription()
        } else if isVisible {
            startSubscription(oneShot: false)
        }
    }

    private func rebuildQueryAndRefresh() {
        queryVersion &+= 1
        cancelPendingConfirmation()
        guard isVisible else { return }
        if isPaused {
            // While paused, changing filter fetches exactly ONE snapshot and unsubscribes immediately
            startSubscription(oneShot: true)
        } else {
            startSubscription(oneShot: false)
        }
    }

    // MARK: - Stream Subscription Management

    public func stopSubscription() {
        streamSeq &+= 1
        streamTask?.cancel()
        streamTask = nil
        if let subId = activeSubId {
            activeSubId = nil
            onUntrackStream?(subId)
            let svc = service
            Task { _ = await svc.unsubscribeStream(subId: subId) }
        }
        if !isPaused && !isVisible {
            streamState = .idle
        }
    }

    private func startSubscription(oneShot: Bool) {
        stopSubscription()
        guard isVisible else { return }

        streamSeq &+= 1
        let mySeq = streamSeq
        let myQuery = currentQuery
        let svc = service
        if rows.isEmpty {
            streamState = .waiting
        }

        streamTask = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let sub = try await svc.subscribeConnectionsView(query: myQuery)
                // If cancelled or superseded during async subscribe, immediately unsubscribe leaked subId!
                guard !Task.isCancelled, self.isVisible, self.streamSeq == mySeq else {
                    _ = await svc.unsubscribeStream(subId: sub.subId)
                    return
                }
                if let track = self.onTrackStream, !track(sub.subId) {
                    _ = await svc.unsubscribeStream(subId: sub.subId)
                    return
                }
                self.activeSubId = sub.subId

                for await event in sub.stream {
                    guard !Task.isCancelled, self.isVisible, self.streamSeq == mySeq else { break }
                    switch event {
                    case .waiting:
                        self.streamState = .waiting
                    case .snapshot(let items):
                        self.applySnapshot(items)
                        self.streamState = .active
                        if oneShot {
                            self.stopSubscription()
                            return
                        }
                    case .ended(_, let reason):
                        self.streamState = .ended(reason: reason)
                        self.cancelPendingConfirmation()
                    }
                }
            } catch {
                guard !Task.isCancelled, self.isVisible, self.streamSeq == mySeq else { return }
                self.streamState = .ended(reason: error.localizedDescription)
                self.cancelPendingConfirmation()
            }

            if self.streamSeq == mySeq, let subId = self.activeSubId {
                self.activeSubId = nil
                self.onUntrackStream?(subId)
                _ = await svc.unsubscribeStream(subId: subId)
            }
        }
    }

    private func applySnapshot(_ items: [LiveConnItem]) {
        let nextRows = items.map(ConnectionTableRow.init)
        rows = nextRows
        let liveSet = Set(nextRows.map(\.id))
        selectedRowIds = selectedRowIds.intersection(liveSet)

        // Cancel pending confirmation if ALL frozen targets vanished from live snapshot
        if let pending = pendingConfirmation {
            let surviving = pending.frozenRowIds.intersection(liveSet)
            if surviving.isEmpty {
                cancelPendingConfirmation()
            }
        }
    }

    // MARK: - Safe Disconnect Flow (Strictly Non-Empty Frozen IDs, Never `ids: nil`)

    public func cancelPendingConfirmation() {
        confirmExpiryTask?.cancel()
        confirmExpiryTask = nil
        pendingConfirmation = nil
    }

    /// Requests single-connection disconnect directly (active live rows only).
    @discardableResult
    public func requestSingleDisconnect(row: ConnectionTableRow) -> Task<Void, Never>? {
        guard canDisconnectNow else { return nil }
        guard rows.contains(where: { $0.id == row.id }) else { return nil }
        let connId = row.item.id.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !connId.isEmpty else { return nil }
        return executeDisconnect(
            ids: [connId],
            expectedQueryVersion: queryVersion,
            expectedGeneration: currentCoreGeneration
        )
    }

    /// Prepares a 3-second batch disconnect confirmation for currently selected active rows.
    @discardableResult
    public func prepareSelectedBatchDisconnect() -> PendingDisconnectConfirmation? {
        guard canDisconnectNow else { return nil }
        let matching = rows.filter { selectedRowIds.contains($0.id) }
        return prepareBatchConfirmation(rows: matching, isFilteredScope: false)
    }

    /// Prepares a 3-second batch disconnect confirmation strictly for currently returned filtered rows.
    @discardableResult
    public func prepareFilteredResultsBatchDisconnect() -> PendingDisconnectConfirmation? {
        guard canDisconnectNow else { return nil }
        return prepareBatchConfirmation(rows: rows, isFilteredScope: true)
    }

    private func prepareBatchConfirmation(
        rows targetRows: [ConnectionTableRow],
        isFilteredScope: Bool
    ) -> PendingDisconnectConfirmation? {
        cancelPendingConfirmation()
        guard canDisconnectNow else { return nil }

        // Deduplicate & preserve order, stripping empty IDs
        var seen = Set<String>()
        var frozenIds: [String] = []
        var frozenRowIds = Set<String>()
        for row in targetRows {
            let cid = row.item.id.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cid.isEmpty else { continue }
            if seen.insert(cid).inserted {
                frozenIds.append(cid)
            }
            frozenRowIds.insert(row.id)
        }
        guard !frozenIds.isEmpty else { return nil }

        let now = clock.nowUnixSec
        let scope: DisconnectScope = isFilteredScope
            ? .filteredResults(count: frozenIds.count)
            : .selected(count: frozenIds.count)
        let confirmation = PendingDisconnectConfirmation(
            scope: scope,
            ids: frozenIds,
            frozenRowIds: frozenRowIds,
            queryVersion: queryVersion,
            coreGeneration: currentCoreGeneration,
            createdAtSec: now,
            expiresAtSec: now + Self.confirmDurationSec
        )
        pendingConfirmation = confirmation
        confirmExpiryTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(Self.confirmDurationSec) * 1_000_000_000)
            guard let self, !Task.isCancelled else { return }
            if self.pendingConfirmation == confirmation {
                self.pendingConfirmation = nil
            }
        }
        return confirmation
    }

    /// Re-verifies full context (live active tab, unpaused, non-expired, matching queryVersion & generation,
    /// non-empty frozen IDs) before executing `closeConnections(ids:)`. NEVER passes `ids: nil`.
    @discardableResult
    public func confirmPendingDisconnect() -> Task<Void, Never>? {
        guard let pending = pendingConfirmation else { return nil }
        cancelPendingConfirmation()

        guard canDisconnectNow else { return nil }
        guard clock.nowUnixSec <= pending.expiresAtSec else { return nil }
        guard pending.queryVersion == queryVersion else { return nil }
        guard pending.coreGeneration == currentCoreGeneration else { return nil }
        guard !pending.ids.isEmpty else { return nil }

        // Ensure at least one frozen target still exists in the current snapshot
        let liveRowSet = Set(rows.map(\.id))
        guard !pending.frozenRowIds.intersection(liveRowSet).isEmpty else { return nil }

        return executeDisconnect(
            ids: pending.ids,
            expectedQueryVersion: pending.queryVersion,
            expectedGeneration: pending.coreGeneration
        )
    }

    @discardableResult
    private func executeDisconnect(
        ids: [String],
        expectedQueryVersion: UInt64,
        expectedGeneration: UInt64
    ) -> Task<Void, Never>? {
        // Hard invariant: NEVER pass nil or empty ID array to closeConnections!
        let cleanIds = Array(NSOrderedSet(array: ids).compactMap { ($0 as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })
        guard !cleanIds.isEmpty, isActiveTab, !isPaused, !isClosingConnections else {
            return nil
        }
        guard expectedQueryVersion == queryVersion, expectedGeneration == currentCoreGeneration else {
            return nil
        }

        isClosingConnections = true
        disconnectFeedback = nil
        let svc = service
        let params = CloseConnectionsParams(generation: expectedGeneration, ids: cleanIds)

        return Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let closed = try await svc.closeConnections(params)
                self.isClosingConnections = false
                self.disconnectFeedback = DisconnectFeedback(
                    closedCount: closed,
                    requestedCount: cleanIds.count,
                    isStale: false,
                    errorMessage: nil
                )
            } catch {
                self.isClosingConnections = false
                if case let ffiErr as PicoFFIError = error, case .stale = ffiErr {
                    self.selectedRowIds.removeAll()
                    self.cancelPendingConfirmation()
                    self.disconnectFeedback = DisconnectFeedback(
                        closedCount: 0,
                        requestedCount: cleanIds.count,
                        isStale: true,
                        errorMessage: "stale_generation"
                    )
                    self.onStaleCoreGeneration?()
                    if self.isVisible && !self.isPaused {
                        self.startSubscription(oneShot: false)
                    }
                } else {
                    self.disconnectFeedback = DisconnectFeedback(
                        closedCount: 0,
                        requestedCount: cleanIds.count,
                        isStale: false,
                        errorMessage: error.localizedDescription
                    )
                }
            }
        }
    }
}
