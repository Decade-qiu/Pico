import Foundation
import XCTest
@testable import PicoCoreKit

/// T08: EntityProfileInspector & RoutingAuditStore end-to-end state/concurrency tests:
/// - Out-of-order EntityProfile A/B race (B always wins even if A returns last)
/// - EntityProfile 24h toggle isolation + real driftSlots count (not hardcoded 24)
/// - Audit -> Inspector -> Filter in Overview -> Return preserves Audit tab/search/offset
/// - RoutingAudit 51-item cross-page pagination without duplicates + shared anchorTs
/// - split_route scope override (`proxy_and_direct`) + restoration + minMixPercent isolation
/// - Detail pagination (<= 50), collapse cancellation, per-row error isolation, MATCH guard
final class EntityAndAuditTests: XCTestCase {
    private static func makeRangeMeta(startTs: Int64 = 1_700_000_000, endTs: Int64 = 1_700_043_200) -> ResolvedRangeMeta {
        ResolvedRangeMeta(
            requestedStartTs: startTs,
            requestedEndTs: endTs,
            effectiveStartTs: startTs,
            effectiveEndTs: endTs,
            cutoffTs: endTs,
            utcOffsetSec: 0,
            timezoneLabel: "UTC",
            isFixedHistory: false,
            isClippedToNow: false,
            isZoomed: false,
            dataTier: "minute",
            bucketSec: 60,
            coarsenedForBucketCap: false,
            degradedReason: nil
        )
    }

    private static func makeProfile(name: String, slotCount: Int) -> EntityProfileResponse {
        let slots = (0..<slotCount).map { i in
            DriftSlotDto(
                startTs: 1_700_000_000 + Int64(i) * 1800,
                endTs: 1_700_000_000 + Int64(i + 1) * 1800,
                totalBytes: 1_000,
                upBytes: 200,
                downBytes: 800,
                coverageState: .collected,
                dominantExit: "HK-01",
                dominantProxyType: 1,
                mixed: false,
                segments: [DriftSlotSegmentDto(exitNode: "HK-01", proxyType: 1, bytes: 1_000, share: 1.0)]
            )
        }
        return EntityProfileResponse(
            entityType: "domain",
            appId: nil,
            appKey: nil,
            displayName: name,
            iconCache: nil,
            domain: name,
            isIp: false,
            ipClass: nil,
            range: makeRangeMeta(),
            dataTier: "minute",
            semanticsV2Ts: nil,
            crossesSemanticsCutoff: false,
            totals: ProfileTotalsDto(proxyUp: 200, proxyDown: 800, tcpBytes: 1_000, totalBytes: 1_000, totalConns: 2),
            driftSlots: slots,
            driftLegend: [DriftLegendItemDto(exitNode: "HK-01", proxyType: 1, totalBytes: 1_000, share: 1.0)],
            routes: [],
            relatedEntities: [],
            subItems: [],
            subItemsArchived: false
        )
    }

    @MainActor
    func testEntityProfileOutOfOrderABRaceAnd24hToggleIsolation() async throws {
        let mock = MockPicoTrafficService()
        final class ABGate: @unchecked Sendable {
            var contA: CheckedContinuation<EntityProfileResponse, Error>?
        }
        let gate = ABGate()

        mock.onEntityProfile = { req in
            if req.domain == "alpha.example.test" {
                return try await withCheckedThrowingContinuation { c in gate.contA = c }
            }
            let slots = (req.intent == .rolling(preset: "24h")) ? 48 : 12
            return Self.makeProfile(name: req.domain ?? "unknown", slotCount: slots)
        }

        let clock = FixedPicoClock(unixSec: 1_700_043_200)
        let store = EntityProfileStore(service: mock, clock: clock)
        let targetA = EntityInspectorTarget(
            entityType: "domain",
            domain: "alpha.example.test",
            sourceRoute: .audit,
            sourceIntent: .rolling(preset: "6h"),
            sourceZoom: ExplicitRange(startTs: 1_700_000_000, endTs: 1_700_003_600),
            sourceAnchorTs: 1_700_043_200,
            sourceFilter: HistoryDimensionFilter(scope: .direct, protocolFilter: "tcp")
        )
        let targetB = EntityInspectorTarget(
            entityType: "domain",
            domain: "beta.example.test",
            sourceRoute: .audit,
            sourceIntent: .rolling(preset: "6h"),
            sourceZoom: ExplicitRange(startTs: 1_700_000_000, endTs: 1_700_003_600),
            sourceAnchorTs: 1_700_043_200,
            sourceFilter: HistoryDimensionFilter(scope: .direct, protocolFilter: "tcp")
        )

        // Open A (stalls), then immediately open B (completes)
        _ = store.open(targetA, windowGeneration: 1, privacyGeneration: 0)
        try await Task.sleep(nanoseconds: 25_000_000)
        let taskB = store.open(targetB, windowGeneration: 1, privacyGeneration: 0)
        await taskB.value
        XCTAssertEqual(store.profile?.domain, "beta.example.test")
        XCTAssertEqual(store.profile?.driftSlots.count, 12, "Must preserve actual driftSlots count rather than assuming 24")

        // Now resolve stale A last -> UI MUST remain strictly B!
        gate.contA?.resume(returning: Self.makeProfile(name: "alpha.example.test", slotCount: 6))
        try await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(store.profile?.domain, "beta.example.test")

        // Toggle 24h mode: sends rolling/24h, clears local zoom, keeps sourceFilter intact!
        let t24 = store.setUse24hMode(true)
        await t24?.value
        let req24 = try XCTUnwrap(mock.entityProfileCalls.last)
        XCTAssertEqual(req24.intent, .rolling(preset: "24h"))
        XCTAssertNil(req24.zoom)
        XCTAssertEqual(req24.filter.trafficScope, "direct")
        XCTAssertEqual(store.profile?.driftSlots.count, 48)

        // Toggle 24h back off -> restores exact source 6h intent and zoom!
        let tRestore = store.setUse24hMode(false)
        await tRestore?.value
        let reqRestored = try XCTUnwrap(mock.entityProfileCalls.last)
        XCTAssertEqual(reqRestored.intent, .rolling(preset: "6h"))
        XCTAssertEqual(reqRestored.zoom, ExplicitRange(startTs: 1_700_000_000, endTs: 1_700_003_600))
        XCTAssertEqual(store.profile?.driftSlots.count, 12)

        store.clear()
        XCTAssertNil(store.profile)
        XCTAssertNil(store.target)
    }

    @MainActor
    func testAudit51ItemCrossPagePaginationScopeOverrideAndReturnContextPreservation() async throws {
        let mock = MockPicoTrafficService()
        let all51: [MatchFallbackAuditItemDto] = (1...51).map { (i: Int) -> MatchFallbackAuditItemDto in
            let bytes = UInt64(10_000 - i)
            return MatchFallbackAuditItemDto(
                domain: String(format: "host-%02d.example.test", i),
                isIp: false,
                ipClass: nil,
                matchBytes: bytes,
                domainTotalBytes: bytes,
                matchShare: 1.0,
                proxyBytes: bytes,
                directBytes: 0,
                tcpBytes: bytes,
                udpBytes: 0,
                connCount: 1,
                dominantProxyType: 1,
                topAppId: 1,
                topAppName: "Safari",
                topAppKey: "Safari",
                topAppIcon: nil,
                topAppShare: 1.0,
                topChain: "Proxy > HK-01",
                topExit: "HK-01",
                topEntryGroup: "Proxy"
            )
        }

        mock.onRoutingAudit = { req in
            let tab = AuditTabKind.normalize(req.auditTab)
            switch tab {
            case .matchFallback:
                let start = Int(req.offset)
                let slice = start < all51.count ? Array(all51[start..<min(all51.count, start + Int(req.limit))]) : []
                return RoutingAuditResponse(
                    auditTab: req.auditTab,
                    range: Self.makeRangeMeta(),
                    semanticsV2Ts: nil,
                    crossesSemanticsCutoff: false,
                    scopeIgnoredForAudit: false,
                    totalCount: 51,
                    hasMore: start + slice.count < 51,
                    splitItems: [],
                    matchItems: slice,
                    ipUnknown: nil
                )
            case .splitRoute:
                return RoutingAuditResponse(
                    auditTab: req.auditTab,
                    range: Self.makeRangeMeta(),
                    semanticsV2Ts: 1_699_000_000,
                    crossesSemanticsCutoff: true,
                    scopeIgnoredForAudit: true,
                    totalCount: 1,
                    hasMore: false,
                    splitItems: [
                        SplitRouteAuditItemDto(
                            domain: "mixed.example.test",
                            totalBytes: 2_000,
                            proxyBytes: 1_500,
                            directBytes: 500,
                            minorBytes: 500,
                            minorShare: 0.25,
                            concurrentSplit: true,
                            proxyTcpBytes: 1_500,
                            proxyUdpBytes: 0,
                            directTcpBytes: 500,
                            directUdpBytes: 0,
                            topAppId: 1,
                            topAppName: "Safari",
                            topAppKey: "Safari",
                            topAppIcon: nil,
                            entryGroups: ["Proxy"]
                        )
                    ],
                    matchItems: [],
                    ipUnknown: nil
                )
            case .ipAndUnknown:
                return RoutingAuditResponse(
                    auditTab: req.auditTab,
                    range: Self.makeRangeMeta(),
                    semanticsV2Ts: nil,
                    crossesSemanticsCutoff: false,
                    scopeIgnoredForAudit: false,
                    totalCount: 0,
                    hasMore: false,
                    splitItems: [],
                    matchItems: [],
                    ipUnknown: IpAndUnknownAuditDto()
                )
            }
        }

        mock.onRoutingAuditDetail = { params in
            if case .splitPaths(let dom, .direct) = params.detail, dom == "fail.example.test" {
                throw PicoFFIError.business(code: "detail_boom")
            }
            return AuditDetailResponse(
                totalCount: 60,
                members: [],
                targets: [],
                paths: [
                    AuditPathBriefDto(ruleFull: "MATCH", chainFull: "Proxy > HK-01", exitNode: "HK-01", totalBytes: 1_500, tcpBytes: 1_500, udpBytes: 0)
                ]
            )
        }

        let clock = FixedPicoClock(unixSec: 1_700_043_200)
        let auditStore = RoutingAuditStore(service: mock, clock: clock)
        auditStore.filterState = TrafficFilterState(scope: .direct, protocolFilter: "tcp")
        auditStore.minMixPercent = 25
        auditStore.activate(windowGeneration: 1, pageActivationSeq: 1, privacyGeneration: 0)
        try await Task.sleep(nanoseconds: 30_000_000)

        // Non-split tab MUST force minMixPercent == 0 in request
        XCTAssertEqual(mock.auditCalls.last?.minMixPercent, 0)

        // Switch to MATCH tab: 51 items across 2 pages (50 + 1), zero duplicates, shared anchorTs
        auditStore.selectTab(.matchFallback)
        try await Task.sleep(nanoseconds: 40_000_000)
        let page1Domains = auditStore.response?.matchItems.map(\.domain) ?? []
        let page1Anchor = mock.auditCalls.last?.anchorTs
        XCTAssertEqual(page1Domains.count, 50)
        XCTAssertEqual(auditStore.response?.hasMore, true)

        // Advance clock before turning page — pagination MUST reuse page1Anchor!
        clock.advance(by: 120)
        await auditStore.goToPage(offset: 50).value
        let page2Domains = auditStore.response?.matchItems.map(\.domain) ?? []
        XCTAssertEqual(page2Domains.count, 1)
        XCTAssertEqual(page2Domains[0], "host-51.example.test")
        XCTAssertTrue(Set(page1Domains).isDisjoint(with: Set(page2Domains)))
        XCTAssertEqual(mock.auditCalls.last?.anchorTs, page1Anchor)

        // MATCH tab MUST NEVER send detail requests
        auditStore.toggleDetail(.unknownApp)
        XCTAssertTrue(mock.auditDetailCalls.isEmpty)

        // Switch to split_route: forces proxy_and_direct, sends minMixPercent=25, disables single-side scope
        auditStore.selectTab(.splitRoute)
        try await Task.sleep(nanoseconds: 40_000_000)
        let splitReq = try XCTUnwrap(mock.auditCalls.last)
        XCTAssertTrue(auditStore.isScopeDisabledForSplitTab)
        XCTAssertEqual(splitReq.filter.trafficScope, "proxy_and_direct")
        XCTAssertEqual(splitReq.minMixPercent, 25)
        let splitAnchor = splitReq.anchorTs

        // Expand detail: reuses exact splitAnchor and overrides inner offset/limit <= 50
        let detail = AuditDetail.splitPaths(domain: "mixed.example.test", side: .proxy)
        auditStore.toggleDetail(detail)
        try await Task.sleep(nanoseconds: 40_000_000)
        let detailCall = try XCTUnwrap(mock.auditDetailCalls.last)
        XCTAssertEqual(detailCall.request.anchorTs, splitAnchor)
        XCTAssertEqual(detailCall.request.limit, 50)
        XCTAssertEqual(auditStore.expandedDetails[RoutingAuditStore.detailKey(for: detail)]?.hasMore, true)

        // Detail error isolates to failing row only
        let failDetail = AuditDetail.splitPaths(domain: "fail.example.test", side: .direct)
        auditStore.toggleDetail(failDetail)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertNotNil(auditStore.expandedDetails[RoutingAuditStore.detailKey(for: failDetail)]?.error)
        XCTAssertNil(auditStore.expandedDetails[RoutingAuditStore.detailKey(for: detail)]?.error)

        // Leave split_route -> restores previous scope (.direct)
        auditStore.selectTab(.ipAndUnknown)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertFalse(auditStore.isScopeDisabledForSplitTab)
        XCTAssertEqual(auditStore.filterState.scope, .direct)

        // Audit -> Inspector -> Filter in Overview -> Return preserves Audit controls & Overview session
        let workspace = WorkspaceStore()
        let sessionStore = WindowSessionStore()
        let overviewStore = OverviewStore(service: mock, clock: clock)
        overviewStore.intent = .rolling(preset: "1h")
        let inspectorStore = EntityProfileStore(service: mock, clock: clock)
        mock.onEntityProfile = { req in Self.makeProfile(name: req.domain ?? "mixed.example.test", slotCount: 12) }

        auditStore.selectTab(.matchFallback)
        try await Task.sleep(nanoseconds: 30_000_000)
        auditStore.search = "host-51"
        await auditStore.goToPage(offset: 50).value
        workspace.activeRoute = .audit

        let target = auditStore.makeInspectorTarget(entityType: "domain", domain: "host-51.example.test")
        await inspectorStore.open(target, windowGeneration: 1, privacyGeneration: 0).value
        inspectorStore.filterInOverview(workspace: workspace, overviewStore: overviewStore, sessionStore: sessionStore)

        XCTAssertEqual(workspace.activeRoute, .overview)
        XCTAssertEqual(overviewStore.filterState.chips.map(\.stableKey), ["host-51.example.test"])
        let ret = try XCTUnwrap(workspace.returnContext)
        XCTAssertEqual(ret.sourceRoute, .audit)
        XCTAssertEqual(ret.previousOverviewSession.overviewRangeIntent, .rolling(preset: "1h"))

        // Audit store retained its exact tab, search, and page offset across the round-trip!
        XCTAssertEqual(auditStore.activeTab, .matchFallback)
        XCTAssertEqual(auditStore.search, "host-51")
        XCTAssertEqual(auditStore.offset, 50)

        auditStore.deactivate()
    }
}
