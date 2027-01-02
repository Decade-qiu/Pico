import AppKit
import Foundation
import PicoCoreKit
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
}
