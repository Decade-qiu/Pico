import Foundation
import XCTest
@testable import PicoCoreKit

/// T09: ConnectionsStore stream states (waiting/empty/snapshot/ended), out-of-order query cancellation,
/// slow-consumer full replacement, pause one-shot fetch-then-unsubscribe, and strict disconnect safety
/// (non-nil, non-empty, exact deduplicated frozen ID set, 3s expiry, context cancellation, closed read-only,
/// and `.stale` generation refresh without auto-replay).
final class ConnectionsStoreTests: XCTestCase {
    private static func makeConn(
        id: String,
        startTs: Int64 = 1_700_000_000,
        target: String = "api.example.test:443",
        downRate: UInt64 = 1_024,
        closedTs: Int64? = nil
    ) -> LiveConnItem {
        LiveConnItem(
            id: id,
            appName: "Safari",
            rawProcess: "Safari",
            iconCache: nil,
            target: target,
            rule: "DOMAIN-SUFFIX,example.test",
            exitNode: "HK-01",
            chain: "Proxy > HK-01",
            isProxy: true,
            protocolName: "tcp",
            startTs: startTs,
            upRate: 128,
            downRate: downRate,
            upBytes: 500,
            downBytes: 4_000,
            closedTs: closedTs
        )
    }

    @MainActor
    func testWaitingEmptyOutOfOrderAndPauseOneShotBehavior() async throws {
        let mock = MockPicoTrafficService()
        final class StreamBox: @unchecked Sendable {
            var conts: [UInt64: AsyncStream<ConnectionsStreamEvent>.Continuation] = [:]
        }
        let box = StreamBox()
        mock.onSubscribeConns = { _, subId in
            AsyncStream { cont in
                box.conts[subId] = cont
            }
        }

        let clock = FixedPicoClock(unixSec: 1_700_000_000)
        let store = ConnectionsStore(service: mock, clock: clock)
        store.activate(coreGeneration: 1)
        try await Task.sleep(nanoseconds: 35_000_000)

        let firstSubId = try XCTUnwrap(store.activeStreamId)
        XCTAssertEqual(store.streamState, .waiting)

        // Emit waiting -> stays waiting (not mistaken for empty snapshot)
        box.conts[firstSubId]?.yield(.waiting)
        try await Task.sleep(nanoseconds: 25_000_000)
        XCTAssertEqual(store.streamState, .waiting)

        // Emit empty snapshot -> distinguishes active empty list from waiting
        box.conts[firstSubId]?.yield(.snapshot([]))
        try await Task.sleep(nanoseconds: 25_000_000)
        XCTAssertEqual(store.streamState, .active)
        XCTAssertTrue(store.rows.isEmpty)

        // Emit full replacement snapshot (slow consumer never accumulates)
        box.conts[firstSubId]?.yield(.snapshot([Self.makeConn(id: "c1"), Self.makeConn(id: "c2")]))
        try await Task.sleep(nanoseconds: 25_000_000)
        XCTAssertEqual(store.rows.map(\.item.id), ["c1", "c2"])

        // Switch query -> unsubscribes firstSubId; late snapshot from firstSubId MUST NOT overwrite new table
        store.setProtocol("udp")
        try await Task.sleep(nanoseconds: 35_000_000)
        let secondSubId = try XCTUnwrap(store.activeStreamId)
        XCTAssertNotEqual(secondSubId, firstSubId)
        XCTAssertTrue(mock.unsubscribedIds.contains(firstSubId))

        box.conts[secondSubId]?.yield(.snapshot([Self.makeConn(id: "udp-1")]))
        box.conts[firstSubId]?.yield(.snapshot([Self.makeConn(id: "stale-tcp-99")]))
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(store.rows.map(\.item.id), ["udp-1"])

        // Pause keeps current rows AND unsubscribes
        store.setPaused(true)
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertNil(store.activeStreamId)
        XCTAssertTrue(mock.unsubscribedIds.contains(secondSubId))
        XCTAssertEqual(store.rows.map(\.item.id), ["udp-1"])

        // Changing filter while paused performs ONE-SHOT snapshot then immediately unsubscribes
        store.setOnlyProxy(true)
        try await Task.sleep(nanoseconds: 35_000_000)
        let oneShotSubId = try XCTUnwrap(store.activeStreamId)
        box.conts[oneShotSubId]?.yield(.snapshot([Self.makeConn(id: "paused-fresh-1")]))
        try await Task.sleep(nanoseconds: 35_000_000)
        XCTAssertEqual(store.rows.map(\.item.id), ["paused-fresh-1"])
        XCTAssertNil(store.activeStreamId, "Paused one-shot must unsubscribe immediately after first snapshot")
        XCTAssertTrue(mock.unsubscribedIds.contains(oneShotSubId))

        store.deactivate()
    }

    @MainActor
    func testDisconnectSafetyFrozenIdsExpiryClosedReadOnlyAndStaleGeneration() async throws {
        let mock = MockPicoTrafficService()
        final class StreamBox: @unchecked Sendable {
            var latestCont: AsyncStream<ConnectionsStreamEvent>.Continuation?
        }
        let box = StreamBox()
        mock.onSubscribeConns = { _, _ in
            AsyncStream { cont in box.latestCont = cont }
        }
        mock.onCloseConnections = { params in
            // Hard invariant check inside recorder: NEVER nil, NEVER empty!
            XCTAssertNotNil(params.ids)
            XCTAssertFalse(params.ids?.isEmpty ?? true)
            return UInt32(params.ids?.count ?? 0)
        }

        let clock = FixedPicoClock(unixSec: 1_700_000_000)
        let store = ConnectionsStore(service: mock, clock: clock)
        store.activate(coreGeneration: 7)
        try await Task.sleep(nanoseconds: 30_000_000)

        let c1 = Self.makeConn(id: "c1", startTs: 100)
        let c2 = Self.makeConn(id: "c2", startTs: 101)
        box.latestCont?.yield(.snapshot([c1, c2]))
        try await Task.sleep(nanoseconds: 30_000_000)

        // Prepare batch confirmation for current filtered results -> freezes ["c1", "c2"]
        let pending = try XCTUnwrap(store.prepareFilteredResultsBatchDisconnect())
        XCTAssertEqual(pending.ids, ["c1", "c2"])
        XCTAssertEqual(pending.coreGeneration, 7)

        // New connection c3 arrives BEFORE confirmation -> MUST NOT enter frozen ID set!
        let c3 = Self.makeConn(id: "c3", startTs: 102)
        box.latestCont?.yield(.snapshot([c1, c2, c3]))
        try await Task.sleep(nanoseconds: 25_000_000)

        // Confirm within 3s -> closes ONLY exact frozen ["c1", "c2"] (never c3, never nil!)
        let closeTask = store.confirmPendingDisconnect()
        await closeTask?.value
        XCTAssertEqual(mock.closeConnectionsCalls.count, 1)
        XCTAssertEqual(mock.closeConnectionsCalls[0].ids, ["c1", "c2"])
        XCTAssertEqual(mock.closeConnectionsCalls[0].generation, 7)

        // 3-second expiry: advancing clock past 3s -> confirm makes ZERO calls!
        _ = store.prepareFilteredResultsBatchDisconnect()
        clock.advance(by: 4)
        let expiredTask = store.confirmPendingDisconnect()
        XCTAssertNil(expiredTask)
        XCTAssertEqual(mock.closeConnectionsCalls.count, 1)

        // Core generation change cancels confirmation
        _ = store.prepareFilteredResultsBatchDisconnect()
        XCTAssertNotNil(store.pendingConfirmation)
        store.updateCoreGeneration(8)
        XCTAssertNil(store.pendingConfirmation)

        // Closed tab is strictly read-only -> zero closeConnections calls!
        store.setTab("closed")
        try await Task.sleep(nanoseconds: 30_000_000)
        box.latestCont?.yield(.snapshot([Self.makeConn(id: "closed-1", closedTs: 1_700_000_050)]))
        try await Task.sleep(nanoseconds: 25_000_000)
        XCTAssertNil(store.prepareFilteredResultsBatchDisconnect())
        XCTAssertNil(store.requestSingleDisconnect(row: store.rows[0]))
        XCTAssertEqual(mock.closeConnectionsCalls.count, 1)

        // Switch back to active and test `.stale` error -> refreshes & clears selection without auto-replay!
        store.setTab("active")
        try await Task.sleep(nanoseconds: 30_000_000)
        box.latestCont?.yield(.snapshot([c3]))
        try await Task.sleep(nanoseconds: 25_000_000)
        var staleCallbackFired = false
        store.onStaleCoreGeneration = { staleCallbackFired = true }
        mock.onCloseConnections = { _ in throw PicoFFIError.stale }

        store.selectedRowIds = Set(store.rows.map(\.id))
        let staleTask = store.requestSingleDisconnect(row: store.rows[0])
        await staleTask?.value
        XCTAssertTrue(staleCallbackFired)
        XCTAssertTrue(store.selectedRowIds.isEmpty)
        XCTAssertEqual(store.disconnectFeedback?.isStale, true)
        // Must NOT auto-replay: count incremented by exactly 1
        XCTAssertEqual(mock.closeConnectionsCalls.count, 2)

        store.deactivate()
    }
}
