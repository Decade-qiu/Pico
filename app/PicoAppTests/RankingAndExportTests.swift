import Foundation
import XCTest
@testable import PicoCoreKit

/// T07: Four-dimension ranking (>100 live indicator, dedup & tie-breaking by stableKey,
/// compare one-sided deltas, other not double-summed, history paging reusing cutoffTs),
/// Saved Views (save/reload/expired chips confirmation/delete), and OverviewExportGenerator
/// (<=20 cap, F08 CSV vectors byte-for-byte, 64-bit JSON fidelity, forced privacy redaction).
final class RankingAndExportTests: XCTestCase {
    private static func makeDeltaItem(
        id: UInt32,
        key: String,
        up: UInt64,
        down: UInt64,
        compareTotal: UInt64? = nil,
        deltaStatus: String = "unavailable"
    ) -> DeltaRankItem {
        DeltaRankItem(
            id: id,
            stableKey: key,
            key: key,
            name: key,
            upBytes: up,
            downBytes: down,
            totalBytes: up + down,
            connCount: 1,
            compareTotalBytes: compareTotal,
            deltaStatus: deltaStatus
        )
    }

    @MainActor
    func testLiveOver100CapAndHistoryPaginationCutoffAndOtherNotDoubleSummed() async throws {
        let mock = MockPicoTrafficService()
        // 101 live items -> capped to 100 and sets liveHasMore100Plus
        let liveApps = (1...101).map { idx in
            RankItem(
                id: UInt32(idx),
                key: "app-\(idx)",
                name: "App \(idx)",
                upBytes: 10,
                downBytes: UInt64(1_000 - idx),
                totalBytes: UInt64(1_010 - idx),
                connCount: 1
            )
        }
        mock.onOverviewSnapshot = { params in
            OverviewSnapshot(
                proxyUp: 1_010,
                proxyDown: 50_000,
                directUp: 0,
                directDown: 0,
                totalConns: 101,
                bucketSec: 1,
                earliestTs: params.filter.startTs,
                series: WaveHistoryTuple(timestamps: [params.filter.startTs], downRates: [100], upRates: [10]),
                topApps: liveApps,
                topDomains: [],
                topProxies: [],
                topRules: [],
                coverage: []
            )
        }

        let store = OverviewStore(service: mock, clock: FixedPicoClock(unixSec: 1_700_000_003))
        store.intent = RangeIntent.rolling(preset: "1m")
        store.activate(windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, refreshSec: 0)
        try await Task.sleep(nanoseconds: 50_000_000)

        XCTAssertTrue(store.appPanel.liveHasMore100Plus)
        XCTAssertEqual(store.appPanel.page.items.count, 100)

        // Switch to history 12h with fixed cutoffTs = 1_699_999_980 and paginated apps + "other" bucket
        let page1Items = [
            Self.makeDeltaItem(id: 1, key: "alpha.app", up: 100, down: 900, compareTotal: 0, deltaStatus: "new"),
            Self.makeDeltaItem(id: 2, key: "beta.app", up: 100, down: 900, compareTotal: nil, deltaStatus: "uncomparable"),
        ]
        let page2Items = [
            // Intentional duplicate of beta.app to verify stableKey dedup + new gamma.app
            Self.makeDeltaItem(id: 2, key: "beta.app", up: 100, down: 900),
            Self.makeDeltaItem(id: 3, key: "gamma.app", up: 50, down: 450),
        ]
        mock.onHistoryOverview = { _ in
            HistoryOverviewSnapshot(
                range: ResolvedRangeMeta(
                    requestedStartTs: 1_699_956_800,
                    requestedEndTs: 1_700_000_000,
                    effectiveStartTs: 1_699_956_800,
                    effectiveEndTs: 1_700_000_000,
                    cutoffTs: 1_699_999_980,
                    utcOffsetSec: 0,
                    timezoneLabel: "UTC",
                    isFixedHistory: false,
                    isClippedToNow: false,
                    isZoomed: false,
                    dataTier: "minute",
                    bucketSec: 60,
                    coarsenedForBucketCap: false,
                    degradedReason: nil
                ),
                staleFlushTimeout: false,
                totals: PeriodTotalsDto(proxyUp: 500, proxyDown: 3_000, totalConns: 10, activeTotalBytes: 3_500),
                earliestTs: 1_699_956_800,
                series: WaveHistoryTuple(timestamps: [1_699_999_920], downRates: [3_000], upRates: [500]),
                bucketEnds: [1_699_999_980],
                bucketStates: [.collected],
                bucketReasons: [nil],
                coverage: CoverageSummaryDto(totalSec: 60, activeSec: 60, quality: "complete"),
                compare: nil,
                apps: RankedDimensionPage(
                    items: page1Items,
                    totalCount: 4,
                    offset: 0,
                    limit: 2,
                    hasMore: true,
                    other: OtherSummaryDto(itemCount: 2, upBytes: 50, downBytes: 200, totalBytes: 250, connCount: 2, share: 0.07)
                ),
                domains: .empty,
                proxies: .empty,
                rules: .empty
            )
        }
        mock.onHistoryDimensionPage = { req in
            XCTAssertEqual(req.anchorTs, 1_699_999_980, "Dimension page MUST reuse main snapshot range.cutoffTs")
            return RankedDimensionPage(
                items: page2Items,
                totalCount: 4,
                offset: 2,
                limit: 2,
                hasMore: false,
                other: OtherSummaryDto(itemCount: 1, upBytes: 50, downBytes: 200, totalBytes: 250, connCount: 2, share: 0.07)
            )
        }

        store.selectIntent(.rolling(preset: "12h"))
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertFalse(store.appPanel.liveHasMore100Plus)
        XCTAssertEqual(store.appPanel.page.items.count, 2)
        XCTAssertEqual(store.appPanel.page.items[0].deltaStatus, "new")
        XCTAssertEqual(store.appPanel.page.items[1].deltaStatus, "uncomparable")

        let pageTask = store.queryDimensionPage(dimension: .app, appendNextPage: true)
        await pageTask?.value
        // Deduplicated by stableKey: [alpha.app, beta.app, gamma.app]
        XCTAssertEqual(store.appPanel.page.items.map(\.stableKey), ["alpha.app", "beta.app", "gamma.app"])
        // "other" replaced with server's authoritative remainder, NEVER summed (250, not 500!)
        XCTAssertEqual(store.appPanel.page.other?.totalBytes, 250)
        XCTAssertEqual(store.appPanel.page.other?.itemCount, 1)

        // Main query change invalidates in-flight dimension pagination
        final class DimGate: @unchecked Sendable {
            var cont: CheckedContinuation<RankedDimensionPage, Error>?
        }
        let dimGate = DimGate()
        mock.onHistoryDimensionPage = { _ in
            try await withCheckedThrowingContinuation { c in dimGate.cont = c }
        }
        _ = store.queryDimensionPage(dimension: .domain, sort: "up")
        try await Task.sleep(nanoseconds: 25_000_000)
        store.selectIntent(.rolling(preset: "6h"))
        try await Task.sleep(nanoseconds: 40_000_000)
        dimGate.cont?.resume(returning: RankedDimensionPage(
            items: [Self.makeDeltaItem(id: 99, key: "stale.example.test", up: 1, down: 1)],
            totalCount: 1,
            offset: 0,
            limit: 100,
            hasMore: false,
            other: nil
        ))
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertTrue(store.domainPanel.page.items.isEmpty, "Stale dimension page after main query change must be dropped")

        store.deactivate()
    }

    @MainActor
    func testSavedViewsExpiredChipFlowAndPrivacyExclusion() async throws {
        let mock = MockPicoTrafficService()
        mock.onHistoryOverview = { _ in
            HistoryOverviewSnapshot(
                range: ResolvedRangeMeta(
                    requestedStartTs: 1_700_000_000,
                    requestedEndTs: 1_700_021_600,
                    effectiveStartTs: 1_700_000_000,
                    effectiveEndTs: 1_700_021_600,
                    cutoffTs: 1_700_021_600,
                    utcOffsetSec: 0,
                    timezoneLabel: "UTC",
                    isFixedHistory: false,
                    isClippedToNow: false,
                    isZoomed: false,
                    dataTier: "minute",
                    bucketSec: 60,
                    coarsenedForBucketCap: false,
                    degradedReason: nil
                ),
                staleFlushTimeout: false,
                totals: PeriodTotalsDto(proxyUp: 10, proxyDown: 20),
                earliestTs: 1_700_000_000,
                series: WaveHistoryTuple(timestamps: [1_700_000_000], downRates: [20], upRates: [10]),
                bucketEnds: [1_700_000_060],
                bucketStates: [.collected],
                bucketReasons: [nil],
                coverage: CoverageSummaryDto(totalSec: 60, activeSec: 60),
                compare: nil,
                apps: .empty,
                domains: .empty,
                proxies: .empty,
                rules: .empty
            )
        }
        mock.onSaveSavedView = { view in
            SavedViewDto(
                id: "sv-core-42",
                name: view.name,
                group: view.group,
                tags: view.tags,
                pinned: view.pinned,
                config: view.config,
                createdAt: 1_700_000_000,
                updatedAt: 1_700_000_000
            )
        }
        mock.onResolveSavedViewChips = { _ in
            ResolvedSavedViewChipsDto(
                resolved: [
                    ResolvedSavedChipDto(kind: "domain", mode: "include", id: nil, value: "valid.example.test", stableKey: "valid.example.test", label: "valid.example.test")
                ],
                expired: [
                    SavedFilterChip(kind: "app", mode: "include", stableKey: "deleted.app", label: "DeletedApp")
                ]
            )
        }

        let store = OverviewStore(service: mock, clock: FixedPicoClock(unixSec: 1_700_021_600))
        store.filterState.upsertChip(TrafficFilterChip(kind: .keyword, value: "secret-word", stableKey: "secret-word", label: "secret-word"))
        store.filterState.upsertChip(TrafficFilterChip(kind: .domain, value: "valid.example.test", stableKey: "valid.example.test", label: "valid.example.test"))

        // Saving under privacyMode MUST drop raw keyword chip & enforce 12-tag max
        let saved = await store.saveCurrentView(
            name: "Audit Snapshot",
            group: "Ops",
            tags: (1...15).map { "t\($0)" },
            pinned: true,
            privacyMode: true
        )
        let view = try XCTUnwrap(saved)
        XCTAssertEqual(view.id, "sv-core-42")
        XCTAssertEqual(view.tags.count, 12)
        XCTAssertFalse(view.config.chips.contains { $0.kind == "keyword" })

        // Begin apply with expired chip -> waits for confirmation without mutating current filter yet
        let originalFilter = store.filterState
        await store.beginApplySavedView(view)
        XCTAssertNotNil(store.pendingSavedViewApplication)
        XCTAssertEqual(store.filterState, originalFilter)

        // Cancel preserves current filter
        store.cancelPendingSavedViewApplication()
        XCTAssertNil(store.pendingSavedViewApplication)
        XCTAssertEqual(store.filterState, originalFilter)

        // Re-apply and confirm -> applies ONLY valid resolved chip
        await store.beginApplySavedView(view)
        store.confirmPendingSavedViewApplication()
        XCTAssertNil(store.pendingSavedViewApplication)
        XCTAssertEqual(store.filterState.chips.map(\.stableKey), ["valid.example.test"])

        // Delete removes from savedViews
        let deleted = await store.deleteSavedView(id: "sv-core-42")
        XCTAssertTrue(deleted)
        XCTAssertTrue(store.savedViews.isEmpty)
    }

    func testExportGeneratorCapF08CsvVectorsJson64BitAndForcedPrivacy() throws {
        // Load F08 csvProtection vectors directly from repository fixture
        let f08Url = ABILayoutAndCapabilityTests.repoRoot()
            .appendingPathComponent("tests/fixtures/f08-ui-vectors.json")
        let f08Data = try Data(contentsOf: f08Url)
        struct F08CsvVec: Decodable { let input: String; let expected: String }
        struct F08Doc: Decodable { let csvProtection: [F08CsvVec] }
        let f08 = try JSONDecoder().decode(F08Doc.self, from: f08Data)
        XCTAssertFalse(f08.csvProtection.isEmpty)

        // Verify every single F08 csvProtection vector byte-for-byte
        for vec in f08.csvProtection {
            XCTAssertEqual(TrafficFormatters.csvCell(vec.input), vec.expected, "F08 CSV mismatch for \(vec.input)")
        }

        // Build snapshot with 64-bit integers beyond 2^53 and 30 rows per dimension
        let hugeProxyDown: UInt64 = 9_007_199_254_740_993 // 2^53 + 1
        let hugeProxyUp: UInt64 = 9_007_199_254_740_995
        let snapshot = OverviewAppliedSnapshot(
            queryKey: OverviewQueryKey(
                intent: .rolling(preset: "12h"),
                zoom: nil,
                compare: .off,
                filter: TrafficFilterState(scope: .proxy),
                domainMode: "root",
                proxyMode: "exit",
                appSort: "total",
                domainSort: "total",
                proxySort: "total",
                ruleSort: "total"
            ),
            anchorTs: 1_700_000_000,
            isLiveMode: false,
            rangeMeta: nil,
            kpi: OverviewKPIState(
                proxyUp: hugeProxyUp,
                proxyDown: hugeProxyDown,
                directUp: 200,
                directDown: 800,
                rejectUp: 0,
                rejectDown: 0,
                totalConns: 99,
                activeTotalBytes: hugeProxyUp &+ hugeProxyDown &+ 1_000
            ),
            series: TrafficChartSeries(
                points: [],
                isRatePerSecond: false,
                bucketSec: 60,
                effectiveStartTs: 1_700_000_000,
                effectiveEndTs: 1_700_043_200,
                earliestTs: nil,
                coverageSummary: nil,
                hasCompareSeries: false
            ),
            staleFlushTimeout: false,
            compare: nil,
            dataTier: "minute"
        )

        var apps = (1...30).map { i in
            Self.makeDeltaItem(id: UInt32(i), key: "SecretCorpApp\(i)", up: 100, down: UInt64(10_000 - i))
        }
        apps[0] = Self.makeDeltaItem(id: 1, key: "=SUM(1,2)", up: 100, down: 9_999)
        let domains = (1...25).map { i in
            Self.makeDeltaItem(id: UInt32(i), key: "private-\(i).secretcorp.internal", up: 10, down: 90)
        }
        let proxies = [Self.makeDeltaItem(id: 1, key: "HK-VIP-Secret-01", up: 100, down: 200)]
        let rules = [Self.makeDeltaItem(id: 1, key: "DOMAIN-SUFFIX,secretcorp.internal", up: 100, down: 200)]

        // 1. Non-private CSV: capped at 20 rows/dim and F08-escaped
        let csv = OverviewExportGenerator.generate(
            snapshot: snapshot,
            apps: apps,
            domains: domains,
            proxies: proxies,
            rules: rules,
            format: .csv,
            anonymize: false,
            privacyMode: false,
            language: "en"
        )
        XCTAssertEqual(csv.appRowCount, 20)
        XCTAssertEqual(csv.domainRowCount, 20)
        XCTAssertTrue(csv.content.contains("app,\"'=SUM(1,2)\",100,9999"))
        XCTAssertTrue(csv.content.contains("\(hugeProxyDown)"))

        // 2. JSON preserves exact 64-bit integer fidelity beyond 2^53
        let jsonOut = OverviewExportGenerator.generate(
            snapshot: snapshot,
            apps: apps,
            domains: domains,
            proxies: proxies,
            rules: rules,
            format: .json,
            anonymize: false,
            privacyMode: false,
            language: "en"
        )
        XCTAssertTrue(jsonOut.content.contains("9007199254740993"))
        XCTAssertTrue(jsonOut.content.contains("9007199254740995"))

        // 3. Privacy Mode forces anonymization even when caller passes anonymize: false
        let privCsv = OverviewExportGenerator.generate(
            snapshot: snapshot,
            apps: apps,
            domains: domains,
            proxies: proxies,
            rules: rules,
            format: .csv,
            anonymize: false,
            privacyMode: true,
            language: "en"
        )
        XCTAssertTrue(privCsv.anonymized)
        XCTAssertFalse(privCsv.content.contains("SecretCorpApp2"))
        XCTAssertFalse(privCsv.content.contains("secretcorp.internal"))
        XCTAssertFalse(privCsv.content.contains("HK-VIP-Secret-01"))
    }
}
