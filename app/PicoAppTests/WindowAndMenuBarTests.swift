import AppKit
import Foundation
@testable import PicoCoreKit
import XCTest

@MainActor
final class WindowAndMenuBarTests: XCTestCase {
    private func makeDummyIcon() -> NSImage {
        let img = NSImage(size: NSSize(width: 22, height: 22))
        img.lockFocus()
        NSColor.black.setFill()
        NSRect(x: 4, y: 4, width: 14, height: 14).fill()
        img.unlockFocus()
        img.isTemplate = true
        return img
    }

    func testF07MenuBarOffscreenRenderingAndHitTestingMatchesFixture() throws {
        let root = ABILayoutAndCapabilityTests.repoRoot()
        let data = try Data(contentsOf: root.appendingPathComponent("tests/fixtures/f07-menubar-layout.json"))
        let fixture = try JSONDecoder().decode(JSONValue.self, from: data)
        guard let cases = fixture["layoutCases"]?.arrayValue else {
            XCTFail("Missing layoutCases in f07-menubar-layout.json")
            return
        }

        let icon = makeDummyIcon()
        for scale in [CGFloat(1.0), CGFloat(2.0)] {
            for item in cases {
                let name = item["name"]?.stringValue ?? "unnamed"
                let screenW = CGFloat(item["screenWidth"]?.uint64Value ?? 1920)
                let auxW = CGFloat(item["auxiliaryTopRightWidth"]?.uint64Value ?? 0)
                let showIcon = item["showIcon"]?.boolValue ?? false
                let expectedCount = Int(item["expectedCount"]?.uint64Value ?? 0)
                let expectedCompact = item["expectedCompact"]?.boolValue ?? false
                let expectedWidth = CGFloat(item["expectedTotalWidth"]?.uint64Value ?? 0)

                let rawParts = item["parts"]?.arrayValue ?? []
                let parts: [MenuMetricColumn] = rawParts.map { p in
                    MenuMetricColumn(
                        index: Int(p["index"]?.uint64Value ?? 0),
                        caption: p["caption"]?.stringValue ?? "",
                        value: p["value"]?.stringValue ?? "",
                        width: UInt32(p["width"]?.uint64Value ?? 36),
                        shortWidth: UInt32(p["shortWidth"]?.uint64Value ?? 31)
                    )
                }

                let renderer = StatusItemRenderer()
                let res = renderer.render(
                    parts: parts,
                    summaryLabel: "CPU 20% · MEM 76%",
                    showIcon: showIcon,
                    baseIcon: icon,
                    screenMetrics: StatusBarScreenMetrics(
                        screenWidth: screenW,
                        auxiliaryTopRightWidth: auxW,
                        backingScaleFactor: scale
                    )
                )

                XCTAssertEqual(res.regions.count, expectedCount, "\(name) @\(scale)x count mismatch")
                XCTAssertEqual(res.compact, expectedCompact, "\(name) @\(scale)x compact mismatch")
                XCTAssertEqual(res.totalWidth, expectedWidth, accuracy: 0.01, "\(name) @\(scale)x width mismatch")

                if expectedCount > 0 {
                    XCTAssertNotNil(res.image, "\(name) @\(scale)x image missing")
                    XCTAssertTrue(res.image?.isTemplate == true)
                    if let rep = res.image?.representations.first as? NSBitmapImageRep {
                        XCTAssertEqual(rep.pixelsWide, Int(round(expectedWidth * scale)))
                        XCTAssertEqual(rep.pixelsHigh, Int(round(22.0 * scale)))
                    } else {
                        XCTFail("\(name) @\(scale)x missing bitmap rep")
                    }

                    // Hit-testing: icon area returns -1 when showIcon is true
                    if showIcon {
                        XCTAssertEqual(renderer.hitTest(pointX: 10), -1, "\(name) icon hit should return -1")
                    }
                    // Each rendered region center hits its exact metric index
                    for region in res.regions {
                        let mid = region.startX + region.width / 2.0
                        XCTAssertEqual(
                            renderer.hitTest(pointX: mid),
                            region.part.index,
                            "\(name) hit test at \(mid) mismatch"
                        )
                    }
                } else {
                    XCTAssertEqual(res.accessibilityLabel, "Pico")
                }

                // Second identical render must hit cache (changed == false)
                let res2 = renderer.render(
                    parts: parts,
                    summaryLabel: "CPU 20% · MEM 76%",
                    showIcon: showIcon,
                    baseIcon: icon,
                    screenMetrics: StatusBarScreenMetrics(
                        screenWidth: screenW,
                        auxiliaryTopRightWidth: auxW,
                        backingScaleFactor: scale
                    )
                )
                XCTAssertFalse(res2.changed, "\(name) @\(scale)x identical render should be cached")
            }
        }
    }

    func testRestoreFitsNewScreenAndKeepsTitlebarVisible() {
        let visible = NSRect(x: -1200, y: 40, width: 1200, height: 780)
        let previous = NSRect(x: 420, y: 30, width: 1500, height: 960)
        XCTAssertEqual(PicoWindowLayout.fit(previous, in: visible), visible)
        let inside = NSRect(x: -1136, y: 50, width: 1024, height: 640)
        XCTAssertEqual(PicoWindowLayout.fit(inside, in: visible), inside)
    }

    func test20RoundWindowCloseReopenLifecycleAndControlsOnlyRestore() async throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-win-test-\(UUID().uuidString)", isDirectory: true)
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

        // Verify isolated login item never mutates real SMAppService
        let loginSnap = model.loginItemController.applyDesired(true)
        XCTAssertTrue(loginSnap.simulated)
        XCTAssertEqual(loginSnap.authState, .simulatedEnabled)

        let coordinator = WindowCoordinator(model: model)

        for round in 1...20 {
            let page = round % 2 == 0 ? "proxies" : "overview"
            coordinator.showMainWindow(navigateTo: page)
            XCTAssertEqual(coordinator.windowGeneration, UInt64(2 * round - 1))
            XCTAssertEqual(model.activePage, page)
            XCTAssertTrue(coordinator.isWindowReady)

            let window = try XCTUnwrap(coordinator.window)
            if round == 1 {
                XCTAssertEqual(window.frame.size, PicoWindowLayout.initialSize)
                let content = try XCTUnwrap(window.contentView)
                let frameView = try XCTUnwrap(content.superview)
                for collapsed in [false, true] {
                    if model.workspaceStore.isSidebarCollapsed != collapsed { model.workspaceStore.toggleSidebar() }
                    content.layoutSubtreeIfNeeded()
                    let center = NSPoint(x: model.workspaceStore.sidebarToggleX + PicoWindowLayout.toggleSize / 2,
                                         y: window.frame.height - PicoWindowLayout.toolbarHeight / 2)
                    let hit = try XCTUnwrap(frameView.hitTest(center))
                    XCTAssertTrue(hit === content || hit.isDescendant(of: content), "Title bar intercepted toggle: \(type(of: hit))")
                }
                model.workspaceStore.toggleSidebar()

                let pages = try XCTUnwrap(coordinator.pages)
                let main = MainWindowView(model: model, coordinator: coordinator, pages: pages)
                let search = CommandPaletteStore(service: MockPicoTrafficService(), debounceMs: 500)
                search.open(privacyGeneration: 0, privacyMode: false)
                search.updateQuery("example.invalid", privacyMode: false)
                let action = try XCTUnwrap(search.submission(language: "en", privacyMode: false, inAudit: false))
                main.handleCommandPaletteAction(action)
                XCTAssertEqual(pages.overviewStore.filterState.toDimensionFilter().includeKeywords, ["example.invalid"])
                coordinator.switchPage(to: .audit)
                main.handleCommandPaletteAction(action)
                XCTAssertEqual(pages.routingAuditStore.search, "example.invalid")
                coordinator.switchPage(to: .overview)
                search.close()
            }
            let zoom = try XCTUnwrap(window.standardWindowButton(.zoomButton))
            let zoomFrame = zoom.convert(zoom.bounds, to: nil)
            XCTAssertGreaterThanOrEqual(model.workspaceStore.sidebarToggleX - zoomFrame.maxX, PicoWindowLayout.toggleGap)
            XCTAssertEqual(window.frame.height - zoomFrame.midY, PicoWindowLayout.toolbarHeight / 2, accuracy: 1)
            let frame = NSRect(x: 60, y: 40, width: 960 + CGFloat(round), height: 620 + CGFloat(round))
            window.setFrame(frame, display: false)

            // Subscribe to wave stream & open log view inside window session
            let wave = try await model.client.subscribeRealtimeWave(includeHistory: false)
            coordinator.trackStream(subId: wave.subId)
            if let logBatch = try await model.client.openLogView() {
                coordinator.trackLogView(viewId: logBatch.cursor.view)
                _ = try await model.client.controlLogs(cursor: logBatch.cursor, action: .start)
            }

            // Close window -> must invalidate generation, tear down streams, close logs
            coordinator.handleWindowDidClose()
            XCTAssertNil(coordinator.window)
            XCTAssertEqual(coordinator.activeTrackedStreamCount(), 0)
            try await Task.sleep(nanoseconds: 25_000_000)

            // Reopen without explicit navigation -> controls restored, logs remain OFF
            coordinator.showMainWindow(navigateTo: nil)
            XCTAssertEqual(model.activePage, page)
            XCTAssertEqual(coordinator.window?.frame, frame)
            XCTAssertEqual(coordinator.pages?.overviewStore.filterState.toDimensionFilter().includeKeywords, ["example.invalid"])
            if let reopenedLog = try await model.client.openLogView() {
                XCTAssertEqual(reopenedLog.status, .off, "Logs must NEVER auto-resume after close/reopen")
            }
            coordinator.handleWindowDidClose()
        }

        // Wait for async unsubscribes to settle
        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline {
            let active = await model.client.activeStreamCount()
            if active == 0 { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        let activeAfter = await model.client.activeStreamCount()
        XCTAssertEqual(activeAfter, 0, "Zero leaked streams after 20 close/reopen rounds")

        // Verify explicit navigation beats restored session
        coordinator.showMainWindow(navigateTo: "system")
        XCTAssertEqual(model.activePage, "system")
        coordinator.handleWindowDidClose()

        model.stopEventLoop()
        let outcome = try await model.client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await model.client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    func testPrivacyRedactionAndBilingualParity() {
        let zh = PicoStrings(language: "zh")
        let en = PicoStrings(language: "en")
        XCTAssertEqual(Set(PicoStrings.zh.keys), Set(PicoStrings.en.keys), "zh and en keys must match 100%")
        XCTAssertEqual(zh.formatHostPort(7890, privacyMode: false), "127.0.0.1:7890")
        XCTAssertEqual(zh.formatHostPort(7890, privacyMode: true), "127.0.0.1:****")
        XCTAssertEqual(zh.redactAppName("Safari", ordinal: 1, privacyMode: true), "应用 01")
        XCTAssertEqual(en.redactAppName("Safari", ordinal: 1, privacyMode: true), "App 01")
        XCTAssertEqual(en.redactPath("/Users/alice/secret/pico", privacyMode: true), "…/pico")

        // Icon loader privacy invalidation
        let loader = AppIconLoader()
        let tmp = FileManager.default.temporaryDirectory
        XCTAssertNil(loader.icon(cacheKey: "../escape", iconsDirectory: tmp, privacyMode: false))
        loader.invalidateForPrivacyToggle()
        XCTAssertEqual(loader.privacyGeneration, 1)
    }

    func testT11TwentyRoundsWithRealPageStoresBlurHideRevealCloseAndShutdownVeto() async throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-t11-realpages-\(UUID().uuidString)", isDirectory: true)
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
        _ = try await model.client.compactDatabase()

        let coordinator = WindowCoordinator(model: model)

        for round in 1...20 {
            // 1. Open on Overview -> WaveStore + OverviewStore start cleanly
            coordinator.showMainWindow(navigateTo: "overview")
            let pages = try XCTUnwrap(coordinator.pages)
            pages.overviewStore.intent = .rolling(preset: round % 2 == 0 ? "6h" : "12h")
            try await Task.sleep(nanoseconds: 25_000_000)
            XCTAssertTrue(pages.waveStore.isSubscribed, "Round \(round): WaveStore must subscribe on Overview")
            let waveSubOnOverview = pages.waveStore.activeSubId

            // 2. Switch Overview -> Connections -> shared WaveStore hands off without duplicate subId
            coordinator.switchPage(to: .connections)
            try await Task.sleep(nanoseconds: 25_000_000)
            XCTAssertTrue(pages.waveStore.isSubscribed, "Round \(round): WaveStore stays active on Connections")
            if let waveSubOnOverview, let waveSubOnConns = pages.waveStore.activeSubId {
                XCTAssertEqual(waveSubOnOverview, waveSubOnConns, "WaveStore must hand off single subId across Overview <-> Connections")
            }

            // 3. Blur while visible -> streams remain active
            coordinator.handleWindowBlurredWhileVisible()
            XCTAssertTrue(pages.waveStore.isSubscribed, "Blur while visible keeps active wave stream")

            // 4. Switch to Audit -> ConnectionsStore stops, single window-scoped WaveStore remains active for sidebar telemetry
            coordinator.switchPage(to: .audit)
            pages.routingAuditStore.activeTab = .matchFallback
            XCTAssertTrue(pages.waveStore.isSubscribed, "Single window WaveStore keeps sidebar live telemetry active while visible")
            XCTAssertNil(pages.connectionsStore.activeStreamId, "Leaving Connections stops ConnectionsStore subscription")

            // 5. Switch to Logs -> start capture, then Hide -> tracked streams hit 0 immediately & logs detach
            coordinator.switchPage(to: .logs)
            try await Task.sleep(nanoseconds: 20_000_000)
            pages.logsStore.sendControl(.start)
            try await Task.sleep(nanoseconds: 20_000_000)

            coordinator.handleAppHiddenOrWindowMiniaturized()
            XCTAssertEqual(coordinator.activeTrackedStreamCount(), 0, "Hide must clear tracked streams immediately")
            XCTAssertTrue(pages.logsStore.allRows.isEmpty, "Hide must clear Swift log rows and detach view")

            // 6. Reveal -> re-subscribes on demand, then Close -> tracked streams == 0 immediately
            coordinator.handleBecomeVisibleAndFocused()
            try await Task.sleep(nanoseconds: 20_000_000)
            coordinator.handleWindowDidClose()
            XCTAssertEqual(coordinator.activeTrackedStreamCount(), 0, "Close must clear tracked streams immediately")
            XCTAssertNil(coordinator.pages)
            XCTAssertNil(coordinator.window)

            // 7. Reopen without explicit navigation -> allowlisted controls restored, logs are strictly OFF & empty
            coordinator.showMainWindow(navigateTo: nil)
            let reopenedPages = try XCTUnwrap(coordinator.pages)
            XCTAssertEqual(reopenedPages.routingAuditStore.activeTab, .matchFallback)
            XCTAssertEqual(reopenedPages.overviewStore.intent, .rolling(preset: round % 2 == 0 ? "6h" : "12h"))
            try await Task.sleep(nanoseconds: 25_000_000)
            XCTAssertEqual(reopenedPages.logsStore.status, .off, "Round \(round): Reopen after close must start Logs OFF")
            XCTAssertTrue(reopenedPages.logsStore.allRows.isEmpty)
            coordinator.handleWindowDidClose()
            XCTAssertEqual(coordinator.activeTrackedStreamCount(), 0)
        }

        // Verify Shutdown Veto routes strictly to Repair (beats explicit navigation & session!)
        model.shutdownVetoReason = "simulated_sysproxy_restore_failed"
        coordinator.showMainWindow(navigateTo: "overview")
        XCTAssertEqual(model.workspaceStore.activeRoute, .repair, "Shutdown veto must force route to .repair")
        XCTAssertEqual(model.activePage, "repair")
        model.shutdownVetoReason = nil
        coordinator.handleWindowDidClose()

        // Wait for async unsubscribes and pending requests to settle to zero
        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline {
            let subs = await model.client.activeStreamCount()
            let pending = await model.client.pendingRequestCount()
            if subs == 0 && pending == 0 { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        let finalSubs = await model.client.activeStreamCount()
        let finalPending = await model.client.pendingRequestCount()
        XCTAssertEqual(finalSubs, 0, "Zero leaked streams after 20 real-page-store rounds")
        XCTAssertEqual(finalPending, 0, "Zero pending requests after settle")
        XCTAssertNotNil(model.traySnapshot, "Menu bar tray summary remains alive after window close")

        model.stopEventLoop()
        let outcome = try await model.client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await model.client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }
}
