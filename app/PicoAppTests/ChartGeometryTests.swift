import AppKit
import Foundation
import PicoCoreKit
import SwiftUI
import XCTest

/// T03 · Chart Geometry, Scale, Spline, Coverage Strip & WaveStore Tests
final class ChartGeometryTests: XCTestCase {
    // MARK: - Symlog & Binary-Nice Linear Scale

    func testSymlogAnchorsAndBinaryLinearNiceSteps() {
        XCTAssertEqual(ChartScaleMath.toSymlog(0), 0.0, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(512), 0.5, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(1024), 1.0, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(10 * 1024), 2.0, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(100 * 1024), 3.0, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(1024 * 1024), 4.0, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(1_073_741_824), 7.0, accuracy: 1e-9)
        XCTAssertEqual(ChartScaleMath.toSymlog(1_099_511_627_776), 10.0, accuracy: 1e-9)

        // Binary-nice linear top & ticks
        XCTAssertEqual(ChartScaleMath.computeBinaryLinearTop(maxBytes: 0), 4096)
        XCTAssertEqual(ChartScaleMath.computeBinaryLinearTop(maxBytes: 100 * 1024), 200 * 1024)
        let ticks = ChartScaleMath.binaryLinearTicks(topBytes: 4096)
        XCTAssertEqual(ticks, [0, 1024, 2048, 3072, 4096])
    }

    // MARK: - Fritsch–Carlson Monotonicity (Zero Overshoot / Negative Dips)

    func testFritschCarlsonSplineNeverOvershootsAcrossPathologicalPatterns() {
        let baselineY: CGFloat = 200
        let minY: CGFloat = 10

        let patterns: [[CGFloat]] = [
            // All zero (baseline)
            [200, 200, 200, 200, 200],
            // Single point
            [120],
            // Two points
            [200, 30],
            // Sharp spike surrounded by zeros
            [200, 200, 20, 200, 200],
            // Plateau
            [200, 50, 50, 50, 200],
            // Alternating high/low
            [200, 25, 195, 20, 200, 30],
        ]

        for ys in patterns {
            let pts = ys.enumerated().map { idx, y in CGPoint(x: CGFloat(idx) * 20, y: y) }
            let paths = ChartSplineBuilder.buildSegmentedPaths(
                segments: [pts],
                baselineY: baselineY,
                minY: minY,
                withFill: true
            )
            XCTAssertEqual(paths.count, 1)
            XCTAssertNotNil(paths[0].fill)

            let expectedMin = ys.min()!
            let expectedMax = ys.max()!
            if let bounds = ChartSplineBuilder.sampleMonotoneSegmentYBounds(points: pts) {
                XCTAssertGreaterThanOrEqual(bounds.minY, expectedMin - 0.01, "Spline overshot upward on \(ys)")
                XCTAssertLessThanOrEqual(bounds.maxY, expectedMax + 0.01, "Spline dipped below baseline on \(ys)")
            }
        }
    }

    // MARK: - 720-Bucket Segmentation, Dual Axes, Compare Masks & Hit Testing

    func test720BucketSeriesGapSegmentationDualAxesAndHitTesting() {
        let startTs: Int64 = 1_700_000_000
        let step: Int64 = 60
        var points: [TrafficSeriesPoint] = []
        points.reserveCapacity(720)

        for i in 0..<720 {
            let s = startTs + Int64(i) * step
            let e = s + step
            // Leading gap: 0..<5 uncollected 0
            // Collected zeros: 5..<15
            // Isolated single point: 20 (15..<20 uncollected, 21..<25 unknown)
            // Main active segment: 25..<700 (with asymmetric down >> up)
            // Partial bucket with real bytes: 700
            // Trailing uncollected: 701..<710
            // Future: 710..<720
            let state: BucketCoverageState
            let down: UInt64
            let up: UInt64
            if i < 5 {
                state = .uncollected; down = 0; up = 0
            } else if i < 15 {
                state = .collected; down = 0; up = 0
            } else if i < 20 {
                state = .uncollected; down = 0; up = 0
            } else if i == 20 {
                state = .collected; down = 500_000; up = 1_000
            } else if i < 25 {
                state = .unknown; down = 0; up = 0
            } else if i < 700 {
                state = .collected; down = UInt64(10_000 * (i % 50 + 1)); up = UInt64(500 * (i % 10 + 1))
            } else if i == 700 {
                state = .partial; down = 42_000; up = 700
            } else if i < 710 {
                state = .uncollected; down = 0; up = 0
            } else {
                state = .future; down = 0; up = 0
            }

            let comparable = (i >= 30 && i < 100) || (i >= 200 && i < 300)
            points.append(
                TrafficSeriesPoint(
                    startTs: s,
                    endTs: e,
                    downBytes: down,
                    upBytes: up,
                    state: state,
                    reason: state.isCollected ? nil : state.rawValue,
                    compareTs: comparable ? s - 86_400 : nil,
                    compareDown: comparable ? 8_000 : nil,
                    compareUp: comparable ? 200 : nil,
                    compareComparable: comparable
                )
            )
        }

        let series = TrafficChartSeries(
            points: points,
            isRatePerSecond: false,
            bucketSec: step,
            effectiveStartTs: startTs,
            effectiveEndTs: startTs + 720 * step,
            earliestTs: startTs + 5 * step,
            hasCompareSeries: true
        )

        let layout = ChartPlotLayout(
            canvasSize: CGSize(width: 900, height: 240),
            series: series,
            scaleMode: .symlog,
            showCompare: true
        )

        // Verify left (Down) and right (Up) axes scale independently (down >> up)
        XCTAssertGreaterThan(layout.downSymlogMax, layout.upSymlogMax)

        // Verify exact gap segmentation:
        // Seg 1: collected zeros [5..<15] (10 points)
        // Seg 2: isolated point [20] (1 point)
        // Seg 3: active + partial [25...700] (676 points)
        // Trailing uncollected + future excluded!
        let segs = layout.buildPointSegments(series: series, showCompare: true)
        XCTAssertEqual(segs.down.count, 3)
        XCTAssertEqual(segs.down[0].count, 10)
        XCTAssertEqual(segs.down[1].count, 1)
        XCTAssertEqual(segs.down[2].count, 676)

        // Compare series cleanly splits into 2 comparable spans ([30..<100]=70 and [200..<300]=100)
        XCTAssertEqual(segs.cmpDown.count, 2)
        XCTAssertEqual(segs.cmpDown[0].count, 70)
        XCTAssertEqual(segs.cmpDown[1].count, 100)

        // First & last bucket hit testing across different widths (including narrow widths where 1 bucket < 0.5pt)
        for width: CGFloat in [420, 900, 1440] {
            let l = ChartPlotLayout(canvasSize: CGSize(width: width, height: 220), series: series, scaleMode: .symlog, showCompare: true)
            let firstHit = l.hitBucketIndex(atX: l.xForBucketCenter(series.points[0]), in: series)
            let lastHit = l.hitBucketIndex(atX: l.xForBucketCenter(series.points[719]), in: series)
            XCTAssertEqual(firstHit, 0)
            XCTAssertEqual(lastHit, 719)
            XCTAssertEqual(l.hitBucketIndex(atX: l.plotRect.minX, in: series), 0)
            XCTAssertEqual(l.hitBucketIndex(atX: l.plotRect.maxX, in: series), 719)
        }
    }

    // MARK: - Coverage Bar: Short Gaps Do Not Shift Subsequent Spans

    func testCoverageBarTwoShortGapsInsidePartialBucketPreserveExactAlignment() {
        let t0: Int64 = 1_700_000_000
        // Single 1-hour bucket [t0, t0+3600) marked partial, with two distinct 30s gaps inside coverage.segments
        let segs: [CoverageDetailSegment] = [
            CoverageDetailSegment(startTs: t0, endTs: t0 + 900, state: .active),
            CoverageDetailSegment(startTs: t0 + 900, endTs: t0 + 930, state: .paused, reason: "paused"),
            CoverageDetailSegment(startTs: t0 + 930, endTs: t0 + 1800, state: .active),
            CoverageDetailSegment(startTs: t0 + 1800, endTs: t0 + 1830, state: .disconnected, reason: "disconnected"),
            CoverageDetailSegment(startTs: t0 + 1830, endTs: t0 + 3600, state: .active),
        ]
        let summary = CoverageSummaryDto(
            totalSec: 3600,
            activeSec: 3540,
            estimatedSec: 0,
            partialSec: 0,
            pausedSec: 30,
            disconnectedSec: 30,
            missingSec: 60,
            unknownSec: 0,
            credibleForCompare: true,
            archivedPrecision: "exact",
            quality: "partial",
            segments: segs,
            segmentsTruncated: false
        )
        XCTAssertEqual(summary.coveredSec, 3540)

        let series = TrafficChartSeries(
            points: [
                TrafficSeriesPoint(startTs: t0, endTs: t0 + 3600, downBytes: 1000, upBytes: 200, state: .partial),
            ],
            isRatePerSecond: false,
            bucketSec: 3600,
            effectiveStartTs: t0,
            effectiveEndTs: t0 + 3600,
            coverageSummary: summary
        )

        let spans = CoverageBarEngine.computeSpans(for: series)
        XCTAssertEqual(spans.count, 5)
        XCTAssertEqual(spans[0].state, .collected)
        XCTAssertEqual(spans[1].state, .uncollected)
        XCTAssertEqual(spans[2].state, .collected)
        XCTAssertEqual(spans[3].state, .uncollected)
        XCTAssertEqual(spans[4].state, .collected)

        // Exact fractional origins: gap 1 starts at 0.25, gap 2 starts at 0.50
        XCTAssertEqual(spans[1].leftFraction, 0.25, accuracy: 1e-6)
        XCTAssertEqual(spans[3].leftFraction, 0.50, accuracy: 1e-6)

        // Applying minimum visual gap width (2pt) on a 100pt strip must NOT push span[3] past x=50pt!
        let strip = CGRect(x: 0, y: 0, width: 100, height: 8)
        let r1 = spans[1].visualRect(in: strip, minGapWidthPt: 2.0)
        let r3 = spans[3].visualRect(in: strip, minGapWidthPt: 2.0)
        XCTAssertEqual(r1.minX, 25.0, accuracy: 1e-4)
        XCTAssertEqual(r1.width, 2.0, accuracy: 1e-4)
        XCTAssertEqual(r3.minX, 50.0, accuracy: 1e-4)
    }

    // MARK: - Pointer Gesture Thresholds, Reverse Drag & Focus Active Range

    func testPointerGestureThresholdsAndReverseDragZoom() {
        let t0: Int64 = 1_700_000_000
        let points = (0..<60).map { i in
            TrafficSeriesPoint(
                startTs: t0 + Int64(i) * 60,
                endTs: t0 + Int64(i + 1) * 60,
                downBytes: i >= 50 ? 10_000 : 0,
                upBytes: 0,
                state: i >= 50 ? .collected : .uncollected
            )
        }
        let series = TrafficChartSeries(
            points: points,
            isRatePerSecond: false,
            bucketSec: 60,
            effectiveStartTs: t0,
            effectiveEndTs: t0 + 3600
        )
        let layout = ChartPlotLayout(
            canvasSize: CGSize(width: 716, height: 220), // plot width = 600pt (10pt/min)
            series: series,
            scaleMode: .symlog,
            showCompare: false
        )

        // 1. Click (dx <= 8pt) -> lockBucket ONLY
        let click = layout.classifyPointerGesture(startX: layout.plotRect.minX + 100, endX: layout.plotRect.minX + 106, in: series)
        if case .lockBucket(let ts) = click {
            XCTAssertEqual(ts, t0 + 600)
        } else {
            XCTFail("Expected lockBucket, got \(click)")
        }

        // 2. Dead-zone (8 < dx <= 12) -> none
        let dead = layout.classifyPointerGesture(startX: layout.plotRect.minX + 100, endX: layout.plotRect.minX + 110, in: series)
        XCTAssertEqual(dead, .none)

        // 3. Reversed drag (right-to-left > 12pt) -> sorted zoom range
        let rev = layout.classifyPointerGesture(startX: layout.plotRect.minX + 300, endX: layout.plotRect.minX + 150, in: series)
        if case .zoom(let range) = rev {
            XCTAssertLessThan(range.startTs, range.endTs)
            XCTAssertEqual(range.startTs, t0 + 900)
            XCTAssertEqual(range.endTs, t0 + 1800)
        } else {
            XCTFail("Expected zoom range on reversed drag, got \(rev)")
        }

        // 4. Focus Active Range detects compressed active data at end of 1h window
        let focus = ChartPlotLayout.computeFocusActiveRange(for: series, plotWidthPt: 600)
        XCTAssertNotNil(focus)
        XCTAssertGreaterThan(focus!.startTs, t0)
        XCTAssertEqual(focus!.endTs, t0 + 3600)
    }

    // MARK: - WaveStore Stream Ordering, Stale Guard, Gap Breaking & Resync

    @MainActor
    func testWaveStoreHistoryMergeJumpBreakStaleGuardAndResync() async throws {
        let mock = MockPicoTrafficService()
        final class AtomicCounter: @unchecked Sendable {
            private let lock = NSLock()
            private var value = 0
            func next() -> Int {
                lock.lock()
                defer { lock.unlock() }
                value += 1
                return value
            }
        }
        let counter = AtomicCounter()
        mock.onSubscribeWave = { includeHistory, subId in
            let callIndex = counter.next()
            return AsyncStream { cont in
                if callIndex == 1 {
                    XCTAssertTrue(includeHistory)
                    // 1. Initial history with down=[900, 0] and up=[7, 0] + same-second tick updating 101
                    let initPayload = WaveSubInit(
                        subId: subId,
                        initial: RealtimeWaveTickJSON(ts: 101, upRate: 11, downRate: 950, connected: true),
                        history: WaveHistoryTuple(timestamps: [100, 101], downRates: [900, 0], upRates: [7, 0])
                    )
                    cont.yield(.initialized(initPayload))
                    // 2. Collected zero at 102 (stays continuous!)
                    cont.yield(.tick(PicoWaveTick(ts: 102, upRate: 0, downRate: 0, todayProxyUp: 0, todayProxyDown: 0, todayDirectUp: 0, todayDirectDown: 0, activeConns: 0, coreMemoryBytes: 0, connected: true, backendMode: .rule, findProcessOff: false)))
                    // 3. Real second jump to 105 (breaks segment!)
                    cont.yield(.tick(PicoWaveTick(ts: 105, upRate: 5, downRate: 50, todayProxyUp: 0, todayProxyDown: 0, todayDirectUp: 0, todayDirectDown: 0, activeConns: 2, coreMemoryBytes: 0, connected: true, backendMode: .rule, findProcessOff: false)))
                    // 4. Stale tick (103 < 105) must NOT overwrite latest
                    cont.yield(.tick(PicoWaveTick(ts: 103, upRate: 999, downRate: 999, todayProxyUp: 0, todayProxyDown: 0, todayDirectUp: 0, todayDirectDown: 0, activeConns: 99, coreMemoryBytes: 0, connected: true, backendMode: .rule, findProcessOff: false)))
                    // 5. Overflow triggers automatic resync with includeHistory: true
                    cont.yield(.resyncRequired(droppedCount: 5))
                    cont.finish()
                } else {
                    XCTAssertTrue(includeHistory)
                    cont.yield(.tick(PicoWaveTick(ts: 106, upRate: 1, downRate: 2, todayProxyUp: 0, todayProxyDown: 0, todayDirectUp: 0, todayDirectDown: 0, activeConns: 1, coreMemoryBytes: 0, connected: true, backendMode: .rule, findProcessOff: false)))
                    cont.finish()
                }
            }
        }

        let store = WaveStore(service: mock)
        store.start(includeHistory: true)
        try await Task.sleep(nanoseconds: 80_000_000)

        XCTAssertEqual(store.resyncCount, 1)
        XCTAssertGreaterThanOrEqual(mock.unsubscribedIds.count, 2)
        XCTAssertEqual(store.latestTick?.ts, 106)
        XCTAssertEqual(store.points.first?.downRate, 900)
        XCTAssertEqual(store.points.first?.upRate, 7)
        // Timestamp 101 took latest valid value from initial tick (950/11)
        XCTAssertEqual(store.points.first(where: { $0.ts == 101 })?.downRate, 950)
        XCTAssertEqual(store.points.first(where: { $0.ts == 101 })?.upRate, 11)
        // Stale 103 was ignored; jump 102 -> 105 produced 2 continuous segments
        XCTAssertNil(store.points.first(where: { $0.ts == 103 }))
        XCTAssertEqual(store.continuousSegments.count, 2)
        XCTAssertEqual(store.continuousSegments[0].map(\.ts), [100, 101, 102])
        XCTAssertEqual(store.continuousSegments[1].map(\.ts), [105, 106])

        store.stop()
        XCTAssertFalse(store.isSubscribed)
        XCTAssertNil(store.activeSubId)
    }

    // MARK: - Offscreen Render Smoke Test (1x & 2x)

    @MainActor
    func testOffscreenRenderChartAt1xAnd2x() {
        let t0: Int64 = 1_700_000_000
        var pts: [TrafficSeriesPoint] = []
        for i in 0..<30 {
            let s = t0 + Int64(i) * 60
            let e = t0 + Int64(i + 1) * 60
            let state: BucketCoverageState = i == 15 ? .uncollected : .collected
            pts.append(
                TrafficSeriesPoint(
                    startTs: s,
                    endTs: e,
                    downBytes: UInt64(i * 4096),
                    upBytes: UInt64(i * 512),
                    state: state
                )
            )
        }
        let series = TrafficChartSeries(
            points: pts,
            isRatePerSecond: false,
            bucketSec: 60,
            effectiveStartTs: t0,
            effectiveEndTs: t0 + 1800
        )

        for scale: CGFloat in [1.0, 2.0] {
            let view = TimeSeriesChartView(series: series, scaleMode: .symlog, language: "en")
                .frame(width: 640, height: 260)
                .environment(\.picoTheme, PicoThemePalette.resolve(mode: "dark", systemDark: true))
            let renderer = ImageRenderer(content: view)
            renderer.scale = scale
            XCTAssertNotNil(renderer.cgImage, "Offscreen render failed at \(scale)x")
        }
    }
}
