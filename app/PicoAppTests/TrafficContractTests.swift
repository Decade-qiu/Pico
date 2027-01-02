import AppKit
import Foundation
import PicoCoreKit
import XCTest

/// T01 · Traffic Contract Tests:
/// Verifies exact `[timestamps, down, up]` wire direction, 64-bit unsigned integer fidelity,
/// tagged `RangeIntent` / `AuditDetail` snake_case & camelCase serialization, real Rust FFI
/// round-trips, `AppIconLoader` safe single-extension resolution, `WindowSessionSnapshot` allowlist,
/// and `WindowCoordinator` navigation precedence.
final class TrafficContractTests: XCTestCase {
    // MARK: - Asymmetric Down/Up Order & BigInt Fidelity

    func testWaveHistoryTupleDecodesAndReencodesDownThenUpOrder() throws {
        // Exact plan vector: [[100,101],[900,0],[7,11]] -> first point down=900, up=7
        let raw = "[[100,101],[900,0],[7,11]]"
        let tuple = try JSONDecoder().decode(WaveHistoryTuple.self, from: Data(raw.utf8))
        XCTAssertEqual(tuple.timestamps, [100, 101])
        XCTAssertEqual(tuple.downRates, [900, 0])
        XCTAssertEqual(tuple.upRates, [7, 11])
        XCTAssertTrue(tuple.isLengthConsistent)
        XCTAssertTrue(tuple.isTimestampsMonotonic)

        let reencoded = try JSONEncoder().encode(tuple)
        let reencodedStr = String(data: reencoded, encoding: .utf8)
        XCTAssertEqual(reencodedStr, raw)
    }

    func testWaveInitLiveOverviewAndHistoryOverviewShareDownThenUpDirectionAndBigInts() throws {
        let bigDown: UInt64 = (1 << 55) + 900_123_456_789
        let nearMaxUp: UInt64 = UInt64.max - 17

        // 1. WaveSubInit
        let waveJSON = """
        {
          "subId": 42,
          "initial": {
            "ts": 1700000001,
            "upRate": \(nearMaxUp),
            "downRate": \(bigDown),
            "todayProxyUp": 7,
            "todayProxyDown": 900,
            "todayDirectUp": 1,
            "todayDirectDown": 2,
            "activeConns": 5,
            "coreMemoryBytes": 4096,
            "connected": true,
            "backendMode": "Rule",
            "findProcessOff": false
          },
          "history": [[100, 101], [\(bigDown), 0], [\(nearMaxUp), 11]]
        }
        """
        let waveInit = try JSONDecoder().decode(WaveSubInit.self, from: Data(waveJSON.utf8))
        XCTAssertEqual(waveInit.history?.timestamps, [100, 101])
        XCTAssertEqual(waveInit.history?.downRates, [bigDown, 0])
        XCTAssertEqual(waveInit.history?.upRates, [nearMaxUp, 11])
        XCTAssertEqual(waveInit.initial.downRate, bigDown)
        XCTAssertEqual(waveInit.initial.upRate, nearMaxUp)

        // 2. Live OverviewSnapshot
        let liveJSON = """
        {
          "proxyUp": \(nearMaxUp),
          "proxyDown": \(bigDown),
          "directUp": 0,
          "directDown": 0,
          "totalConns": 3,
          "bucketSec": 1,
          "earliestTs": 100,
          "series": [[100, 101], [900, 0], [7, 11]],
          "topApps": [],
          "topDomains": [],
          "topProxies": [],
          "topRules": [],
          "coverage": []
        }
        """
        let liveSnap = try JSONDecoder().decode(OverviewSnapshot.self, from: Data(liveJSON.utf8))
        XCTAssertEqual(liveSnap.series.downRates, [900, 0])
        XCTAssertEqual(liveSnap.series.upRates, [7, 11])
        XCTAssertEqual(liveSnap.proxyDown, bigDown)
        XCTAssertEqual(liveSnap.proxyUp, nearMaxUp)

        // 3. HistoryOverviewSnapshot with nullable CompareSeriesDto
        let historyJSON = """
        {
          "range": {
            "requestedStartTs": 100,
            "requestedEndTs": 220,
            "effectiveStartTs": 100,
            "effectiveEndTs": 220,
            "cutoffTs": 219,
            "utcOffsetSec": 28800,
            "timezoneLabel": "UTC+08:00",
            "isFixedHistory": false,
            "isClippedToNow": false,
            "isZoomed": false,
            "dataTier": "minute",
            "bucketSec": 60,
            "coarsenedForBucketCap": false,
            "degradedReason": null
          },
          "staleFlushTimeout": false,
          "totals": {
            "proxyUp": 18,
            "proxyDown": 900,
            "directUp": 0,
            "directDown": 0,
            "rejectUp": 0,
            "rejectDown": 0,
            "totalConns": 2,
            "activeTotalBytes": 918
          },
          "earliestTs": 100,
          "series": [[100, 160], [900, 0], [7, 11]],
          "bucketEnds": [160, 220],
          "bucketStates": ["collected", "uncollected"],
          "bucketReasons": [null, "paused"],
          "coverage": {
            "totalSec": 120,
            "activeSec": 60,
            "estimatedSec": 0,
            "partialSec": 0,
            "pausedSec": 60,
            "disconnectedSec": 0,
            "missingSec": 60,
            "unknownSec": 0,
            "credibleForCompare": false,
            "archivedPrecision": "exact",
            "quality": "partial",
            "segments": [],
            "segmentsTruncated": false
          },
          "compare": {
            "meta": {
              "enabled": true,
              "comparable": true,
              "suspendReason": null,
              "commonTier": "minute",
              "currentComparableStartTs": 100,
              "currentComparableEndTs": 220,
              "compareStartTs": 0,
              "compareEndTs": 120,
              "compareDisplayStartTs": 0,
              "compareDisplayEndTs": 120,
              "currentHasPartialTail": false,
              "boundaryTrimmed": false,
              "shortCompareMonth": false,
              "currentCalendarDays": null,
              "compareCalendarDays": null,
              "compareLabelKind": "previous_period"
            },
            "coverage": {
              "totalSec": 120,
              "activeSec": 60,
              "estimatedSec": 0,
              "partialSec": 0,
              "pausedSec": 0,
              "disconnectedSec": 0,
              "missingSec": 0,
              "unknownSec": 60,
              "credibleForCompare": false,
              "archivedPrecision": "exact",
              "quality": "partial",
              "segments": [],
              "segmentsTruncated": false
            },
            "comparableCurrent": { "proxyUp": 18, "proxyDown": 900, "directUp": 0, "directDown": 0, "rejectUp": 0, "rejectDown": 0, "totalConns": 2, "activeTotalBytes": 918 },
            "compareTotals": { "proxyUp": 5, "proxyDown": 500, "directUp": 0, "directDown": 0, "rejectUp": 0, "rejectDown": 0, "totalConns": 1, "activeTotalBytes": 505 },
            "proxyDelta": { "current": 918, "compare": 505, "delta": 413, "deltaPct": 81.78, "status": "limited", "reason": "coverage_incomplete" },
            "directDelta": { "current": 0, "compare": 0, "delta": 0, "deltaPct": null, "status": "unchanged", "reason": null },
            "activeDelta": { "current": 918, "compare": 505, "delta": 413, "deltaPct": 81.78, "status": "limited", "reason": "coverage_incomplete" },
            "proxyShareDelta": { "currentPct": 100.0, "comparePct": 100.0, "deltaPp": 0.0, "status": "limited", "reason": "coverage_incomplete" },
            "connsDelta": { "current": 2, "compare": 1, "delta": 1, "deltaPct": 100.0, "status": "limited", "reason": "coverage_incomplete" },
            "series": {
              "timestamps": [0, null],
              "down": [500, null],
              "up": [5, null],
              "bucketStates": ["collected", "unknown"],
              "bucketReasons": [null, "uncomparable"],
              "comparableMask": [true, false]
            },
            "error": null
          },
          "apps": { "items": [], "totalCount": 0, "offset": 0, "limit": 100, "hasMore": false, "other": null },
          "domains": { "items": [], "totalCount": 0, "offset": 0, "limit": 100, "hasMore": false, "other": null },
          "proxies": { "items": [], "totalCount": 0, "offset": 0, "limit": 100, "hasMore": false, "other": null },
          "rules": { "items": [], "totalCount": 0, "offset": 0, "limit": 100, "hasMore": false, "other": null }
        }
        """
        let histSnap = try JSONDecoder().decode(HistoryOverviewSnapshot.self, from: Data(historyJSON.utf8))
        XCTAssertEqual(histSnap.series.downRates, [900, 0])
        XCTAssertEqual(histSnap.series.upRates, [7, 11])
        XCTAssertTrue(histSnap.isSeriesConsistent)
        XCTAssertEqual(histSnap.compare?.series?.down, [500, nil])
        XCTAssertEqual(histSnap.compare?.series?.up, [5, nil])
        XCTAssertEqual(histSnap.compare?.series?.comparableMask, [true, false])
    }

    func testMismatchedSeriesDetectedWithoutSilentTruncation() {
        let badTuple = WaveHistoryTuple(timestamps: [100, 101], downRates: [900], upRates: [7, 11])
        XCTAssertFalse(badTuple.isLengthConsistent)

        let nonMonotonic = WaveHistoryTuple(timestamps: [101, 100], downRates: [1, 2], upRates: [3, 4])
        XCTAssertFalse(nonMonotonic.isTimestampsMonotonic)

        let emptyTuple = WaveHistoryTuple(timestamps: [], downRates: [], upRates: [])
        XCTAssertTrue(emptyTuple.isLengthConsistent)
        XCTAssertTrue(emptyTuple.isTimestampsMonotonic)
    }

    // MARK: - RangeIntent & AuditDetail Wire Naming

    func testAllFourRangeIntentsAndSavedViewConfigRoundTrip() throws {
        let intents: [RangeIntent] = [
            .rolling(preset: "12h"),
            .calendar(preset: "this_month"),
            .customLocal(
                startDate: "2026-11-01",
                startTime: "01:30",
                startUtcOffsetSec: -14400,
                endDate: "2026-11-02",
                endTime: "02:15",
                endUtcOffsetSec: -18000
            ),
            .explicit(startTs: 1_700_000_000, endTs: 1_700_003_600),
        ]

        // Verify exact snake_case keys inside custom_local and explicit
        let customData = try JSONEncoder().encode(intents[2])
        let customObj = try JSONDecoder().decode(JSONValue.self, from: customData)
        XCTAssertEqual(customObj["kind"]?.stringValue, "custom_local")
        XCTAssertEqual(customObj["start_date"]?.stringValue, "2026-11-01")
        XCTAssertEqual(customObj["start_time"]?.stringValue, "01:30")
        XCTAssertEqual(customObj["start_utc_offset_sec"]?.int64Value, -14400)
        XCTAssertEqual(customObj["end_date"]?.stringValue, "2026-11-02")
        XCTAssertEqual(customObj["end_time"]?.stringValue, "02:15")
        XCTAssertEqual(customObj["end_utc_offset_sec"]?.int64Value, -18000)

        let explicitData = try JSONEncoder().encode(intents[3])
        let explicitObj = try JSONDecoder().decode(JSONValue.self, from: explicitData)
        XCTAssertEqual(explicitObj["kind"]?.stringValue, "explicit")
        XCTAssertEqual(explicitObj["start_ts"]?.int64Value, 1_700_000_000)
        XCTAssertEqual(explicitObj["end_ts"]?.int64Value, 1_700_003_600)

        for intent in intents {
            let cfg = SavedViewConfig(
                rangeIntent: intent,
                compareMode: "previous_period",
                trafficScope: "proxy_and_direct",
                protocolFilter: "tcp",
                chips: [SavedFilterChip(kind: "domain", mode: "include", stableKey: "example.com", label: "example.com")]
            )
            let encoded = try JSONEncoder().encode(cfg)
            let decoded = try JSONDecoder().decode(SavedViewConfig.self, from: encoded)
            XCTAssertEqual(decoded, cfg)
        }
    }

    func testAuditDetailParamsExactWireShape() throws {
        let req = RoutingAuditRequest(
            auditTab: "split_route",
            intent: .rolling(preset: "12h"),
            anchorTs: 1_700_000_000,
            filter: HistoryDimensionFilter(scope: .proxyAndDirect, protocolFilter: "tcp"),
            minBytes: 1024,
            minMixPercent: 15
        )
        let details: [AuditDetail] = [
            .ipMembers(prefix: "1.1.1.0/24"),
            .unknownApp,
            .unknownRouting,
            .splitPaths(domain: "example.org", side: .proxy),
            .splitDomains(domain: "example.org", side: .direct),
        ]
        for d in details {
            let params = RoutingAuditDetailParams(request: req, detail: d)
            let data = try JSONEncoder().encode(params)
            let raw = try JSONDecoder().decode(JSONValue.self, from: data)
            XCTAssertNotNil(raw["request"])
            XCTAssertNotNil(raw["detail"]?["kind"])
            let roundTrip = try JSONDecoder().decode(RoutingAuditDetailParams.self, from: data)
            XCTAssertEqual(roundTrip, params)
        }
    }

    // MARK: - Live Rust FFI Round-Trip Verification

    func testRealRustCoreDeserializesAllTypedRequestsAndResponses() async throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-contract-\(UUID().uuidString)", isDirectory: true)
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
        // Wait for initial SQLite schema migration to finish before historical queries
        _ = try await client.compactDatabase()

        // 1. Validate custom range (both valid & business invalid)
        let futureVal = try await client.validateCustomRange(
            ValidateCustomRangeParams(startDate: "2099-01-01", endDate: "2099-01-02", anchorTs: 1_798_308_000)
        )
        XCTAssertFalse(futureVal.ok)
        XCTAssertEqual(futureVal.errorCode, "future_start")

        let clippedVal = try await client.validateCustomRange(
            ValidateCustomRangeParams(startDate: "2026-12-25", endDate: "2026-12-31", anchorTs: 1_798_308_000)
        )
        XCTAssertTrue(clippedVal.ok)
        XCTAssertTrue(clippedVal.clippedToNow)

        // 2. History Overview across all 4 RangeIntent kinds
        let anchor: Int64 = 1_798_308_000
        for intent in [
            RangeIntent.rolling(preset: "12h"),
            RangeIntent.calendar(preset: "today"),
            RangeIntent.customLocal(startDate: "2026-12-25", endDate: "2026-12-25"),
            RangeIntent.explicit(startTs: anchor - 3600, endTs: anchor),
        ] {
            let snap = try await client.getHistoryOverview(
                HistoryOverviewRequest(
                    intent: intent,
                    anchorTs: anchor,
                    filter: HistoryDimensionFilter(scope: .proxy)
                )
            )
            XCTAssertTrue(snap.isSeriesConsistent)
        }

        // 3. Dimension page, bucket inspect, entity profile, routing audit + detail
        let page = try await client.getHistoryDimensionPage(
            HistoryDimensionPageRequest(intent: .rolling(preset: "12h"), anchorTs: anchor, dimension: "app")
        )
        XCTAssertEqual(page.offset, 0)

        let bucket = try await client.inspectTimeBucket(
            BucketInspectRequest(startTs: anchor - 60, endTs: anchor, anchorTs: anchor)
        )
        XCTAssertEqual(bucket.startTs, anchor - 60)

        let profile = try await client.getEntityProfile(
            EntityProfileRequest(entityType: "domain", domain: "example.com", intent: .rolling(preset: "12h"), anchorTs: anchor)
        )
        XCTAssertEqual(profile.entityType, "domain")

        let auditReq = RoutingAuditRequest(auditTab: "ip_and_unknown", intent: .rolling(preset: "12h"), anchorTs: anchor)
        let auditResp = try await client.getRoutingAudit(auditReq)
        XCTAssertEqual(auditResp.auditTab, "ip_and_unknown")

        let detailResp = try await client.getRoutingAuditDetail(
            RoutingAuditDetailParams(request: auditReq, detail: .unknownApp)
        )
        XCTAssertEqual(detailResp.totalCount, 0)

        // 4. Saved View round-trip + chip resolution
        let saved = try await client.saveSavedView(
            SavedViewDto(
                name: "Test View",
                group: "QA",
                tags: ["tag1", "TAG1", "tag2"],
                pinned: true,
                config: SavedViewConfig(
                    rangeIntent: .customLocal(startDate: "2026-12-25", startTime: "08:00", endDate: "2026-12-25", endTime: "12:00"),
                    compareMode: "off",
                    trafficScope: "proxy",
                    chips: [SavedFilterChip(kind: "domain", mode: "include", stableKey: "missing.example", label: "missing.example")]
                )
            )
        )
        XCTAssertFalse(saved.id.isEmpty)
        XCTAssertEqual(saved.tags.count, 2)
        let listed = try await client.listSavedViews()
        XCTAssertEqual(listed.count, 1)
        XCTAssertEqual(listed.first?.config.rangeIntent, saved.config.rangeIntent)

        let resolved = try await client.resolveSavedViewChips(saved.config.chips)
        XCTAssertTrue(resolved.resolved.isEmpty)
        XCTAssertEqual(resolved.expired.count, 1)

        let deleted = try await client.deleteSavedView(id: saved.id)
        XCTAssertTrue(deleted)

        _ = try await client.beginGracefulShutdown(reason: .userQuit)
        try await client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    // MARK: - AppIconLoader Single Extension, Symlink Escape, Privacy & Epoch Safety

    @MainActor
    func testAppIconLoaderSafeSingleExtensionAndInvalidation() async throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-icon-test-\(UUID().uuidString)", isDirectory: true)
        let iconsDir = base.appendingPathComponent("icons", isDirectory: true)
        let outsideDir = base.appendingPathComponent("outside", isDirectory: true)
        try FileManager.default.createDirectory(at: iconsDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: outsideDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }

        // Create a real tiny 1x1 PNG inside iconsDir and outsideDir
        let pngData = makeTinyPNGData()
        let validFile = iconsDir.appendingPathComponent("v2_0123456789abcdef.png")
        try pngData.write(to: validFile)
        let outsideFile = outsideDir.appendingPathComponent("secret.png")
        try pngData.write(to: outsideFile)
        let escapeSymlink = iconsDir.appendingPathComponent("escape.png")
        try FileManager.default.createSymbolicLink(at: escapeSymlink, withDestinationURL: outsideFile)

        let loader = AppIconLoader()

        // 1. Core filename already containing `.png` resolves ONCE (no `.png.png`)
        let hit = await loader.loadIcon(cacheKey: "v2_0123456789abcdef.png", iconsDirectory: iconsDir, privacyMode: false)
        XCTAssertNotNil(hit)
        XCTAssertNotNil(loader.cachedIcon(cacheKey: "v2_0123456789abcdef.png", privacyMode: false))

        // 2. Missing file returns nil
        let miss = await loader.loadIcon(cacheKey: "v2_missing.png", iconsDirectory: iconsDir, privacyMode: false)
        XCTAssertNil(miss)

        // 3. Traversal & symlink escape rejected
        XCTAssertNil(AppIconLoader.resolvedSafeIconURL(cacheKey: "../outside/secret.png", iconsDirectory: iconsDir))
        XCTAssertNil(AppIconLoader.resolvedSafeIconURL(cacheKey: "escape.png", iconsDirectory: iconsDir))
        let escapedImg = await loader.loadIcon(cacheKey: "escape.png", iconsDirectory: iconsDir, privacyMode: false)
        XCTAssertNil(escapedImg)

        // 4. Privacy mode returns nil immediately and invalidates cache
        XCTAssertNil(loader.cachedIcon(cacheKey: "v2_0123456789abcdef.png", privacyMode: true))
        let privImg = await loader.loadIcon(cacheKey: "v2_0123456789abcdef.png", iconsDirectory: iconsDir, privacyMode: true)
        XCTAssertNil(privImg)

        // 5. Epoch invalidation clears cache and bumps epoch
        loader.invalidateForCoreEpoch(7)
        XCTAssertEqual(loader.cacheEpoch, 7)
        XCTAssertNil(loader.cachedIcon(cacheKey: "v2_0123456789abcdef.png", privacyMode: false))
    }

    // MARK: - WindowSessionSnapshot Allowlist & Navigation Precedence

    @MainActor
    func testWindowSessionSnapshotDefaultAuditTabAndSanitization() {
        let store = WindowSessionStore()
        let def = WindowSessionSnapshot()
        XCTAssertEqual(def.auditTab, "ip_and_unknown")
        XCTAssertEqual(def.overviewScope, "proxy")
        XCTAssertEqual(def.overviewRange, "12h")

        var dirty = WindowSessionSnapshot(
            page: "nonexistent_page",
            overviewZoom: ExplicitRange(startTs: 200, endTs: 100), // inverted
            overviewScope: "bogus",
            overviewProtocol: "icmp",
            auditTab: "leak", // legacy value must normalize to ip_and_unknown
            auditSearch: String(repeating: "a", count: 500),
            auditMinMixPercent: 250
        )
        dirty.overviewChips = [
            SavedFilterChip(kind: "keyword", mode: "include", stableKey: "secret-word", label: "secret-word"),
            SavedFilterChip(kind: "domain", mode: "include", stableKey: "example.com", label: "example.com"),
        ]
        store.saveSession(dirty)

        let saved = store.currentSession()
        XCTAssertEqual(saved?.page, "overview")
        XCTAssertNil(saved?.overviewZoom)
        XCTAssertEqual(saved?.overviewScope, "proxy")
        XCTAssertNil(saved?.overviewProtocol)
        XCTAssertEqual(saved?.auditTab, "ip_and_unknown")
        XCTAssertEqual(saved?.auditSearch.count, 256)
        XCTAssertEqual(saved?.auditMinMixPercent, 100)

        store.scrubForPrivacy()
        let scrubbed = store.currentSession()
        XCTAssertEqual(scrubbed?.auditSearch, "")
        XCTAssertEqual(scrubbed?.overviewChips.count, 1)
        XCTAssertEqual(scrubbed?.overviewChips.first?.kind, "domain")
    }

    @MainActor
    func testNavigationPrecedenceAndRequestChannelStaleSuppression() {
        let model = PicoAppModel()
        let coordinator = WindowCoordinator(model: model, headlessMode: true)

        // Default -> overview
        coordinator.markWindowReady()
        XCTAssertEqual(model.workspaceStore.activeRoute, .overview)

        // Saved session -> audit
        model.sessionStore.saveSession(WindowSessionSnapshot(page: "audit"))
        coordinator.markWindowReady()
        XCTAssertEqual(model.workspaceStore.activeRoute, .audit)

        // Explicit nav beats saved session and is consumed once
        coordinator.queueNavigation(page: "connections")
        coordinator.markWindowReady()
        XCTAssertEqual(model.workspaceStore.activeRoute, .connections)
        // Re-running without explicit nav restores current saved session (connections)
        coordinator.markWindowReady()
        XCTAssertEqual(model.workspaceStore.activeRoute, .connections)

        // Shutdown veto overrides EVERYTHING -> repair
        model.shutdownVetoReason = "sysproxy_restore_failed"
        coordinator.queueNavigation(page: "overview")
        coordinator.markWindowReady()
        XCTAssertEqual(model.workspaceStore.activeRoute, .repair)

        // RequestChannelPool stale guard
        let pool = RequestChannelPool()
        let t1 = pool.begin(channel: "main", windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, fingerprint: "q1")
        let t2 = pool.begin(channel: "main", windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, fingerprint: "q2")
        XCTAssertFalse(pool.isValid(t1, windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0))
        XCTAssertTrue(pool.isValid(t2, windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0))
        // Privacy bump invalidates t2
        XCTAssertFalse(pool.isValid(t2, windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 1))
        // Window hidden invalidates t2
        XCTAssertFalse(pool.isValid(t2, windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0, isVisible: false))
    }

    private func makeTinyPNGData() -> Data {
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: 2,
            pixelsHigh: 2,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        )!
        return rep.representation(using: .png, properties: [:]) ?? Data()
    }
}
