import Foundation
import XCTest
@testable import PicoCoreKit

/// T06: OverviewStore exact time boundaries (1m/5m/history), F01 directional totals,
/// atomic replacement, stale drop, auto-refresh rules, bucket inspection, drilldown bounds,
/// and non-silent tier-filter restriction handling.
final class OverviewStoreTests: XCTestCase {
    @MainActor
    func testReopenRetainsEntityFilterAndKeywordDirection() {
        let store = OverviewStore(service: MockPicoTrafficService())
        store.filterState.upsertChip(TrafficFilterChip(
            kind: .app, entityId: 42, value: "browser", stableKey: "browser", label: "Browser"
        ))
        store.filterState.addKeyword("example.org", exclude: false)
        let includeKey = store.currentQueryKey.fingerprint
        store.filterState.addKeyword("example.org", exclude: true)
        XCTAssertNotEqual(store.currentQueryKey.fingerprint, includeKey)
        var session = WindowSessionSnapshot()
        store.persist(into: &session)
        let reopened = OverviewStore(service: MockPicoTrafficService())
        reopened.restore(from: session.sanitized())
        let filter = reopened.filterState.toDimensionFilter()
        XCTAssertEqual(filter.includeApps, [42])
        XCTAssertEqual(filter.excludeKeywords, ["example.org"])
        session.scrubRawTextForPrivacy()
        reopened.restore(from: session)
        XCTAssertTrue(reopened.filterState.toDimensionFilter().excludeKeywords.isEmpty)
    }

    private static func makeHistorySnapshot(
        startTs: Int64 = 1_700_000_000,
        endTs: Int64 = 1_700_003_600,
        cutoffTs: Int64 = 1_700_003_599,
        isFixed: Bool = false,
        dataTier: String = "minute",
        proxyUp: UInt64 = 600,
        proxyDown: UInt64 = 3_100,
        directUp: UInt64 = 200,
        directDown: UInt64 = 800,
        rejectUp: UInt64 = 999,
        rejectDown: UInt64 = 999,
        bucketStates: [BucketCoverageState] = [.collected, .uncollected, .future],
        down: [UInt64] = [3_100, 0, 0],
        up: [UInt64] = [600, 0, 0],
        staleFlush: Bool = false
    ) -> HistoryOverviewSnapshot {
        let ts: [Int64] = [startTs, startTs + 60, startTs + 120]
        let ends: [Int64] = [startTs + 60, startTs + 120, startTs + 180]
        let meta = ResolvedRangeMeta(
            requestedStartTs: startTs,
            requestedEndTs: endTs,
            effectiveStartTs: startTs,
            effectiveEndTs: endTs,
            cutoffTs: cutoffTs,
            utcOffsetSec: 0,
            timezoneLabel: "UTC",
            isFixedHistory: isFixed,
            isClippedToNow: false,
            isZoomed: false,
            dataTier: dataTier,
            bucketSec: 60,
            coarsenedForBucketCap: false,
            degradedReason: nil
        )
        let totals = PeriodTotalsDto(
            proxyUp: proxyUp,
            proxyDown: proxyDown,
            directUp: directUp,
            directDown: directDown,
            rejectUp: rejectUp,
            rejectDown: rejectDown,
            totalConns: 12,
            activeTotalBytes: proxyUp + proxyDown + directUp + directDown
        )
        return HistoryOverviewSnapshot(
            range: meta,
            staleFlushTimeout: staleFlush,
            totals: totals,
            earliestTs: startTs,
            series: WaveHistoryTuple(timestamps: ts, downRates: down, upRates: up),
            bucketEnds: ends,
            bucketStates: bucketStates,
            bucketReasons: [nil, "paused", nil],
            coverage: CoverageSummaryDto(
                totalSec: 180,
                activeSec: 60,
                pausedSec: 60,
                missingSec: 60,
                quality: "partial"
            ),
            compare: nil,
            apps: .empty,
            domains: .empty,
            proxies: .empty,
            rules: .empty
        )
    }

    private static func makeLiveSnapshot(
        startTs: Int64,
        bucketSec: Int64,
        count: Int = 60,
        proxyUp: UInt64 = 600,
        proxyDown: UInt64 = 3_100,
        directUp: UInt64 = 200,
        directDown: UInt64 = 800
    ) -> OverviewSnapshot {
        let ts: [Int64] = (0..<count).map { startTs + Int64($0) * bucketSec }
        let down = (0..<count).map { i in i == count - 1 ? proxyDown : UInt64(0) }
        let up = (0..<count).map { i in i == count - 1 ? proxyUp : UInt64(0) }
        return OverviewSnapshot(
            proxyUp: proxyUp,
            proxyDown: proxyDown,
            directUp: directUp,
            directDown: directDown,
            totalConns: 5,
            bucketSec: bucketSec,
            earliestTs: startTs,
            series: WaveHistoryTuple(timestamps: ts, downRates: down, upRates: up),
            topApps: [],
            topDomains: [],
            topProxies: [],
            topRules: [],
            coverage: [SamplingSegment(startTs: startTs, endTs: ts.last ?? startTs)]
        )
    }

    @MainActor
    func testExactLiveBoundsAtFixedTimestampAndAutomaticFlag() async throws {
        let fixedT: Int64 = 1_700_000_003
        // Verify exact mathematical bounds specified in plan
        let b1m = OverviewStore.liveWindowBounds(nowTs: fixedT, isFiveMinute: false)
        XCTAssertEqual(b1m.startTs, 1_699_999_944)
        XCTAssertEqual(b1m.endTs, fixedT)
        XCTAssertEqual(b1m.endTs - b1m.startTs + 1, 60)

        let b5m = OverviewStore.liveWindowBounds(nowTs: fixedT, isFiveMinute: true)
        XCTAssertEqual(b5m.startTs, 1_699_999_705)
        XCTAssertEqual(b5m.endTs, fixedT)
        XCTAssertEqual((1_700_000_000 - b5m.startTs) / 5 + 1, 60)

        let mock = MockPicoTrafficService()
        mock.onOverviewSnapshot = { params in
            Self.makeLiveSnapshot(
                startTs: params.filter.startTs,
                bucketSec: params.filter.endTs - params.filter.startTs <= 60 ? 1 : 5
            )
        }
        let clock = FixedPicoClock(unixSec: fixedT)
        let store = OverviewStore(service: mock, clock: clock)
        store.intent = RangeIntent.rolling(preset: "1m")
        store.activate(windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, refreshSec: 10)
        try await Task.sleep(nanoseconds: 50_000_000)

        XCTAssertEqual(mock.overviewCalls.count, 1)
        XCTAssertEqual(mock.overviewCalls[0].filter.startTs, 1_699_999_944)
        XCTAssertEqual(mock.overviewCalls[0].filter.endTs, fixedT)
        XCTAssertNil(mock.overviewCalls[0].automatic, "Manual/initial call must NOT pass automatic=true")
        XCTAssertEqual(store.snapshot?.kpi.proxyUp, 600)
        XCTAssertEqual(store.snapshot?.kpi.proxyDown, 3_100)
        XCTAssertEqual(store.snapshot?.kpi.directUp, 200)
        XCTAssertEqual(store.snapshot?.kpi.directDown, 800)

        // Trigger explicit automatic tick -> MUST pass automatic=true
        let autoTask = store.reloadMain(automatic: true, conditionChanged: false)
        await autoTask.value
        XCTAssertEqual(mock.overviewCalls.last?.automatic, true)

        // Switch to 5m preset
        store.selectIntent(.rolling(preset: "5m"))
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(mock.overviewCalls.last?.filter.startTs, 1_699_999_705)
        XCTAssertEqual(mock.overviewCalls.last?.filter.endTs, fixedT)
        XCTAssertEqual(store.compareMode, "off")
        store.setCompare(mode: "previous_period")
        XCTAssertEqual(store.compareMode, "off", "Compare must stay disabled on live presets")

        store.deactivate()
    }

    @MainActor
    func testProxyShareExcludesRejectAndDrilldownHalfOpenBounds() async throws {
        let mock = MockPicoTrafficService()
        mock.onHistoryOverview = { _ in
            Self.makeHistorySnapshot(
                startTs: 1_700_000_000,
                endTs: 1_700_003_600,
                cutoffTs: 1_700_003_599,
                isFixed: false,
                proxyUp: 600,
                proxyDown: 3_100,
                directUp: 200,
                directDown: 800,
                rejectUp: 50_000,
                rejectDown: 50_000
            )
        }
        mock.onDomainChildren = { _ in [] }
        let store = OverviewStore(service: mock, clock: FixedPicoClock(unixSec: 1_700_003_600))
        store.activate(windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, refreshSec: 10)
        try await Task.sleep(nanoseconds: 50_000_000)

        let kpi: OverviewKPIState = try XCTUnwrap(store.snapshot?.kpi)
        // Denominator = (600+3100) + (200+800) = 4700 (reject 100,000 excluded!)
        XCTAssertEqual(kpi.proxyShareDenominator, 4_700)
        XCTAssertEqual(kpi.proxyShareText, "78.7%")

        // Open history drilldown -> explicitHalfOpen = true, endTs = cutoffTs + 1
        let openBounds = store.drilldownBounds()
        XCTAssertEqual(openBounds.startTs, 1_700_000_000)
        XCTAssertEqual(openBounds.endTs, 1_700_003_600)
        XCTAssertTrue(openBounds.explicitHalfOpen)

        store.toggleDomainChildren(rootDomain: "example.test")
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(mock.domainChildrenCalls.last?.explicitHalfOpen, true)
        XCTAssertEqual(mock.domainChildrenCalls.last?.filter.startTs, 1_700_000_000)
        XCTAssertEqual(mock.domainChildrenCalls.last?.filter.endTs, 1_700_003_600)

        // Fixed history -> endTs = effectiveEndTs
        mock.onHistoryOverview = { _ in
            Self.makeHistorySnapshot(
                startTs: 1_700_000_000,
                endTs: 1_700_001_800,
                cutoffTs: 1_700_003_599,
                isFixed: true
            )
        }
        let reloadTask = store.reloadMain(automatic: false, conditionChanged: true)
        await reloadTask.value
        let fixedBounds = store.drilldownBounds()
        XCTAssertEqual(fixedBounds.startTs, 1_700_000_000)
        XCTAssertEqual(fixedBounds.endTs, 1_700_001_800)
        XCTAssertTrue(fixedBounds.explicitHalfOpen)

        store.deactivate()
    }

    @MainActor
    func testAtomicReplacementOutOfOrderDropAndConditionErrorClearing() async throws {
        let mock = MockPicoTrafficService()
        final class GateBox: @unchecked Sendable {
            var firstCont: CheckedContinuation<HistoryOverviewSnapshot, Error>?
            var callIndex = 0
        }
        let gate = GateBox()

        mock.onHistoryOverview = { _ in
            gate.callIndex += 1
            if gate.callIndex == 1 {
                return try await withCheckedThrowingContinuation { cont in
                    gate.firstCont = cont
                }
            }
            return Self.makeHistorySnapshot(proxyUp: 111, proxyDown: 222)
        }

        let store = OverviewStore(service: mock, clock: FixedPicoClock(unixSec: 1_700_003_600))
        store.activate(windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, refreshSec: 0)
        try await Task.sleep(nanoseconds: 30_000_000)

        // Switch range before first request resolves -> second request completes immediately
        store.selectIntent(.rolling(preset: "6h"))
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(store.snapshot?.kpi.proxyUp, 111)
        XCTAssertEqual(store.snapshot?.kpi.proxyDown, 222)

        // Now resolve stale first request with different values -> MUST be dropped!
        gate.firstCont?.resume(returning: Self.makeHistorySnapshot(proxyUp: 9_999, proxyDown: 8_888))
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(store.snapshot?.kpi.proxyUp, 111)
        XCTAssertEqual(store.snapshot?.kpi.proxyDown, 222)

        // Condition-change error clears stale snapshot (never pairs old KPI with new header)
        mock.onHistoryOverview = { _ in throw PicoFFIError.business(code: "unsupported_filter_for_tier:subdomain_archived") }
        store.filterState.upsertChip(TrafficFilterChip(kind: .domain, value: "sub.example.test", stableKey: "sub.example.test", label: "sub.example.test"))
        store.domainMode = "full"
        store.selectIntent(.rolling(preset: "30d"))
        try await Task.sleep(nanoseconds: 40_000_000)

        XCTAssertNil(store.snapshot, "Condition change error must clear previous snapshot")
        XCTAssertEqual(store.tierFilterRestriction, "subdomain_archived")
        // Filter MUST NOT be silently relaxed!
        XCTAssertEqual(store.domainMode, "full")
        XCTAssertEqual(store.filterState.chips.count, 1)

        // Only explicit user action removes restricted filter
        mock.onHistoryOverview = { _ in Self.makeHistorySnapshot(dataTier: "day", proxyUp: 50, proxyDown: 100) }
        store.removeRestrictedFiltersForTier()
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(store.domainMode, "root")
        XCTAssertTrue(store.filterState.chips.isEmpty)
        XCTAssertNil(store.tierFilterRestriction)
        XCTAssertEqual(store.snapshot?.kpi.proxyDown, 100)

        store.deactivate()
    }

    @MainActor
    func testBucketLockSkipsFutureAndUncollectedAndDeduplicatesAndDropsStale() async throws {
        let mock = MockPicoTrafficService()
        mock.onHistoryOverview = { _ in
            Self.makeHistorySnapshot(
                startTs: 1_700_000_000,
                bucketStates: [.collected, .uncollected, .future],
                down: [3_100, 0, 0],
                up: [600, 0, 0]
            )
        }
        mock.onInspectBucket = { req in
            BucketInspectionDto(
                startTs: req.startTs,
                endTs: req.endTs,
                upBytes: 600,
                downBytes: 3_100,
                totalBytes: 3_700,
                connCount: 3,
                dataTier: "minute",
                coverageState: .collected,
                coverageReason: nil,
                coveredSec: 60,
                durationSec: 60,
                topApps: [],
                topDomains: [],
                canZoomDirectly: true,
                suggestedZoomStartTs: req.startTs,
                suggestedZoomEndTs: req.endTs
            )
        }

        let store = OverviewStore(service: mock, clock: FixedPicoClock(unixSec: 1_700_003_600))
        store.activate(windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, refreshSec: 0)
        try await Task.sleep(nanoseconds: 40_000_000)

        // Zero-byte uncollected bucket (index 1: startTs + 60) -> skips IPC
        store.selectBucket(startTs: 1_700_000_060)
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(store.lockedBucketStartTs, 1_700_000_060)
        XCTAssertEqual(mock.bucketInspectCalls.count, 0)

        // Future bucket (index 2: startTs + 120) -> skips IPC
        store.selectBucket(startTs: 1_700_000_120)
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(mock.bucketInspectCalls.count, 0)

        // Active bucket (index 0: startTs) -> queries once
        store.selectBucket(startTs: 1_700_000_000)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(mock.bucketInspectCalls.count, 1)
        XCTAssertEqual(store.bucketInspection?.totalBytes, 3_700)

        // Re-selecting identical bucket with identical bytes -> deduplicated (no 2nd call)
        store.selectBucket(startTs: 1_700_000_000)
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(mock.bucketInspectCalls.count, 1)

        // Refresh interval schedule checks
        store.setOverviewPaused(true)
        XCTAssertNil(store.computeRefreshIntervalSec())
        store.setOverviewPaused(false)
        store.updateRefreshPreference(3)
        XCTAssertEqual(store.computeRefreshIntervalSec(), 5, "History open interval enforces >=5s")
        store.setCompare(mode: "previous_period")
        XCTAssertEqual(store.computeRefreshIntervalSec(), 60, "Compare mode enforces >=60s")
        store.applyZoom(ExplicitRange(startTs: 1_700_000_000, endTs: 1_700_000_600))
        XCTAssertNil(store.computeRefreshIntervalSec(), "Zoomed range stops auto-refresh timer")

        store.deactivate()
    }
}
