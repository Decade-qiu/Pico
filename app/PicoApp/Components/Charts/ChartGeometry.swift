import CoreGraphics
import Foundation
import SwiftUI

// MARK: - Immutable Chart Input Models

public enum ChartScaleMode: String, Codable, Sendable, Equatable, CaseIterable {
    case symlog
    case linear
}

public enum ChartValidationError: Error, Sendable, Equatable {
    case mismatchedColumnLengths
    case nonMonotonicTimestamps
    case invalidBucketBounds
    case mismatchedCompareSeries
}

public struct TrafficSeriesPoint: Sendable, Equatable, Identifiable {
    public var id: Int64 { startTs }
    public let startTs: Int64
    public let endTs: Int64
    public let downBytes: UInt64
    public let upBytes: UInt64
    public let state: BucketCoverageState
    public let reason: String?
    public let compareTs: Int64?
    public let compareDown: UInt64?
    public let compareUp: UInt64?
    public let compareComparable: Bool

    public init(
        startTs: Int64,
        endTs: Int64,
        downBytes: UInt64,
        upBytes: UInt64,
        state: BucketCoverageState,
        reason: String? = nil,
        compareTs: Int64? = nil,
        compareDown: UInt64? = nil,
        compareUp: UInt64? = nil,
        compareComparable: Bool = false
    ) {
        self.startTs = startTs
        self.endTs = endTs
        self.downBytes = downBytes
        self.upBytes = upBytes
        self.state = state
        self.reason = reason
        self.compareTs = compareTs
        self.compareDown = compareDown
        self.compareUp = compareUp
        self.compareComparable = compareComparable
    }

    /// True if this bucket belongs to a plotted continuous segment rather than a gap.
    /// Collected zero values stay continuous; `.future` and zero-byte `.unknown`/`.uncollected` break the line.
    public var isPlottable: Bool {
        switch state {
        case .future:
            return false
        case .collected, .estimated, .partial:
            return true
        case .uncollected, .unknown:
            return downBytes > 0 || upBytes > 0
        }
    }

    public var isComparePlottable: Bool {
        compareComparable && compareDown != nil && compareUp != nil
    }
}

public struct TrafficChartSeries: Sendable, Equatable {
    public let points: [TrafficSeriesPoint]
    public let isRatePerSecond: Bool
    public let bucketSec: Int64
    public let effectiveStartTs: Int64
    public let effectiveEndTs: Int64
    public let earliestTs: Int64?
    public let coverageSummary: CoverageSummaryDto?
    public let hasCompareSeries: Bool

    public init(
        points: [TrafficSeriesPoint],
        isRatePerSecond: Bool,
        bucketSec: Int64,
        effectiveStartTs: Int64,
        effectiveEndTs: Int64,
        earliestTs: Int64? = nil,
        coverageSummary: CoverageSummaryDto? = nil,
        hasCompareSeries: Bool = false
    ) {
        self.points = points
        self.isRatePerSecond = isRatePerSecond
        self.bucketSec = max(1, bucketSec)
        self.effectiveStartTs = effectiveStartTs
        self.effectiveEndTs = effectiveEndTs
        self.earliestTs = earliestTs
        self.coverageSummary = coverageSummary
        self.hasCompareSeries = hasCompareSeries
    }

    /// Validates and adapts a `HistoryOverviewSnapshot` without silently truncating mismatched columns.
    public static func from(history: HistoryOverviewSnapshot) -> Result<TrafficChartSeries, ChartValidationError> {
        let ts = history.series.timestamps
        let dn = history.series.downRates
        let up = history.series.upRates
        let n = ts.count

        guard dn.count == n,
              up.count == n,
              history.bucketEnds.count == n,
              history.bucketStates.count == n,
              history.bucketReasons.count == n
        else {
            return .failure(.mismatchedColumnLengths)
        }

        if let cmp = history.compare?.series {
            guard cmp.isLengthConsistent, cmp.timestamps.count == n else {
                return .failure(.mismatchedCompareSeries)
            }
        }

        var points: [TrafficSeriesPoint] = []
        points.reserveCapacity(n)
        let cmp = history.compare?.series

        for i in 0..<n {
            if i > 0 && ts[i] < ts[i - 1] {
                return .failure(.nonMonotonicTimestamps)
            }
            if history.bucketEnds[i] < ts[i] {
                return .failure(.invalidBucketBounds)
            }
            points.append(
                TrafficSeriesPoint(
                    startTs: ts[i],
                    endTs: history.bucketEnds[i],
                    downBytes: dn[i],
                    upBytes: up[i],
                    state: history.bucketStates[i],
                    reason: history.bucketReasons[i],
                    compareTs: cmp?.timestamps[i],
                    compareDown: cmp?.down[i],
                    compareUp: cmp?.up[i],
                    compareComparable: cmp?.comparableMask[i] ?? false
                )
            )
        }

        return .success(
            TrafficChartSeries(
                points: points,
                isRatePerSecond: history.range.dataTier == "second" && history.range.bucketSec == 1,
                bucketSec: history.range.bucketSec,
                effectiveStartTs: history.range.effectiveStartTs,
                effectiveEndTs: history.range.effectiveEndTs,
                earliestTs: history.earliestTs,
                coverageSummary: history.coverage,
                hasCompareSeries: cmp != nil
            )
        )
    }

    /// Validates and adapts a live `OverviewSnapshot` (`1m` or `5m`).
    public static func from(live: OverviewSnapshot, isOneMinute: Bool) -> Result<TrafficChartSeries, ChartValidationError> {
        let ts = live.series.timestamps
        let dn = live.series.downRates
        let up = live.series.upRates
        let n = ts.count
        guard dn.count == n, up.count == n else {
            return .failure(.mismatchedColumnLengths)
        }
        let step = max(Int64(1), live.bucketSec)
        var points: [TrafficSeriesPoint] = []
        points.reserveCapacity(n)

        for i in 0..<n {
            if i > 0 && ts[i] < ts[i - 1] {
                return .failure(.nonMonotonicTimestamps)
            }
            let bStart = ts[i]
            let bEnd = bStart + step
            let covered = live.coverage.isEmpty
                ? (live.earliestTs.map { bEnd > $0 } ?? true)
                : live.coverage.contains { seg in seg.startTs < bEnd && seg.endTs > bStart }
            let state: BucketCoverageState = covered ? .collected : .uncollected
            points.append(
                TrafficSeriesPoint(
                    startTs: bStart,
                    endTs: bEnd,
                    downBytes: dn[i],
                    upBytes: up[i],
                    state: state,
                    reason: covered ? nil : "uncollected"
                )
            )
        }

        let startTs = points.first?.startTs ?? 0
        let endTs = points.last?.endTs ?? startTs
        let covSegs = live.coverage.map {
            CoverageDetailSegment(startTs: $0.startTs, endTs: $0.endTs, state: .active, reason: nil)
        }
        let totalSec = UInt64(max(0, endTs - startTs))
        let activeSec = live.coverage.reduce(UInt64(0)) { acc, seg in
            let s = max(seg.startTs, startTs)
            let e = min(seg.endTs, endTs)
            return acc &+ (e > s ? UInt64(e - s) : 0)
        }
        let summary = CoverageSummaryDto(
            totalSec: totalSec,
            activeSec: min(activeSec, totalSec),
            unknownSec: totalSec > activeSec ? totalSec - activeSec : 0,
            quality: activeSec >= totalSec ? "complete" : (activeSec == 0 ? "uncollected" : "partial"),
            segments: covSegs,
            segmentsTruncated: false
        )

        return .success(
            TrafficChartSeries(
                points: points,
                isRatePerSecond: isOneMinute && step == 1,
                bucketSec: step,
                effectiveStartTs: startTs,
                effectiveEndTs: endTs,
                earliestTs: live.earliestTs,
                coverageSummary: summary,
                hasCompareSeries: false
            )
        )
    }

    public func index(forBucketStartTs ts: Int64) -> Int? {
        points.firstIndex { $0.startTs == ts }
    }
}

// MARK: - Scale Math (Symlog & Binary-Nice Linear)

public enum ChartScaleMath {
    public static let symlogStopsBytes: [UInt64] = [
        0,
        1_024,
        10_240,
        102_400,
        1_048_576,
        10_485_760,
        104_857_600,
        1_073_741_824,
        10_737_418_240,
        107_374_182_400,
        1_099_511_627_776,
    ]

    public static let symlogLabels: [String] = [
        "0 B", "1 KB", "10 KB", "100 KB", "1 MB", "10 MB", "100 MB", "1 GB", "10 GB", "100 GB", "1 TB",
    ]

    public static let binaryNiceSteps: [UInt64] = [
        1, 2, 4, 5, 8, 10, 20, 25, 40, 50, 80, 100, 200, 250, 400, 500, 800, 1024,
    ]

    /// Maps `UInt64` bytes to symlog coordinate space:
    /// linear on `[0, 1024]`, then piecewise logarithmic interpolation between adjacent anchors.
    public static func toSymlog(_ bytes: UInt64) -> Double {
        if bytes == 0 { return 0 }
        let k1 = symlogStopsBytes[1]
        if bytes <= k1 {
            return Double(bytes) / Double(k1)
        }
        for i in 1..<(symlogStopsBytes.count - 1) {
            let lo = symlogStopsBytes[i]
            let hi = symlogStopsBytes[i + 1]
            if bytes <= hi {
                // Compute exact ratios (bytes / lo) and (hi / lo) using quotient + remainder
                let ratio = Double(bytes / lo) + Double(bytes % lo) / Double(lo)
                let spanRatio = Double(hi / lo) + Double(hi % lo) / Double(lo)
                return Double(i) + log(ratio) / log(spanRatio)
            }
        }
        let lastIdx = symlogStopsBytes.count - 1
        let last = symlogStopsBytes[lastIdx]
        let whole = bytes / last
        let rem = bytes % last
        let ratio = Double(whole) + Double(rem) / Double(last)
        return Double(lastIdx) + log10(max(1.0, ratio))
    }

    public static func symlogTop(maxMapped: Double, minTicks: Int = 3) -> Double {
        guard maxMapped.isFinite, maxMapped > 0 else { return Double(minTicks) }
        let ceilTick = max(Double(minTicks), ceil(maxMapped))
        return maxMapped > ceilTick - 0.12 ? ceilTick + 0.18 : ceilTick + 0.08
    }

    public static func symlogTicks(scaleMax: Double) -> [Int] {
        let maxInt = max(2, Int(floor(scaleMax + 0.001)))
        let step = maxInt > 5 ? 2 : 1
        var ticks: [Int] = []
        var v = 0
        while v <= maxInt {
            ticks.append(v)
            v += step
        }
        if ticks.last != maxInt {
            ticks.append(maxInt)
        }
        return ticks
    }

    public static func formatSymlogTick(_ idx: Int, suffix: String = "") -> String {
        guard idx >= 0 && idx < symlogLabels.count else { return "" }
        return "\(symlogLabels[idx])\(suffix)"
    }

    /// Computes clean base-1024 nice upper bound for linear mode using integer arithmetic.
    public static func computeBinaryLinearTop(maxBytes: UInt64, minFloor: UInt64 = 4096) -> UInt64 {
        // Apply ~12% headroom using integer math: maxBytes + maxBytes/8
        let padded = maxBytes.addingReportingOverflow(maxBytes / 8).overflow ? UInt64.max : maxBytes + maxBytes / 8
        let target = max(minFloor, padded)
        var unit: UInt64 = 1
        let maxUnit: UInt64 = 1_099_511_627_776 // 1 TB
        while unit < maxUnit && (target / unit) >= 1024 {
            unit *= 1024
        }
        // Ceiling division target / unit
        let scaled = (target + unit - 1) / unit
        let step = binaryNiceSteps.first { $0 >= scaled } ?? 1024
        let (res, overflow) = step.multipliedReportingOverflow(by: unit)
        return overflow ? UInt64.max : res
    }

    public static func binaryLinearTicks(topBytes: UInt64) -> [UInt64] {
        guard topBytes > 0 else { return [0] }
        let q = topBytes / 4
        return [0, q, q * 2, q * 3, topBytes]
    }

    /// Normalized `[0, 1]` Y fraction for a byte value under the given scale and axis top.
    public static func normalizedY(
        bytes: UInt64,
        mode: ChartScaleMode,
        symlogScaleMax: Double,
        linearTopBytes: UInt64
    ) -> Double {
        switch mode {
        case .symlog:
            guard symlogScaleMax > 0 else { return 0 }
            let mapped = toSymlog(bytes)
            return min(1.0, max(0.0, mapped / symlogScaleMax))
        case .linear:
            guard linearTopBytes > 0 else { return 0 }
            if bytes >= linearTopBytes { return 1.0 }
            // Use integer ratio via 10,000 fixed-point steps so giant UInt64 values stay exact
            let scaled = bytes.multipliedFullWidth(by: 1_000_000)
            let ppm = linearTopBytes.dividingFullWidth(scaled).quotient
            return min(1.0, max(0.0, Double(ppm) / 1_000_000.0))
        }
    }
}

// MARK: - Fritsch–Carlson Monotone Cubic Hermite Spline Builder

public struct SplineSegmentPaths: Sendable {
    public let stroke: Path
    public let fill: Path?
}

public enum ChartSplineBuilder {
    /// Builds monotone cubic spline paths for a series split into contiguous non-gap segments.
    /// Guarantees:
    /// - Single point draws a crisp short horizontal mark + vertical bar fill
    /// - Two points draw a straight line
    /// - 3+ points use Fritsch–Carlson clamped slopes so curves NEVER dip below baseline or overshoot peaks
    /// - Gaps NEVER connect or bridge fill across adjacent segments
    public static func buildSegmentedPaths(
        segments: [[CGPoint]],
        baselineY: CGFloat,
        minY: CGFloat,
        withFill: Bool
    ) -> [SplineSegmentPaths] {
        var result: [SplineSegmentPaths] = []
        result.reserveCapacity(segments.count)

        for pts in segments where !pts.isEmpty {
            var stroke = Path()
            var fill: Path? = withFill ? Path() : nil

            if pts.count == 1 {
                let p = pts[0]
                let half: CGFloat = 1.75
                stroke.move(to: CGPoint(x: p.x - half, y: p.y))
                stroke.addLine(to: CGPoint(x: p.x + half, y: p.y))
                if var f = fill {
                    f.move(to: CGPoint(x: p.x - half, y: p.y))
                    f.addLine(to: CGPoint(x: p.x + half, y: p.y))
                    f.addLine(to: CGPoint(x: p.x + half, y: baselineY))
                    f.addLine(to: CGPoint(x: p.x - half, y: baselineY))
                    f.closeSubpath()
                    fill = f
                }
                result.append(SplineSegmentPaths(stroke: stroke, fill: fill))
                continue
            }

            if pts.count == 2 {
                stroke.move(to: pts[0])
                stroke.addLine(to: pts[1])
                if var f = fill {
                    f.move(to: pts[0])
                    f.addLine(to: pts[1])
                    f.addLine(to: CGPoint(x: pts[1].x, y: baselineY))
                    f.addLine(to: CGPoint(x: pts[0].x, y: baselineY))
                    f.closeSubpath()
                    fill = f
                }
                result.append(SplineSegmentPaths(stroke: stroke, fill: fill))
                continue
            }

            let n = pts.count
            var dx = [Double](repeating: 0, count: n - 1)
            var m = [Double](repeating: 0, count: n - 1)
            for i in 0..<(n - 1) {
                dx[i] = max(1e-6, Double(pts[i + 1].x - pts[i].x))
                m[i] = Double(pts[i + 1].y - pts[i].y) / dx[i]
            }

            var d = [Double](repeating: 0, count: n)
            d[0] = m[0]
            d[n - 1] = m[n - 2]
            for i in 1..<(n - 1) {
                if m[i - 1] * m[i] <= 0 {
                    d[i] = 0
                } else {
                    let w1 = 2 * dx[i] + dx[i - 1]
                    let w2 = dx[i] + 2 * dx[i - 1]
                    d[i] = (w1 + w2) / (w1 / m[i - 1] + w2 / m[i])
                }
            }

            // Fritsch–Carlson radius <= 3 monotonicity clamping
            for i in 0..<(n - 1) {
                if abs(m[i]) < 1e-9 {
                    d[i] = 0
                    d[i + 1] = 0
                } else {
                    let a = d[i] / m[i]
                    let b = d[i + 1] / m[i]
                    let h = hypot(a, b)
                    if h > 3.0 {
                        let tau = 3.0 / h
                        d[i] = tau * a * m[i]
                        d[i + 1] = tau * b * m[i]
                    }
                }
            }

            stroke.move(to: pts[0])
            fill?.move(to: pts[0])

            for i in 0..<(n - 1) {
                let step = dx[i] / 3.0
                let cp1x = CGFloat(Double(pts[i].x) + step)
                let cp1y = min(baselineY, max(minY, CGFloat(Double(pts[i].y) + d[i] * step)))
                let cp2x = CGFloat(Double(pts[i + 1].x) - step)
                let cp2y = min(baselineY, max(minY, CGFloat(Double(pts[i + 1].y) - d[i + 1] * step)))
                let cp1 = CGPoint(x: cp1x, y: cp1y)
                let cp2 = CGPoint(x: cp2x, y: cp2y)
                stroke.addCurve(to: pts[i + 1], control1: cp1, control2: cp2)
                fill?.addCurve(to: pts[i + 1], control1: cp1, control2: cp2)
            }

            if var f = fill {
                f.addLine(to: CGPoint(x: pts[n - 1].x, y: baselineY))
                f.addLine(to: CGPoint(x: pts[0].x, y: baselineY))
                f.closeSubpath()
                fill = f
            }

            result.append(SplineSegmentPaths(stroke: stroke, fill: fill))
        }

        return result
    }

    /// Evaluates monotone cubic Bezier Y values at sample `t` values for strict overshoot verification.
    public static func sampleMonotoneSegmentYBounds(points: [CGPoint]) -> (minY: CGFloat, maxY: CGFloat)? {
        guard !points.isEmpty else { return nil }
        if points.count <= 2 {
            let ys = points.map(\.y)
            return (ys.min()!, ys.max()!)
        }
        let n = points.count
        var dx = [Double](repeating: 0, count: n - 1)
        var m = [Double](repeating: 0, count: n - 1)
        for i in 0..<(n - 1) {
            dx[i] = max(1e-6, Double(points[i + 1].x - points[i].x))
            m[i] = Double(points[i + 1].y - points[i].y) / dx[i]
        }
        var d = [Double](repeating: 0, count: n)
        d[0] = m[0]
        d[n - 1] = m[n - 2]
        for i in 1..<(n - 1) {
            if m[i - 1] * m[i] <= 0 {
                d[i] = 0
            } else {
                let w1 = 2 * dx[i] + dx[i - 1]
                let w2 = dx[i] + 2 * dx[i - 1]
                d[i] = (w1 + w2) / (w1 / m[i - 1] + w2 / m[i])
            }
        }
        for i in 0..<(n - 1) {
            if abs(m[i]) < 1e-9 {
                d[i] = 0
                d[i + 1] = 0
            } else {
                let a = d[i] / m[i]
                let b = d[i + 1] / m[i]
                let h = hypot(a, b)
                if h > 3.0 {
                    let tau = 3.0 / h
                    d[i] = tau * a * m[i]
                    d[i + 1] = tau * b * m[i]
                }
            }
        }
        var lo = points[0].y
        var hi = points[0].y
        for i in 0..<(n - 1) {
            let y0 = Double(points[i].y)
            let y3 = Double(points[i + 1].y)
            let step = dx[i] / 3.0
            let y1 = y0 + d[i] * step
            let y2 = y3 - d[i + 1] * step
            for s in 0...16 {
                let t = Double(s) / 16.0
                let mt = 1.0 - t
                let y = mt * mt * mt * y0 + 3 * mt * mt * t * y1 + 3 * mt * t * t * y2 + t * t * t * y3
                lo = min(lo, CGFloat(y))
                hi = max(hi, CGFloat(y))
            }
        }
        return (lo, hi)
    }
}

// MARK: - Coverage Bar Geometry & Uncollected Gap Merging

public enum BinaryBarState: String, Sendable, Equatable {
    case collected
    case uncollected
    case future
}

public struct CoverageBarRun: Sendable, Equatable {
    public let state: BinaryBarState
    public let durationSec: Int64

    public init(state: BinaryBarState, durationSec: Int64) {
        self.state = state
        self.durationSec = durationSec
    }
}

public struct CoverageBarSpan: Sendable, Equatable {
    public let state: BinaryBarState
    public let leftFraction: Double
    public let widthFraction: Double
    public let durationSec: Int64

    /// Visual rect inside a strip of width `totalWidth` applying a minimum pixel width for
    /// tiny uncollected gaps WITHOUT shifting subsequent spans' `leftFraction` origin.
    public func visualRect(in stripRect: CGRect, minGapWidthPt: CGFloat = 2.0) -> CGRect {
        let rawX = stripRect.minX + CGFloat(leftFraction) * stripRect.width
        let rawW = CGFloat(widthFraction) * stripRect.width
        let w = state == .uncollected ? max(minGapWidthPt, rawW) : max(0.5, rawW)
        let clampedW = min(w, max(0, stripRect.maxX - rawX))
        return CGRect(x: rawX, y: stripRect.minY, width: clampedW, height: stripRect.height)
    }
}

public struct MergedUncollectedSpan: Sendable, Equatable, Identifiable {
    public var id: String { "\(startTs)-\(endTs)" }
    public let startTs: Int64
    public let endTs: Int64
    public let reasons: [String]

    public var durationSec: UInt64 {
        endTs > startTs ? UInt64(endTs - startTs) : 0
    }
}

public enum CoverageBarEngine {
    /// Merges adjacent non-collected detail segments while preserving unique non-generic reasons.
    public static func mergeUncollectedSegments(_ segments: [CoverageDetailSegment]) -> [MergedUncollectedSpan] {
        var merged: [MergedUncollectedSpan] = []
        for seg in segments {
            if seg.state.isCollected || seg.endTs <= seg.startTs { continue }
            let rawReason = seg.reason?.trimmingCharacters(in: .whitespacesAndNewlines)
            let reasonKey = (rawReason?.isEmpty == false) ? rawReason! : seg.state.rawValue
            if let last = merged.last, seg.startTs <= last.endTs {
                var reasons = last.reasons
                if !reasonKey.isEmpty && !reasons.contains(reasonKey) {
                    reasons.append(reasonKey)
                }
                merged[merged.count - 1] = MergedUncollectedSpan(
                    startTs: last.startTs,
                    endTs: max(last.endTs, seg.endTs),
                    reasons: reasons
                )
            } else {
                merged.append(
                    MergedUncollectedSpan(
                        startTs: seg.startTs,
                        endTs: seg.endTs,
                        reasons: reasonKey.isEmpty ? [] : [reasonKey]
                    )
                )
            }
        }
        return merged.map { span in
            if span.reasons.count > 1 {
                let specific = span.reasons.filter { $0 != "unknown" }
                if !specific.isEmpty {
                    return MergedUncollectedSpan(startTs: span.startTs, endTs: span.endTs, reasons: specific)
                }
            }
            return span
        }
    }

    /// Computes exact coverage strip runs prioritizing `summary.segments` and falling back
    /// to bucket states ONLY for the uncovered tail when `segmentsTruncated == true`.
    public static func computeRuns(for series: TrafficChartSeries) -> [CoverageBarRun] {
        var runs: [CoverageBarRun] = []
        func append(_ state: BinaryBarState, _ dur: Int64) {
            guard dur > 0 else { return }
            if let last = runs.last, last.state == state {
                runs[runs.count - 1] = CoverageBarRun(state: state, durationSec: last.durationSec + dur)
            } else {
                runs.append(CoverageBarRun(state: state, durationSec: dur))
            }
        }

        let rangeStart = series.effectiveStartTs
        let rangeEnd = series.effectiveEndTs
        guard rangeEnd > rangeStart else { return [] }

        var cursor = rangeStart
        if let summary = series.coverageSummary, !summary.segments.isEmpty {
            for seg in summary.segments {
                let s = max(seg.startTs, rangeStart)
                let e = min(seg.endTs, rangeEnd)
                if e > s {
                    append(seg.state.isCollected ? .collected : .uncollected, e - s)
                    cursor = max(cursor, e)
                }
            }
            if !summary.segmentsTruncated {
                if series.points.last?.state == .future && rangeEnd > cursor {
                    append(.future, rangeEnd - cursor)
                }
                return runs
            }
        }

        // Fill remaining portion beyond cursor using bucket states
        for pt in series.points {
            let s = max(pt.startTs, cursor)
            let e = min(pt.endTs, rangeEnd)
            guard e > s else { continue }
            let barState: BinaryBarState
            if pt.state == .future {
                barState = .future
            } else if pt.state.isCollected {
                barState = .collected
            } else {
                barState = .uncollected
            }
            append(barState, e - s)
            cursor = max(cursor, e)
        }
        return runs
    }

    public static func computeSpans(for series: TrafficChartSeries) -> [CoverageBarSpan] {
        let runs = computeRuns(for: series)
        let total = runs.reduce(Int64(0)) { $0 + $1.durationSec }
        guard total > 0 else { return [] }
        var elapsed: Int64 = 0
        return runs.map { run in
            let left = Double(elapsed) / Double(total)
            elapsed += run.durationSec
            let width = Double(run.durationSec) / Double(total)
            return CoverageBarSpan(
                state: run.state,
                leftFraction: left,
                widthFraction: width,
                durationSec: run.durationSec
            )
        }
    }
}

// MARK: - Unified Plot Layout, Hit Testing, Gestures & Focus Active Range

public enum ChartGestureOutcome: Sendable, Equatable {
    case none
    case lockBucket(startTs: Int64)
    case zoom(ExplicitRange)
}

public struct ChartPlotLayout: Sendable, Equatable {
    public static let clickTolerancePt: CGFloat = 8
    public static let dragZoomThresholdPt: CGFloat = 12
    public static let minZoomSpanSec: Int64 = 15

    public let canvasSize: CGSize
    public let plotRect: CGRect
    public let scaleMode: ChartScaleMode
    public let downSymlogMax: Double
    public let upSymlogMax: Double
    public let downLinearTop: UInt64
    public let upLinearTop: UInt64
    public let xStartTs: Int64
    public let xEndTs: Int64

    public init(
        canvasSize: CGSize,
        series: TrafficChartSeries,
        scaleMode: ChartScaleMode,
        showCompare: Bool,
        leftAxisWidth: CGFloat = 58,
        rightAxisWidth: CGFloat = 58,
        topPadding: CGFloat = 12,
        bottomAxisHeight: CGFloat = 24
    ) {
        self.canvasSize = canvasSize
        self.scaleMode = scaleMode
        let plotW = max(1, canvasSize.width - leftAxisWidth - rightAxisWidth)
        let plotH = max(1, canvasSize.height - topPadding - bottomAxisHeight)
        self.plotRect = CGRect(x: leftAxisWidth, y: topPadding, width: plotW, height: plotH)

        var maxDown: UInt64 = 0
        var maxUp: UInt64 = 0
        for pt in series.points {
            if pt.isPlottable {
                maxDown = max(maxDown, pt.downBytes)
                maxUp = max(maxUp, pt.upBytes)
            }
            if showCompare && pt.isComparePlottable {
                if let cd = pt.compareDown { maxDown = max(maxDown, cd) }
                if let cu = pt.compareUp { maxUp = max(maxUp, cu) }
            }
        }

        self.downSymlogMax = ChartScaleMath.symlogTop(maxMapped: ChartScaleMath.toSymlog(maxDown))
        self.upSymlogMax = ChartScaleMath.symlogTop(maxMapped: ChartScaleMath.toSymlog(maxUp))
        self.downLinearTop = ChartScaleMath.computeBinaryLinearTop(maxBytes: maxDown)
        self.upLinearTop = ChartScaleMath.computeBinaryLinearTop(maxBytes: maxUp)

        let firstStart = series.points.first?.startTs ?? series.effectiveStartTs
        let lastEnd = series.points.last?.endTs ?? max(firstStart + 1, series.effectiveEndTs)
        self.xStartTs = firstStart
        self.xEndTs = max(firstStart + 1, lastEnd)
    }

    public func xForTimestamp(_ ts: Int64) -> CGFloat {
        let span = Double(max(1, xEndTs - xStartTs))
        let frac = Double(ts - xStartTs) / span
        return plotRect.minX + CGFloat(min(1.0, max(0.0, frac))) * plotRect.width
    }

    public func xForBucketCenter(_ point: TrafficSeriesPoint) -> CGFloat {
        let midTs = point.startTs + (point.endTs - point.startTs) / 2
        return xForTimestamp(midTs)
    }

    public func timestampForX(_ x: CGFloat) -> Int64 {
        let clamped = min(plotRect.maxX, max(plotRect.minX, x))
        let frac = Double((clamped - plotRect.minX) / max(1, plotRect.width))
        let span = Double(max(1, xEndTs - xStartTs))
        return xStartTs + Int64((frac * span).rounded())
    }

    public func yForDown(_ bytes: UInt64) -> CGFloat {
        let norm = ChartScaleMath.normalizedY(
            bytes: bytes,
            mode: scaleMode,
            symlogScaleMax: downSymlogMax,
            linearTopBytes: downLinearTop
        )
        return plotRect.maxY - CGFloat(norm) * plotRect.height
    }

    public func yForUp(_ bytes: UInt64) -> CGFloat {
        let norm = ChartScaleMath.normalizedY(
            bytes: bytes,
            mode: scaleMode,
            symlogScaleMax: upSymlogMax,
            linearTopBytes: upLinearTop
        )
        return plotRect.maxY - CGFloat(norm) * plotRect.height
    }

    public func bucketRect(for point: TrafficSeriesPoint) -> CGRect {
        let x0 = xForTimestamp(point.startTs)
        let x1 = xForTimestamp(point.endTs)
        return CGRect(x: x0, y: plotRect.minY, width: max(2, x1 - x0), height: plotRect.height)
    }

    /// Finds the bucket index containing horizontal position `x` inside `plotRect`.
    public func hitBucketIndex(atX x: CGFloat, in series: TrafficChartSeries) -> Int? {
        guard !series.points.isEmpty, x >= plotRect.minX, x <= plotRect.maxX else { return nil }
        let targetTs = timestampForX(x)
        // Binary search on monotonically ordered bucket startTs
        var lo = 0
        var hi = series.points.count - 1
        while lo <= hi {
            let mid = (lo + hi) / 2
            let pt = series.points[mid]
            if targetTs < pt.startTs {
                hi = mid - 1
            } else if targetTs >= pt.endTs {
                lo = mid + 1
            } else {
                return mid
            }
        }
        // Clamp to nearest valid bucket boundary for exact first/last edge clicks
        let clamped = min(series.points.count - 1, max(0, lo))
        return clamped
    }

    /// Classifies a pointer press/drag/release into at most ONE action: lock bucket OR zoom range.
    public func classifyPointerGesture(
        startX: CGFloat,
        endX: CGFloat,
        in series: TrafficChartSeries
    ) -> ChartGestureOutcome {
        let dx = abs(endX - startX)
        if dx <= Self.clickTolerancePt {
            guard let idx = hitBucketIndex(atX: endX, in: series) else { return .none }
            return .lockBucket(startTs: series.points[idx].startTs)
        }
        if dx > Self.dragZoomThresholdPt {
            let leftX = max(plotRect.minX, min(startX, endX))
            let rightX = min(plotRect.maxX, max(startX, endX))
            let startTs = timestampForX(leftX)
            let endTs = timestampForX(rightX)
            guard endTs - startTs >= Self.minZoomSpanSec else { return .none }
            return .zoom(ExplicitRange(startTs: startTs, endTs: endTs))
        }
        // Dead-zone (8 < dx <= 12): deliberate no-op so neither click nor drag misfires
        return .none
    }

    /// Builds separated contiguous point arrays across gaps for Down, Up, and Compare curves.
    public func buildPointSegments(
        series: TrafficChartSeries,
        showCompare: Bool
    ) -> (down: [[CGPoint]], up: [[CGPoint]], cmpDown: [[CGPoint]], cmpUp: [[CGPoint]]) {
        var downSegs: [[CGPoint]] = []
        var upSegs: [[CGPoint]] = []
        var cmpDownSegs: [[CGPoint]] = []
        var cmpUpSegs: [[CGPoint]] = []

        var curDown: [CGPoint] = []
        var curUp: [CGPoint] = []
        var curCmpDown: [CGPoint] = []
        var curCmpUp: [CGPoint] = []

        for pt in series.points {
            let x = xForBucketCenter(pt)
            if pt.isPlottable {
                curDown.append(CGPoint(x: x, y: yForDown(pt.downBytes)))
                curUp.append(CGPoint(x: x, y: yForUp(pt.upBytes)))
            } else {
                if !curDown.isEmpty { downSegs.append(curDown); curDown = [] }
                if !curUp.isEmpty { upSegs.append(curUp); curUp = [] }
            }

            if showCompare, pt.isComparePlottable, let cd = pt.compareDown, let cu = pt.compareUp {
                curCmpDown.append(CGPoint(x: x, y: yForDown(cd)))
                curCmpUp.append(CGPoint(x: x, y: yForUp(cu)))
            } else {
                if !curCmpDown.isEmpty { cmpDownSegs.append(curCmpDown); curCmpDown = [] }
                if !curCmpUp.isEmpty { cmpUpSegs.append(curCmpUp); curCmpUp = [] }
            }
        }
        if !curDown.isEmpty { downSegs.append(curDown) }
        if !curUp.isEmpty { upSegs.append(curUp) }
        if !curCmpDown.isEmpty { cmpDownSegs.append(curCmpDown) }
        if !curCmpUp.isEmpty { cmpUpSegs.append(curCmpUp) }

        return (downSegs, upSegs, cmpDownSegs, cmpUpSegs)
    }

    /// Computes a focused active range when long empty/uncollected spans compress real data
    /// into a narrow fraction (< 35%) of the visible plot width, adding balanced context padding.
    public static func computeFocusActiveRange(
        for series: TrafficChartSeries,
        plotWidthPt: CGFloat
    ) -> ExplicitRange? {
        guard plotWidthPt > 40, series.points.count >= 4 else { return nil }
        let totalSpan = series.effectiveEndTs - series.effectiveStartTs
        guard totalSpan > 60 else { return nil }

        let activePoints = series.points.filter {
            $0.isPlottable && ($0.downBytes > 0 || $0.upBytes > 0)
        }
        guard let first = activePoints.first, let last = activePoints.last else {
            return nil
        }

        let activeStart = series.earliestTs.map { max($0, first.startTs) } ?? first.startTs
        let activeEnd = max(activeStart + series.bucketSec, last.endTs)
        let activeSpan = activeEnd - activeStart

        // Only suggest focus when active data occupies less than 35% of the plot width
        let activeWidthPt = plotWidthPt * CGFloat(Double(activeSpan) / Double(totalSpan))
        guard activeWidthPt < plotWidthPt * 0.35 else { return nil }

        let pad = max(series.bucketSec * 2, activeSpan / 6)
        let focusedStart = max(series.effectiveStartTs, activeStart - pad)
        let focusedEnd = min(series.effectiveEndTs, activeEnd + pad)
        guard focusedEnd - focusedStart >= Self.minZoomSpanSec,
              focusedEnd - focusedStart < totalSpan
        else {
            return nil
        }
        return ExplicitRange(startTs: focusedStart, endTs: focusedEnd)
    }
}
