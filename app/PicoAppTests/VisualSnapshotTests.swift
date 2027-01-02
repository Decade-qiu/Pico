import AppKit
import Foundation
import SwiftUI
import XCTest
@testable import PicoCoreKit

/// Offscreen visual regression & opacity test for all rebuilt 1:1 Pico pages.
/// Verifies:
/// 1. Right-hand detail canvas renders 100% opaque (`alpha == 255`) in BOTH Dark & Light modes
///    so the desktop/windows behind Pico NEVER bleed through behind cards.
/// 2. Dark mode paints dark `surfaceCanvas` and Light mode paints light `surfaceCanvas`.
/// 3. Optional `PICO_VISUAL_SNAPSHOT_DIR` env var dumps 2x PNG snapshots of Overview (Dark EN,
///    Tall Dark EN, Light ZH), Routing Audit, Connections, and Logs for pixel-by-pixel inspection.
final class VisualSnapshotTests: XCTestCase {
    @MainActor
    func testRebuilt1to1PagesRenderOpaqueCanvasInDarkAndLightModes() async throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-visual-test-\(UUID().uuidString)", isDirectory: true)
        let prod = base.appendingPathComponent("prod", isDirectory: true)
        let iso = base.appendingPathComponent("iso", isDirectory: true)
        try FileManager.default.createDirectory(at: prod, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: iso, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let geo = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent("core/resources/geo")

        let model = PicoAppModel()
        let initRes = try await model.client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        model.bootstrap(with: initRes)
        try await model.client.startBackground()
        var darkEnSettings = initRes.settings
        darkEnSettings.language = "en"
        darkEnSettings.appearanceMode = "dark"
        darkEnSettings.themeId = "native"
        darkEnSettings.vibrancy = "off"
        model.applySettings(darkEnSettings, forceAppearanceRefresh: true, forceLanguageRefresh: true)

        var lightZhSettings = darkEnSettings
        lightZhSettings.language = "zh"
        lightZhSettings.appearanceMode = "light"

        let mock = Self.buildRealisticMockService()
        let clock = FixedPicoClock(unixSec: 1_735_813_000)
        let coordinator = WindowCoordinator(model: model)
        coordinator.showMainWindow(navigateTo: "overview")
        let pages = WindowPagesController(model: model, coordinator: coordinator, service: mock, clock: clock)
        model.workspaceStore.activeRoute = PicoRoute.overview

        // Populate all 4 stores synchronously via mock service
        let winGen = coordinator.windowGeneration
        pages.waveStore.start()
        pages.overviewStore.activate(windowGeneration: winGen, pageActivationSeq: 1, privacyGeneration: 0, refreshSec: 60)
        pages.routingAuditStore.activate(windowGeneration: winGen, pageActivationSeq: 1, privacyGeneration: 0)
        pages.connectionsStore.onTrackStream = { _ in true }
        pages.connectionsStore.activate(coreGeneration: 1)
        pages.logsStore.activate(privacyMode: false)

        // Let async mock tasks deliver snapshots
        try await Task.sleep(nanoseconds: 180_000_000)

        let outDir = ProcessInfo.processInfo.environment["PICO_VISUAL_SNAPSHOT_DIR"]
            .flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0, isDirectory: true) }
        if let outDir {
            try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
        }

        // 1. Dark EN — Overview (standard + tall showing all 3 ranking tiers)
        model.applySettings(darkEnSettings, forceAppearanceRefresh: true, forceLanguageRefresh: true)
        model.workspaceStore.activeRoute = PicoRoute.overview
        let ovDark = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: NSSize(width: 1160, height: 900),
            dark: true
        )
        assertOpaqueRightCanvas(ovDark, expectDark: true, label: "Overview Dark EN")
        if let outDir { try savePNG(ovDark, to: outDir.appendingPathComponent("1-overview-dark-en.png")) }

        model.workspaceStore.toggleSidebar()
        let compact = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: PicoWindowLayout.minimumSize, dark: true
        )
        assertOpaqueRightCanvas(compact, expectDark: true, label: "Collapsed at minimum window size")
        if let outDir { try savePNG(compact, to: outDir.appendingPathComponent("1-overview-collapsed.png")) }
        model.workspaceStore.toggleSidebar()

        let ovTall = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: NSSize(width: 1160, height: 1552),
            dark: true
        )
        assertOpaqueRightCanvas(ovTall, expectDark: true, label: "Overview Tall Dark EN")
        if let outDir { try savePNG(ovTall, to: outDir.appendingPathComponent("1-overview-tall-dark-en.png")) }

        // 2. Light ZH — Overview (verifies opaque light canvas + Chinese localization)
        model.applySettings(lightZhSettings, forceAppearanceRefresh: true, forceLanguageRefresh: true)
        let ovLight = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: NSSize(width: 1160, height: 900),
            dark: false
        )
        assertOpaqueRightCanvas(ovLight, expectDark: false, label: "Overview Light ZH")
        if let outDir { try savePNG(ovLight, to: outDir.appendingPathComponent("1-overview-light-zh.png")) }

        // Switch back to Dark EN for Audit, Connections, Logs
        model.applySettings(darkEnSettings, forceAppearanceRefresh: true, forceLanguageRefresh: true)

        // 3. Routing Audit
        model.workspaceStore.activeRoute = PicoRoute.audit
        let auditDark = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: NSSize(width: 1160, height: 900),
            dark: true
        )
        assertOpaqueRightCanvas(auditDark, expectDark: true, label: "Routing Audit Dark EN")
        if let outDir { try savePNG(auditDark, to: outDir.appendingPathComponent("2-audit-dark-en.png")) }

        // 4. Connections
        model.workspaceStore.activeRoute = PicoRoute.connections
        let connDark = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: NSSize(width: 1160, height: 900),
            dark: true
        )
        assertOpaqueRightCanvas(connDark, expectDark: true, label: "Connections Dark EN")
        if let outDir { try savePNG(connDark, to: outDir.appendingPathComponent("3-connections-dark-en.png")) }

        // 5. Logs
        model.workspaceStore.activeRoute = PicoRoute.logs
        let logsDark = await renderSnapshot(
            MainWindowView(model: model, coordinator: coordinator, pages: pages),
            size: NSSize(width: 1160, height: 900),
            dark: true
        )
        assertOpaqueRightCanvas(logsDark, expectDark: true, label: "Logs Dark EN")
        if let outDir { try savePNG(logsDark, to: outDir.appendingPathComponent("4-logs-dark-en.png")) }

        model.workspaceStore.activeRoute = .settings
        for tab in SettingsTab.allCases {
            model.sessionStore.updateSession { $0.settingsTab = tab.rawValue }
            let shot = await renderSnapshot(
                MainWindowView(model: model, coordinator: coordinator, pages: pages),
                size: PicoWindowLayout.initialSize, dark: true
            )
            assertOpaqueRightCanvas(shot, expectDark: true, label: "Settings \(tab.rawValue)")
            if let outDir { try savePNG(shot, to: outDir.appendingPathComponent("5-\(tab.rawValue).png")) }
        }

        if let outDir {
            for route in [PicoRoute.audit, .connections, .settings] {
                model.workspaceStore.activeRoute = route
                let shot = await renderSnapshot(
                    MainWindowView(model: model, coordinator: coordinator, pages: pages),
                    size: PicoWindowLayout.minimumSize, dark: true
                )
                try savePNG(shot, to: outDir.appendingPathComponent("compact-\(route.rawValue).png"))
            }
            model.workspaceStore.activeRoute = .overview
            model.workspaceStore.isCommandPalettePresented = true
            let palette = await renderSnapshot(
                MainWindowView(model: model, coordinator: coordinator, pages: pages),
                size: PicoWindowLayout.initialSize, dark: true
            )
            try savePNG(palette, to: outDir.appendingPathComponent("overview-palette.png"))
            model.workspaceStore.isCommandPalettePresented = false
        }

        XCTAssertNil(model.bannerError, "Settings resources should load in the isolated core")

        // Teardown cleanly
        pages.teardown()
        coordinator.handleWindowDidClose()
        model.stopEventLoop()
        let outcome = try await model.client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await model.client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    // MARK: - Offscreen 2x Renderer & Pixel Assertions

    @MainActor
    private func renderSnapshot<V: View>(_ view: V, size: NSSize, dark: Bool) async -> NSBitmapImageRep {
        let appearance = NSAppearance(named: dark ? .darkAqua : .aqua)!
        let hosting = NSHostingView(rootView: view)
        hosting.sizingOptions = []
        hosting.frame = NSRect(origin: .zero, size: size)
        hosting.appearance = appearance

        let win = NSWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.appearance = appearance
        win.contentView = hosting
        hosting.layoutSubtreeIfNeeded()
        win.layoutIfNeeded()
        try? await Task.sleep(for: .milliseconds(120))
        hosting.layoutSubtreeIfNeeded()

        let scale = 2
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: Int(size.width) * scale,
            pixelsHigh: Int(size.height) * scale,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        )!
        rep.size = size
        hosting.cacheDisplay(in: hosting.bounds, to: rep)
        return rep
    }

    private func assertOpaqueRightCanvas(_ rep: NSBitmapImageRep, expectDark: Bool, label: String) {
        let w = rep.pixelsWide
        let h = rep.pixelsHigh
        XCTAssertGreaterThan(w, 1000, "\(label): expected 2x pixel width")
        XCTAssertGreaterThan(h, 800, "\(label): expected 2x pixel height")

        // Sample grid across right-hand main canvas (x from 260pt to 1220pt -> 520px to 2440px)
        var minAlpha: CGFloat = 1.0
        var lumaSum: Double = 0
        var lumaSqSum: Double = 0
        var count = 0

        for x in stride(from: 520, to: min(w - 40, 2440), by: 80) {
            for y in stride(from: 40, to: h - 40, by: 80) {
                if let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) {
                    minAlpha = min(minAlpha, c.alphaComponent)
                    let luma = (0.299 * c.redComponent + 0.587 * c.greenComponent + 0.114 * c.blueComponent) * 255.0
                    lumaSum += luma
                    lumaSqSum += luma * luma
                    count += 1
                }
            }
        }

        XCTAssertGreaterThan(count, 20, "\(label): sampled points")
        XCTAssertGreaterThanOrEqual(minAlpha, 0.99, "\(label): right canvas MUST be 100% opaque (no desktop bleed-through)")

        // Sample topbar canvas pixel (unobstructed top edge of right topbar: x=1100px, y=14px)
        if let topColor = rep.colorAt(x: 1100, y: 14)?.usingColorSpace(.deviceRGB) {
            let topLuma = (0.299 * topColor.redComponent + 0.587 * topColor.greenComponent + 0.114 * topColor.blueComponent) * 255.0
            if expectDark {
                XCTAssertLessThan(topLuma, 60.0, "\(label): dark mode topbar canvas should be dark, got luma=\(topLuma)")
            } else {
                XCTAssertGreaterThan(topLuma, 220.0, "\(label): light mode topbar canvas should be light, got luma=\(topLuma)")
            }
        }

        let mean = lumaSum / Double(count)
        let variance = (lumaSqSum / Double(count)) - mean * mean
        XCTAssertGreaterThan(variance, 8.0, "\(label): rendered frame should have real UI contrast, not flat fill")
    }

    private func savePNG(_ rep: NSBitmapImageRep, to url: URL) throws {
        guard let data = rep.representation(using: .png, properties: [:]) else {
            XCTFail("Failed to encode PNG for \(url.lastPathComponent)")
            return
        }
        try data.write(to: url)
    }

    // MARK: - Synthetic Realistic Mock Dataset (Zero Personal Data)

    private static func buildRealisticMockService() -> MockPicoTrafficService {
        let mock = MockPicoTrafficService()
        let endTs: Int64 = 1_735_813_000
        let startTs: Int64 = endTs - 12 * 3600

        // 1. Wave stream (60 ticks)
        mock.onSubscribeWave = { _, subId in
            AsyncStream { cont in
                let histTs = (0..<60).map { endTs - Int64(59 - $0) }
                let histDown: [UInt64] = (0..<60).map { i in
                    let base: UInt64 = (i % 13 == 0) ? 740_000 : (i % 5 == 0 ? 96_000 : 8_400)
                    return base + UInt64((i * 1337) % 12_000)
                }
                let histUp: [UInt64] = (0..<60).map { i in
                    let base: UInt64 = (i % 11 == 0) ? 88_000 : (i % 4 == 0 ? 18_500 : 3_200)
                    return base + UInt64((i * 733) % 4_000)
                }
                cont.yield(.initialized(WaveSubInit(
                    subId: subId,
                    initial: RealtimeWaveTickJSON(
                        ts: endTs,
                        upRate: 5_670,
                        downRate: 3_727,
                        todayProxyUp: 13_900_000,
                        todayProxyDown: 92_800_000,
                        todayDirectUp: 1_200_000,
                        todayDirectDown: 4_600_000,
                        activeConns: 60,
                        coreMemoryBytes: 42_500_000,
                        connected: true,
                        backendMode: "rule",
                        findProcessOff: false
                    ),
                    history: WaveHistoryTuple(timestamps: histTs, downRates: histDown, upRates: histUp)
                )))
                cont.yield(.tick(PicoWaveTick(
                    ts: endTs,
                    upRate: 5_670,
                    downRate: 3_727,
                    todayProxyUp: 13_900_000,
                    todayProxyDown: 92_800_000,
                    todayDirectUp: 1_200_000,
                    todayDirectDown: 4_600_000,
                    activeConns: 60,
                    coreMemoryBytes: 42_500_000,
                    connected: true,
                    backendMode: .rule,
                    findProcessOff: false
                )))
            }
        }

        // 2. History Overview (12h, 144 buckets of 5m, with 1 short uncollected gap)
        mock.onHistoryOverview = { _ in
            let bucketSec: Int64 = 300
            let n = 144
            var ts: [Int64] = []
            var ends: [Int64] = []
            var down: [UInt64] = []
            var up: [UInt64] = []
            var states: [BucketCoverageState] = []
            var reasons: [String?] = []
            for i in 0..<n {
                let bStart = startTs + Int64(i) * bucketSec
                ts.append(bStart)
                ends.append(bStart + bucketSec)
                if i >= 62 && i < 65 {
                    down.append(0)
                    up.append(0)
                    states.append(.uncollected)
                    reasons.append("sampling_gap")
                } else {
                    let wave = sin(Double(i) * 0.24) * 0.5 + 0.5
                    let burst: UInt64 = (i % 19 == 0) ? 14_500_000 : 0
                    down.append(UInt64(180_000 + wave * 2_400_000) + burst)
                    up.append(UInt64(42_000 + wave * 420_000) + burst / 6)
                    states.append(.collected)
                    reasons.append(nil)
                }
            }
            let apps = [
                DeltaRankItem(id: 1, stableKey: "app-editor", key: "app-editor", name: "Code Editor", upBytes: 12_800_000, downBytes: 80_200_000, totalBytes: 93_000_000, connCount: 540, childCount: 3, share: 0.871),
                DeltaRankItem(id: 2, stableKey: "app-browser", key: "app-browser", name: "Web Browser", upBytes: 980_000, downBytes: 11_720_000, totalBytes: 12_700_000, connCount: 280, childCount: 2, share: 0.119),
                DeltaRankItem(id: 3, stableKey: "app-terminal", key: "app-terminal", name: "Terminal", upBytes: 110_000, downBytes: 424_000, totalBytes: 534_000, connCount: 114, childCount: 2, share: 0.005),
                DeltaRankItem(id: 4, stableKey: "app-git", key: "app-git", name: "Git Client", upBytes: 48_000, downBytes: 217_000, totalBytes: 265_000, connCount: 72, childCount: 0, share: 0.003),
                DeltaRankItem(id: 5, stableKey: "app-chat", key: "app-chat", name: "Messenger", upBytes: 12_000, downBytes: 63_000, totalBytes: 75_000, connCount: 41, childCount: 0, share: 0.001),
            ]
            let domains = [
                DeltaRankItem(id: 11, stableKey: "api.example.com", key: "api.example.com", name: "api.example.com", upBytes: 11_200_000, downBytes: 59_100_000, totalBytes: 70_300_000, connCount: 412, childCount: 4, share: 0.659),
                DeltaRankItem(id: 12, stableKey: "cdn.example.net", key: "cdn.example.net", name: "cdn.example.net", upBytes: 1_500_000, downBytes: 15_100_000, totalBytes: 16_600_000, connCount: 185, childCount: 2, share: 0.155),
                DeltaRankItem(id: 13, stableKey: "assets.example.org", key: "assets.example.org", name: "assets.example.org", upBytes: 900_000, downBytes: 15_000_000, totalBytes: 15_900_000, connCount: 140, childCount: 3, share: 0.149),
                DeltaRankItem(id: 14, stableKey: "repo.example.dev", key: "repo.example.dev", name: "repo.example.dev", upBytes: 250_000, downBytes: 1_770_000, totalBytes: 2_020_000, connCount: 98, childCount: 2, share: 0.019),
                DeltaRankItem(id: 15, stableKey: "sync.example.io", key: "sync.example.io", name: "sync.example.io", upBytes: 120_000, downBytes: 858_000, totalBytes: 978_000, connCount: 64, childCount: 0, share: 0.009),
            ]
            let rules = [
                DeltaRankItem(id: 21, stableKey: "RULE-SET,ai", key: "RULE-SET,ai", name: "RULE-SET,ai-services", targetGroup: "AI Group", upBytes: 11_400_000, downBytes: 63_400_000, totalBytes: 74_800_000, connCount: 448, share: 0.701),
                DeltaRankItem(id: 22, stableKey: "MATCH", key: "MATCH", name: "MATCH", targetGroup: "Proxy Pool", upBytes: 2_100_000, downBytes: 28_900_000, totalBytes: 31_000_000, connCount: 381, share: 0.290),
                DeltaRankItem(id: 23, stableKey: "RULE-SET,dev", key: "RULE-SET,dev", name: "RULE-SET,developer", targetGroup: "Dev Group", upBytes: 220_000, downBytes: 780_000, totalBytes: 1_000_000, connCount: 110, share: 0.009),
            ]
            let proxies = [
                DeltaRankItem(id: 31, stableKey: "US-Edge-01", key: "US-Edge-01", name: "US-Edge-01", subLabel: "AI Group", upBytes: 11_500_000, downBytes: 63_700_000, totalBytes: 75_200_000, connCount: 510, share: 0.705),
                DeltaRankItem(id: 32, stableKey: "JP-Edge-02", key: "JP-Edge-02", name: "JP-Edge-02", subLabel: "Proxy Pool", upBytes: 2_100_000, downBytes: 27_400_000, totalBytes: 29_500_000, connCount: 430, share: 0.276),
                DeltaRankItem(id: 33, stableKey: "SG-Edge-03", key: "SG-Edge-03", name: "SG-Edge-03", subLabel: "Dev Group", upBytes: 300_000, downBytes: 1_700_000, totalBytes: 2_000_000, connCount: 107, share: 0.019),
            ]
            let meta = ResolvedRangeMeta(
                requestedStartTs: startTs,
                requestedEndTs: endTs,
                effectiveStartTs: startTs,
                effectiveEndTs: endTs,
                cutoffTs: endTs,
                utcOffsetSec: 28800,
                timezoneLabel: "UTC+8",
                isFixedHistory: false,
                isClippedToNow: false,
                isZoomed: false,
                dataTier: "minute",
                bucketSec: bucketSec,
                coarsenedForBucketCap: false,
                degradedReason: nil
            )
            return HistoryOverviewSnapshot(
                range: meta,
                staleFlushTimeout: false,
                totals: PeriodTotalsDto(
                    proxyUp: 13_900_000,
                    proxyDown: 92_800_000,
                    directUp: 1_200_000,
                    directDown: 4_600_000,
                    rejectUp: 0,
                    rejectDown: 0,
                    totalConns: 1_047,
                    activeTotalBytes: 106_700_000
                ),
                earliestTs: startTs,
                series: WaveHistoryTuple(timestamps: ts, downRates: down, upRates: up),
                bucketEnds: ends,
                bucketStates: states,
                bucketReasons: reasons,
                coverage: CoverageSummaryDto(
                    totalSec: 43_200,
                    activeSec: 42_300,
                    pausedSec: 0,
                    missingSec: 900,
                    quality: "partial",
                    segments: [
                        CoverageDetailSegment(startTs: startTs, endTs: startTs + 62 * bucketSec, state: .active),
                        CoverageDetailSegment(startTs: startTs + 62 * bucketSec, endTs: startTs + 65 * bucketSec, state: .disconnected, reason: "sampling_gap"),
                        CoverageDetailSegment(startTs: startTs + 65 * bucketSec, endTs: endTs, state: .active),
                    ]
                ),
                compare: nil,
                apps: RankedDimensionPage(items: apps, totalCount: 16, offset: 0, limit: 8, hasMore: true, other: OtherSummaryDto(itemCount: 11, upBytes: 40_000, downBytes: 170_000, totalBytes: 210_000, connCount: 25, share: 0.002)),
                domains: RankedDimensionPage(items: domains, totalCount: 38, offset: 0, limit: 8, hasMore: true, other: OtherSummaryDto(itemCount: 33, upBytes: 150_000, downBytes: 752_000, totalBytes: 902_000, connCount: 72, share: 0.009)),
                proxies: RankedDimensionPage(items: proxies, totalCount: 3, offset: 0, limit: 8, hasMore: false, other: nil),
                rules: RankedDimensionPage(items: rules, totalCount: 3, offset: 0, limit: 8, hasMore: false, other: nil)
            )
        }

        // 3. Routing Audit (IP-Only & Unknown)
        mock.onRoutingAudit = { _ in
            let meta = ResolvedRangeMeta(
                requestedStartTs: startTs,
                requestedEndTs: endTs,
                effectiveStartTs: startTs,
                effectiveEndTs: endTs,
                cutoffTs: endTs,
                utcOffsetSec: 28800,
                timezoneLabel: "UTC+8",
                isFixedHistory: false,
                isClippedToNow: false,
                isZoomed: false,
                dataTier: "minute",
                bucketSec: 300,
                coarsenedForBucketCap: false,
                degradedReason: nil
            )
            let groups = [
                IpGroupAuditItemDto(prefix: "198.51.100.0/24", ipClass: "public", isIpv6: false, totalBytes: 2_040_000, proxyBytes: 1_960_000, directBytes: 80_000, tcpBytes: 2_040_000, udpBytes: 0, connCount: 44, ipCount: 3, topExit: "US-Edge-01", topChain: "AI Group > US-Edge-01", topAppId: 1, topAppName: "Code Editor", topAppKey: "app-editor", topAppIcon: nil),
                IpGroupAuditItemDto(prefix: "203.0.113.0/24", ipClass: "public", isIpv6: false, totalBytes: 1_720_000, proxyBytes: 0, directBytes: 1_720_000, tcpBytes: 1_650_000, udpBytes: 70_000, connCount: 28, ipCount: 2, topExit: "DIRECT", topChain: "DIRECT", topAppId: 2, topAppName: "Web Browser", topAppKey: "app-browser", topAppIcon: nil),
                IpGroupAuditItemDto(prefix: "192.0.2.0/24", ipClass: "public", isIpv6: false, totalBytes: 980_000, proxyBytes: 980_000, directBytes: 0, tcpBytes: 980_000, udpBytes: 0, connCount: 19, ipCount: 1, topExit: "JP-Edge-02", topChain: "Proxy Pool > JP-Edge-02", topAppId: 3, topAppName: "Terminal", topAppKey: "app-terminal", topAppIcon: nil),
                IpGroupAuditItemDto(prefix: "2001:db8:42::/48", ipClass: "public", isIpv6: true, totalBytes: 412_000, proxyBytes: 412_000, directBytes: 0, tcpBytes: 412_000, udpBytes: 0, connCount: 8, ipCount: 2, topExit: "SG-Edge-03", topChain: "Dev Group > SG-Edge-03", topAppId: 4, topAppName: "Git Client", topAppKey: "app-git", topAppIcon: nil),
            ]
            return RoutingAuditResponse(
                auditTab: "ip_and_unknown",
                range: meta,
                semanticsV2Ts: nil,
                crossesSemanticsCutoff: false,
                scopeIgnoredForAudit: false,
                totalCount: UInt64(groups.count),
                hasMore: false,
                splitItems: [],
                matchItems: [],
                ipUnknown: IpAndUnknownAuditDto(
                    hiddenPrivateIpCount: 6,
                    hiddenPrivateIpBytes: 245_000,
                    ipGroups: groups,
                    unknownApp: nil,
                    unknownRouting: nil
                )
            )
        }

        // 4. Connections Stream
        mock.onSubscribeConns = { _, _ in
            AsyncStream { cont in
                let items: [LiveConnItem] = [
                    LiveConnItem(id: "c1", appName: "Code Editor", rawProcess: "editor-helper", iconCache: nil, target: "api.example.com:443", rule: "RULE-SET,ai-services", exitNode: "US-Edge-01", chain: "AI Group > US-Edge-01", isProxy: true, protocolName: "tcp", startTs: endTs - 120, upRate: 2_210, downRate: 48_500, upBytes: 1_240_000, downBytes: 18_400_000, closedTs: nil),
                    LiveConnItem(id: "c2", appName: "Web Browser", rawProcess: "browser-net", iconCache: nil, target: "cdn.example.net:443", rule: "MATCH", exitNode: "JP-Edge-02", chain: "Proxy Pool > JP-Edge-02", isProxy: true, protocolName: "tcp", startTs: endTs - 45, upRate: 840, downRate: 14_200, upBytes: 180_000, downBytes: 4_850_000, closedTs: nil),
                    LiveConnItem(id: "c3", appName: "Terminal", rawProcess: "ssh", iconCache: nil, target: "repo.example.dev:443", rule: "RULE-SET,developer", exitNode: "SG-Edge-03", chain: "Dev Group > SG-Edge-03", isProxy: true, protocolName: "tcp", startTs: endTs - 310, upRate: 1_120, downRate: 3_400, upBytes: 420_000, downBytes: 1_900_000, closedTs: nil),
                    LiveConnItem(id: "c4", appName: "Messenger", rawProcess: "messenger-core", iconCache: nil, target: "sync.example.io:443", rule: "DOMAIN-SUFFIX,example.io", exitNode: "DIRECT", chain: "DIRECT", isProxy: false, protocolName: "udp", startTs: endTs - 880, upRate: 120, downRate: 340, upBytes: 98_000, downBytes: 245_000, closedTs: nil),
                ]
                cont.yield(.snapshot(items))
            }
        }

        // 5. Logs Pull Session
        mock.onOpenLogView = {
            let entries: [LogEntry] = [
                LogEntry(seq: 1, time: (endTs - 30) * 1000, level: "info", kind: "core", payload: "[TCP] 127.0.0.1:52104 --> api.example.com:443 match RuleSet(ai-services) using AI Group[US-Edge-01]", reason: nil),
                LogEntry(seq: 2, time: (endTs - 24) * 1000, level: "info", kind: "core", payload: "[TCP] 127.0.0.1:52118 --> cdn.example.net:443 match Match using Proxy Pool[JP-Edge-02]", reason: nil),
                LogEntry(seq: 3, time: (endTs - 18) * 1000, level: "warning", kind: "core", payload: "[DNS] upstream probe timeout for assets.example.org, retrying fallback resolver", reason: nil),
                LogEntry(seq: 4, time: (endTs - 12) * 1000, level: "info", kind: "core", payload: "[UDP] 127.0.0.1:61240 --> sync.example.io:443 match DomainSuffix(example.io) using DIRECT", reason: nil),
                LogEntry(seq: 5, time: (endTs - 5) * 1000, level: "error", kind: "core", payload: "[TCP] dial US-Edge-01 (198.51.100.12:443) error: connection reset by peer", reason: nil),
            ]
            return LogBatch(
                cursor: LogCursor(epoch: 1, view: 1, revision: 1, seq: 5),
                status: .live,
                first: 1,
                snapshot: true,
                dropped: 0,
                truncated: 0,
                entries: entries
            )
        }
        mock.onNextLogBatch = { _ in
            try await Task.sleep(nanoseconds: 10_000_000_000)
            return nil
        }

        return mock
    }
}
