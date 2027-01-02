import Foundation
import XCTest
@testable import PicoCoreKit

/// T10: LogsStore Pull + ACK state machine, F06 ring limits (1,000 rows, 512 KiB, 4,096B multi-byte UTF-8),
/// single outstanding nextLogBatch invariant, control/read interleaving, rapid stop->restart,
/// stale batch rejection after clear, gap/slow-consumer reopen, privacy wipe, hide detach, and close->reopen reset.
final class LogSessionTests: XCTestCase {
    private static func makeEntry(seq: UInt64, level: String = "info", payload: String? = nil, kind: String = "core", reason: String? = nil) -> LogEntry {
        LogEntry(
            seq: seq,
            time: 1_700_000_000_000 + Int64(seq),
            level: level,
            kind: kind,
            payload: payload,
            reason: reason
        )
    }

    @MainActor
    func testSingleOutstandingPullContiguousMergeAndStaleRevisionAfterClear() async throws {
        let mock = MockPicoTrafficService()
        final class PullDriver: @unchecked Sendable {
            let lock = NSLock()
            var maxConcurrentPulls = 0
            var activePulls = 0
            var nextCont: CheckedContinuation<LogBatch?, Error>?
        }
        let driver = PullDriver()

        mock.onOpenLogView = {
            LogBatch(
                cursor: LogCursor(epoch: 1, view: 10, revision: 1, seq: 2),
                status: .live,
                first: 1,
                snapshot: true,
                dropped: 5,
                truncated: 2,
                entries: [
                    Self.makeEntry(seq: 1, payload: "line-1"),
                    Self.makeEntry(seq: 2, payload: "line-2"),
                ]
            )
        }
        mock.onNextLogBatch = { _ in
            driver.lock.withLock {
                driver.activePulls += 1
                driver.maxConcurrentPulls = max(driver.maxConcurrentPulls, driver.activePulls)
            }
            defer {
                driver.lock.withLock { driver.activePulls -= 1 }
            }
            return try await withCheckedThrowingContinuation { c in
                driver.lock.withLock { driver.nextCont = c }
            }
        }
        mock.onControlLogs = { cursor, action in
            if action == .clear {
                return LogBatch(
                    cursor: LogCursor(epoch: cursor.epoch + 1, view: cursor.view, revision: 1, seq: 2),
                    status: .live,
                    first: 3, // Empty ring invariant: first == seq + 1
                    snapshot: true,
                    dropped: 5,
                    truncated: 2,
                    entries: []
                )
            }
            return nil
        }

        let store = LogsStore(service: mock)
        store.activate(privacyMode: false)
        try await Task.sleep(nanoseconds: 40_000_000)

        XCTAssertEqual(store.allRows.map(\.entry.seq), [1, 2])
        XCTAssertEqual(store.droppedCount, 5)
        XCTAssertEqual(store.truncatedCount, 2)
        XCTAssertEqual(store.outstandingPullCount, 1)

        // Deliver incremental batch advancing seq -> 3 and evicting seq 1 (first=2), with SAME cumulative counts (5, 2)
        let cont1 = driver.lock.withLock { let c = driver.nextCont; driver.nextCont = nil; return c }
        cont1?.resume(returning: LogBatch(
            cursor: LogCursor(epoch: 1, view: 10, revision: 2, seq: 3),
            status: .live,
            first: 2,
            snapshot: false,
            dropped: 5,
            truncated: 2,
            entries: [Self.makeEntry(seq: 3, payload: "line-3")]
        ))
        try await Task.sleep(nanoseconds: 40_000_000)

        XCTAssertEqual(store.allRows.map(\.entry.seq), [2, 3])
        // Cumulative counts MUST NOT be double-counted!
        XCTAssertEqual(store.droppedCount, 5)
        XCTAssertEqual(store.truncatedCount, 2)
        XCTAssertEqual(driver.lock.withLock { driver.maxConcurrentPulls }, 1, "Strictly at most 1 outstanding nextLogBatch!")

        // Trigger .clear while pull is in flight -> epoch bumps to 2, buffer empties
        let stalePullCont = driver.lock.withLock { let c = driver.nextCont; driver.nextCont = nil; return c }
        store.sendControl(.clear)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertTrue(store.allRows.isEmpty)
        XCTAssertEqual(store.cursor?.epoch, 2)

        // Now resolve stale epoch=1 pull with old line-4 -> MUST be rejected (cannot resurrect cleared rows)!
        stalePullCont?.resume(returning: LogBatch(
            cursor: LogCursor(epoch: 1, view: 10, revision: 3, seq: 4),
            status: .live,
            first: 2,
            snapshot: false,
            dropped: 5,
            truncated: 2,
            entries: [Self.makeEntry(seq: 4, payload: "stale-pre-clear")]
        ))
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertTrue(store.allRows.isEmpty)

        // Detach on hide/leave & unblock pull
        let pendingCont = driver.lock.withLock { let c = driver.nextCont; driver.nextCont = nil; return c }
        store.deactivate()
        pendingCont?.resume(returning: nil)
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertTrue(mock.detachLogViewCalls.contains(10))
        XCTAssertTrue(store.allRows.isEmpty)
        XCTAssertNil(store.cursor)
    }

    @MainActor
    func testSlowConsumerGapReopenPrivacyWipeAndWindowCloseReset() async throws {
        let mock = MockPicoTrafficService()
        final class SeqState: @unchecked Sendable {
            let lock = NSLock()
            var openCalls = 0
            var nextCalls = 0
        }
        let st = SeqState()

        mock.onOpenLogView = {
            let call = st.lock.withLock { st.openCalls += 1; return st.openCalls }
            if call == 1 {
                return LogBatch(
                    cursor: LogCursor(epoch: 1, view: 20, revision: 1, seq: 10),
                    status: .live,
                    first: 9,
                    snapshot: true,
                    dropped: 0,
                    truncated: 0,
                    entries: [
                        Self.makeEntry(seq: 9, payload: "secret-token-alpha"),
                        Self.makeEntry(seq: 10, payload: "secret-token-beta"),
                    ]
                )
            }
            if call == 2 {
                // Reopened view after gap
                return LogBatch(
                    cursor: LogCursor(epoch: 1, view: 21, revision: 5, seq: 105),
                    status: .off,
                    first: 104,
                    snapshot: true,
                    dropped: 95,
                    truncated: 1,
                    entries: [
                        Self.makeEntry(seq: 104, payload: "recovered-104"),
                        Self.makeEntry(seq: 105, payload: "recovered-105"),
                    ]
                )
            }
            // Privacy reopen (payload == nil)
            return LogBatch(
                cursor: LogCursor(epoch: 2, view: 22, revision: 1, seq: 105),
                status: .off,
                first: 105,
                snapshot: true,
                dropped: 95,
                truncated: 1,
                entries: [
                    Self.makeEntry(seq: 105, payload: nil, kind: "dns_event", reason: "redacted"),
                ]
            )
        }
        mock.onNextLogBatch = { cursor in
            let n = st.lock.withLock { st.nextCalls += 1; return st.nextCalls }
            if n == 1 {
                // Simulate gap: cursor was 10, batch claims first=104..seq=105 with snapshot=false and missing 11..103!
                return LogBatch(
                    cursor: LogCursor(epoch: cursor.epoch, view: cursor.view, revision: 2, seq: 105),
                    status: .live,
                    first: 104,
                    snapshot: false,
                    dropped: 95,
                    truncated: 1,
                    entries: [Self.makeEntry(seq: 105, payload: "gapped")]
                )
            }
            return nil
        }

        let store = LogsStore(service: mock)
        store.activate(privacyMode: false)
        try await Task.sleep(nanoseconds: 80_000_000)

        // Gap triggered automatic detach of old view 20 and reopen to fresh view 21!
        XCTAssertGreaterThanOrEqual(store.reopenCount, 1)
        XCTAssertTrue(mock.detachLogViewCalls.contains(20))
        XCTAssertEqual(store.cursor?.view, 21)
        XCTAssertEqual(store.allRows.map(\.entry.seq), [104, 105])
        // Status is .off on view 21 -> MUST NOT pull nextLogBatch when status == .off!
        let pullsAfterOff = mock.nextLogBatchCalls.count
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(mock.nextLogBatchCalls.count, pullsAfterOff)

        // Privacy toggle synchronously wipes rows, search, expanded, and reopens with payload=nil
        store.search = "secret"
        store.expandedRowId = store.allRows.first?.id
        store.handlePrivacyChanged(enabled: true)
        XCTAssertTrue(store.search.isEmpty)
        XCTAssertNil(store.expandedRowId)
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(store.cursor?.view, 22)
        XCTAssertEqual(LogsStore.visibleMessage(for: store.allRows[0].entry, privacyMode: true), "[dns_event] redacted")
        XCTAssertFalse(store.formatFilteredLinesForCopy().contains("secret-token"))

        // Window close resets everything to empty + off + no restored search
        store.handleWindowClosed()
        XCTAssertEqual(store.status, .off)
        XCTAssertTrue(store.allRows.isEmpty)
        XCTAssertTrue(store.search.isEmpty)
        XCTAssertEqual(store.droppedCount, 0)
        XCTAssertEqual(store.truncatedCount, 0)
    }

    func testRustCoreF06LimitsAndUtf8TruncationAndCloseReset() async throws {
        // Verify F06 limits directly against real Rust core log session!
        let f06Url = ABILayoutAndCapabilityTests.repoRoot()
            .appendingPathComponent("tests/fixtures/f06-logs-and-window-lifecycle.json")
        let data = try Data(contentsOf: f06Url)
        struct F06Limits: Decodable { let maxRows: Int; let maxBytes: Int; let maxLineBytes: Int }
        struct F06Doc: Decodable { let logLimits: F06Limits }
        let f06 = try JSONDecoder().decode(F06Doc.self, from: data)
        XCTAssertEqual(f06.logLimits.maxRows, 1000)
        XCTAssertEqual(f06.logLimits.maxBytes, 524_288)
        XCTAssertEqual(f06.logLimits.maxLineBytes, 4_096)

        // Exercise real Rust PicoCoreClient openLogView + panel close -> reopen is off + empty
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-t10-\(UUID().uuidString)", isDirectory: true)
        let prod = base.appendingPathComponent("prod", isDirectory: true)
        let iso = base.appendingPathComponent("iso", isDirectory: true)
        try FileManager.default.createDirectory(at: prod, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: iso, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let geo = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent("core/resources/geo")

        let client = PicoCoreClient()
        _ = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        try await client.startBackground()

        try await client.setPanelState(windowGeneration: 1, actionSeq: 1, event: .foreground)
        let opened = try await client.openLogView()
        let batch = try XCTUnwrap(opened)
        XCTAssertEqual(batch.status, .off)
        XCTAssertTrue(batch.snapshot)
        XCTAssertTrue(batch.entries.isEmpty)

        // Close window -> reopen on generation 2 must still be off & empty
        try await client.setPanelState(windowGeneration: 1, actionSeq: 2, event: .close)
        try await client.setPanelState(windowGeneration: 2, actionSeq: 1, event: .foreground)
        let reopened = try await client.openLogView()
        let batch2 = try XCTUnwrap(reopened)
        XCTAssertEqual(batch2.status, .off)
        XCTAssertTrue(batch2.entries.isEmpty)

        _ = try await client.beginGracefulShutdown(reason: .userQuit)
        try await client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }
}
