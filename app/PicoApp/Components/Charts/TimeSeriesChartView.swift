import SwiftUI

/// High-performance native Canvas time-series traffic chart (up to 720 buckets) with:
/// - Independent left (Download) and right (Upload) axes in `symlog` or `linear` scale
/// - Fritsch–Carlson monotone cubic splines cleanly broken across uncollected/future gaps
/// - Optional dashed compare overlay aligned to `comparableMask`
/// - Click-to-lock bucket (by `startTs` identity), drag-to-zoom (supports reverse drag), keyboard navigation
/// - Synchronized coverage strip sharing the exact same horizontal plot rect
public struct TimeSeriesChartView: View {
    @Environment(\.picoTheme) private var theme

    public let series: TrafficChartSeries
    public let scaleMode: ChartScaleMode
    public let showCompare: Bool
    public let lockedBucketStartTs: Int64?
    public let isZoomed: Bool
    public let language: String
    public let chartHeight: CGFloat

    public let onSelectBucket: (Int64?) -> Void
    public let onZoomRange: (ExplicitRange) -> Void
    public let onResetZoom: () -> Void
    public let onToggleCoverageDetails: () -> Void

    @State private var hoveredIndex: Int?
    @State private var dragStartX: CGFloat?
    @State private var dragCurrentX: CGFloat?
    @State private var keyboardIndex: Int?

    public init(
        series: TrafficChartSeries,
        scaleMode: ChartScaleMode = .symlog,
        showCompare: Bool = true,
        lockedBucketStartTs: Int64? = nil,
        isZoomed: Bool = false,
        language: String = "zh",
        chartHeight: CGFloat = 220,
        onSelectBucket: @escaping (Int64?) -> Void = { _ in },
        onZoomRange: @escaping (ExplicitRange) -> Void = { _ in },
        onResetZoom: @escaping () -> Void = {},
        onToggleCoverageDetails: @escaping () -> Void = {}
    ) {
        self.series = series
        self.scaleMode = scaleMode
        self.showCompare = showCompare
        self.lockedBucketStartTs = lockedBucketStartTs
        self.isZoomed = isZoomed
        self.language = language
        self.chartHeight = chartHeight
        self.onSelectBucket = onSelectBucket
        self.onZoomRange = onZoomRange
        self.onResetZoom = onResetZoom
        self.onToggleCoverageDetails = onToggleCoverageDetails
    }

    public var body: some View {
        let isEn = language == "en"
        VStack(alignment: .leading, spacing: 8) {
            GeometryReader { geo in
                let size = geo.size
                let layout = ChartPlotLayout(
                    canvasSize: size,
                    series: series,
                    scaleMode: scaleMode,
                    showCompare: showCompare && series.hasCompareSeries
                )
                let focusCandidate = isZoomed ? nil : ChartPlotLayout.computeFocusActiveRange(
                    for: series,
                    plotWidthPt: layout.plotRect.width
                )

                ZStack(alignment: .topLeading) {
                    // 1. Static cached layer: axes, grid, series curves & compare dashed curves
                    staticChartLayer(layout: layout)

                    // 2. Lightweight interactive overlay: lock band, drag zoom band, hover crosshair & tooltip
                    interactiveOverlay(layout: layout)

                    // 3. Focus Active Range / Reset Zoom floating action pill (non-hover discoverable)
                    HStack(spacing: 8) {
                        Spacer()
                        if let focusRange = focusCandidate {
                            Button {
                                onZoomRange(focusRange)
                            } label: {
                                Label(
                                    isEn ? "Focus Active" : "聚焦活跃区间",
                                    systemImage: "viewfinder"
                                )
                                .font(PicoTypography.micro)
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }
                        if isZoomed {
                            Button {
                                onResetZoom()
                            } label: {
                                Label(
                                    isEn ? "Reset Zoom" : "重置缩放",
                                    systemImage: "arrow.uturn.backward"
                                )
                                .font(PicoTypography.micro)
                            }
                            .buttonStyle(.borderedProminent)
                            .controlSize(.small)
                        }
                    }
                    .padding(.top, 4)
                    .padding(.trailing, 64)
                }
                .contentShape(Rectangle())
                .onContinuousHover { phase in
                    switch phase {
                    case .active(let loc):
                        hoveredIndex = layout.hitBucketIndex(atX: loc.x, in: series)
                    case .ended:
                        hoveredIndex = nil
                    }
                }
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { value in
                            if dragStartX == nil {
                                dragStartX = value.startLocation.x
                            }
                            dragCurrentX = value.location.x
                            hoveredIndex = layout.hitBucketIndex(atX: value.location.x, in: series)
                        }
                        .onEnded { value in
                            let sx = dragStartX ?? value.startLocation.x
                            let ex = value.location.x
                            dragStartX = nil
                            dragCurrentX = nil
                            switch layout.classifyPointerGesture(startX: sx, endX: ex, in: series) {
                            case .lockBucket(let ts):
                                if lockedBucketStartTs == ts {
                                    onSelectBucket(nil)
                                } else {
                                    onSelectBucket(ts)
                                }
                            case .zoom(let range):
                                onZoomRange(range)
                            case .none:
                                break
                            }
                        }
                )
            }
            .frame(height: chartHeight)
            .focusable()
            .onKeyPress(.leftArrow) { stepKeyboardBucket(delta: -1); return .handled }
            .onKeyPress(.rightArrow) { stepKeyboardBucket(delta: 1); return .handled }
            .onKeyPress(.return) {
                if let idx = keyboardIndex ?? hoveredIndex, series.points.indices.contains(idx) {
                    onSelectBucket(series.points[idx].startTs)
                    return .handled
                }
                return .ignored
            }
            .onKeyPress(.escape) {
                if lockedBucketStartTs != nil {
                    onSelectBucket(nil)
                    return .handled
                }
                return .ignored
            }

            // Synchronized coverage strip sharing identical left/right axis insets
            CoverageStripView(
                series: series,
                leftInset: 58,
                rightInset: 58,
                language: language,
                onTapStrip: onToggleCoverageDetails
            )
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(chartAccessibilitySummary)
    }

    private func stepKeyboardBucket(delta: Int) {
        guard !series.points.isEmpty else { return }
        let current = keyboardIndex
            ?? lockedBucketStartTs.flatMap { series.index(forBucketStartTs: $0) }
            ?? hoveredIndex
            ?? (delta > 0 ? -1 : series.points.count)
        let next = min(series.points.count - 1, max(0, current + delta))
        keyboardIndex = next
        hoveredIndex = next
    }

    private func staticChartLayer(layout: ChartPlotLayout) -> some View {
        let segs = layout.buildPointSegments(series: series, showCompare: showCompare && series.hasCompareSeries)
        let downPaths = ChartSplineBuilder.buildSegmentedPaths(
            segments: segs.down,
            baselineY: layout.plotRect.maxY,
            minY: layout.plotRect.minY,
            withFill: true
        )
        let upPaths = ChartSplineBuilder.buildSegmentedPaths(
            segments: segs.up,
            baselineY: layout.plotRect.maxY,
            minY: layout.plotRect.minY,
            withFill: true
        )
        let cmpDownPaths = ChartSplineBuilder.buildSegmentedPaths(
            segments: segs.cmpDown,
            baselineY: layout.plotRect.maxY,
            minY: layout.plotRect.minY,
            withFill: false
        )
        let cmpUpPaths = ChartSplineBuilder.buildSegmentedPaths(
            segments: segs.cmpUp,
            baselineY: layout.plotRect.maxY,
            minY: layout.plotRect.minY,
            withFill: false
        )

        let themeCopy = theme
        let suffix = series.isRatePerSecond ? "/s" : ""
        let seriesCopy = series

        return Canvas { ctx, _ in
            let rect = layout.plotRect

            // Horizontal grid + Left (Download) & Right (Upload) axes
            drawAxesAndGrid(ctx: &ctx, layout: layout, theme: themeCopy, suffix: suffix, series: seriesCopy)

            // Area fills & solid splines
            let downGrad = Gradient(colors: [themeCopy.metricDownFill.color, themeCopy.metricDownFillFade.color, .clear])
            let upGrad = Gradient(colors: [themeCopy.metricUpFill.color, themeCopy.metricUpFillFade.color, .clear])

            for seg in downPaths {
                if let fill = seg.fill {
                    ctx.fill(
                        fill,
                        with: .linearGradient(
                            downGrad,
                            startPoint: CGPoint(x: 0, y: rect.minY),
                            endPoint: CGPoint(x: 0, y: rect.maxY)
                        )
                    )
                }
                ctx.stroke(seg.stroke, with: .color(themeCopy.metricDown.color), lineWidth: 1.8)
            }

            for seg in upPaths {
                if let fill = seg.fill {
                    ctx.fill(
                        fill,
                        with: .linearGradient(
                            upGrad,
                            startPoint: CGPoint(x: 0, y: rect.minY),
                            endPoint: CGPoint(x: 0, y: rect.maxY)
                        )
                    )
                }
                ctx.stroke(seg.stroke, with: .color(themeCopy.metricUp.color), lineWidth: 1.5)
            }

            // Compare dashed curves
            let dashStyle = StrokeStyle(lineWidth: 1.25, dash: [4, 3])
            for seg in cmpDownPaths {
                ctx.stroke(seg.stroke, with: .color(themeCopy.metricDownCmp.color), style: dashStyle)
            }
            for seg in cmpUpPaths {
                ctx.stroke(seg.stroke, with: .color(themeCopy.metricUpCmp.color), style: dashStyle)
            }
        }
        .drawingGroup()
    }

    private func drawAxesAndGrid(
        ctx: inout GraphicsContext,
        layout: ChartPlotLayout,
        theme: PicoThemePalette,
        suffix: String,
        series: TrafficChartSeries
    ) {
        let rect = layout.plotRect

        // Left & right vertical axis lines
        var leftAxis = Path()
        leftAxis.move(to: CGPoint(x: rect.minX, y: rect.minY))
        leftAxis.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
        ctx.stroke(leftAxis, with: .color(theme.metricDownAxisLine.color), lineWidth: 1)

        var rightAxis = Path()
        rightAxis.move(to: CGPoint(x: rect.maxX, y: rect.minY))
        rightAxis.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        ctx.stroke(rightAxis, with: .color(theme.metricUpAxisLine.color), lineWidth: 1)

        // Y-axis ticks & horizontal gridlines
        if layout.scaleMode == .symlog {
            let downTicks = ChartScaleMath.symlogTicks(scaleMax: layout.downSymlogMax)
            for idx in downTicks {
                let norm = min(1.0, max(0.0, Double(idx) / max(1e-6, layout.downSymlogMax)))
                let y = rect.maxY - CGFloat(norm) * rect.height
                var grid = Path()
                grid.move(to: CGPoint(x: rect.minX, y: y))
                grid.addLine(to: CGPoint(x: rect.maxX, y: y))
                ctx.stroke(grid, with: .color(theme.chartGrid.color), lineWidth: 0.75)

                let label = Text(ChartScaleMath.formatSymlogTick(idx, suffix: suffix))
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.metricDownAxis.color)
                ctx.draw(label, at: CGPoint(x: rect.minX - 6, y: y), anchor: .trailing)
            }
            let upTicks = ChartScaleMath.symlogTicks(scaleMax: layout.upSymlogMax)
            for idx in upTicks {
                let norm = min(1.0, max(0.0, Double(idx) / max(1e-6, layout.upSymlogMax)))
                let y = rect.maxY - CGFloat(norm) * rect.height
                let label = Text(ChartScaleMath.formatSymlogTick(idx, suffix: suffix))
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.metricUpAxis.color)
                ctx.draw(label, at: CGPoint(x: rect.maxX + 6, y: y), anchor: .leading)
            }
        } else {
            let downTicks = ChartScaleMath.binaryLinearTicks(topBytes: layout.downLinearTop)
            for val in downTicks {
                let y = layout.yForDown(val)
                var grid = Path()
                grid.move(to: CGPoint(x: rect.minX, y: y))
                grid.addLine(to: CGPoint(x: rect.maxX, y: y))
                ctx.stroke(grid, with: .color(theme.chartGrid.color), lineWidth: 0.75)

                let label = Text("\(TrafficFormatters.formatAxisBytes(val))\(suffix)")
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.metricDownAxis.color)
                ctx.draw(label, at: CGPoint(x: rect.minX - 6, y: y), anchor: .trailing)
            }
            let upTicks = ChartScaleMath.binaryLinearTicks(topBytes: layout.upLinearTop)
            for val in upTicks {
                let y = layout.yForUp(val)
                let label = Text("\(TrafficFormatters.formatAxisBytes(val))\(suffix)")
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.metricUpAxis.color)
                ctx.draw(label, at: CGPoint(x: rect.maxX + 6, y: y), anchor: .leading)
            }
        }

        // X-axis labels (5 evenly distributed timestamps)
        let tickCount = max(2, min(6, Int(rect.width / 110)))
        let span = layout.xEndTs - layout.xStartTs
        let showSec = series.bucketSec < 60
        for i in 0..<tickCount {
            let frac = Double(i) / Double(max(1, tickCount - 1))
            let ts = layout.xStartTs + Int64((Double(span) * frac).rounded())
            let x = rect.minX + CGFloat(frac) * rect.width
            let textStr = formatXAxisTick(ts: ts, spanSec: span, includeSeconds: showSec)
            let label = Text(textStr)
                .font(PicoTypography.microMonoDigits)
                .foregroundStyle(theme.chartXLabel.color)
            let anchor: UnitPoint = i == 0 ? .leading : (i == tickCount - 1 ? .trailing : .center)
            ctx.draw(label, at: CGPoint(x: x, y: rect.maxY + 12), anchor: anchor)
        }
    }

    private func formatXAxisTick(ts: Int64, spanSec: Int64, includeSeconds: Bool) -> String {
        let cal = Calendar.current
        let d = Date(timeIntervalSince1970: TimeInterval(ts))
        let c = cal.dateComponents([.month, .day, .hour, .minute, .second], from: d)
        let m = c.month ?? 1
        let day = c.day ?? 1
        let hh = String(format: "%02d", c.hour ?? 0)
        let mm = String(format: "%02d", c.minute ?? 0)
        let ss = String(format: "%02d", c.second ?? 0)
        if spanSec > 36 * 3600 {
            return "\(m)/\(day) \(hh):\(mm)"
        }
        return includeSeconds ? "\(hh):\(mm):\(ss)" : "\(hh):\(mm)"
    }

    @ViewBuilder
    private func interactiveOverlay(layout: ChartPlotLayout) -> some View {
        ZStack(alignment: .topLeading) {
            Canvas { ctx, _ in
                // Locked bucket highlight band
                if let lockedTs = lockedBucketStartTs,
                   let idx = series.index(forBucketStartTs: lockedTs) {
                    let pt = series.points[idx]
                    let bRect = layout.bucketRect(for: pt)
                    ctx.fill(Path(bRect), with: .color(theme.chartLockBand.color))
                    var line = Path()
                    let cx = layout.xForBucketCenter(pt)
                    line.move(to: CGPoint(x: cx, y: layout.plotRect.minY))
                    line.addLine(to: CGPoint(x: cx, y: layout.plotRect.maxY))
                    ctx.stroke(line, with: .color(theme.chartLockLine.color), lineWidth: 1.5)
                }

                // Drag zoom selection highlight
                if let sx = dragStartX, let ex = dragCurrentX,
                   abs(ex - sx) > ChartPlotLayout.dragZoomThresholdPt {
                    let x0 = max(layout.plotRect.minX, min(sx, ex))
                    let x1 = min(layout.plotRect.maxX, max(sx, ex))
                    let selRect = CGRect(x: x0, y: layout.plotRect.minY, width: x1 - x0, height: layout.plotRect.height)
                    ctx.fill(Path(selRect), with: .color(theme.accentSoft.color))
                    ctx.stroke(Path(selRect), with: .color(theme.accent.color), lineWidth: 1)
                }

                // Hover crosshair + dots
                if let idx = hoveredIndex, series.points.indices.contains(idx) {
                    let pt = series.points[idx]
                    let cx = layout.xForBucketCenter(pt)
                    var crosshair = Path()
                    crosshair.move(to: CGPoint(x: cx, y: layout.plotRect.minY))
                    crosshair.addLine(to: CGPoint(x: cx, y: layout.plotRect.maxY))
                    ctx.stroke(
                        crosshair,
                        with: .color(theme.labelTertiary.color.opacity(0.6)),
                        style: StrokeStyle(lineWidth: 1, dash: [3, 3])
                    )
                    if pt.isPlottable {
                        let dy = layout.yForDown(pt.downBytes)
                        let uy = layout.yForUp(pt.upBytes)
                        ctx.fill(
                            Path(ellipseIn: CGRect(x: cx - 3.5, y: dy - 3.5, width: 7, height: 7)),
                            with: .color(theme.metricDown.color)
                        )
                        ctx.fill(
                            Path(ellipseIn: CGRect(x: cx - 3.5, y: uy - 3.5, width: 7, height: 7)),
                            with: .color(theme.metricUp.color)
                        )
                    }
                }
            }
            .allowsHitTesting(false)

            // Hover tooltip card positioned cleanly inside plot bounds
            if let idx = hoveredIndex, series.points.indices.contains(idx) {
                let pt = series.points[idx]
                let cx = layout.xForBucketCenter(pt)
                let placeRight = cx < layout.plotRect.midX
                hoverTooltip(point: pt)
                    .offset(
                        x: placeRight ? min(layout.plotRect.maxX - 210, cx + 12) : max(layout.plotRect.minX + 6, cx - 212),
                        y: layout.plotRect.minY + 8
                    )
                    .allowsHitTesting(false)
            }
        }
    }

    @ViewBuilder
    private func hoverTooltip(point: TrafficSeriesPoint) -> some View {
        let isEn = language == "en"
        let suffix = series.isRatePerSecond ? "/s" : ""
        VStack(alignment: .leading, spacing: 4) {
            Text(
                TrafficFormatters.formatRangeDisplay(
                    startTs: point.startTs,
                    endTs: point.endTs,
                    language: language,
                    includeSeconds: series.bucketSec < 60
                )
            )
            .font(PicoTypography.microMonoDigits)
            .foregroundStyle(theme.labelSecondary.color)

            if !point.isPlottable {
                Text(gapLabel(for: point, isEn: isEn))
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.statusWarn.color)
            } else {
                HStack(spacing: 10) {
                    Text("↓ \(TrafficFormatters.formatBytes(point.downBytes))\(suffix)")
                        .font(PicoTypography.controlMonoDigits)
                        .foregroundStyle(theme.metricDown.color)
                    Text("↑ \(TrafficFormatters.formatBytes(point.upBytes))\(suffix)")
                        .font(PicoTypography.controlMonoDigits)
                        .foregroundStyle(theme.metricUp.color)
                }
                if point.state == .partial || point.state == .estimated {
                    Text(
                        point.state == .partial
                            ? (isEn ? "Partial coverage" : "部分采集")
                            : (isEn ? "Estimated coverage" : "估算覆盖")
                    )
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.statusWarn.color)
                }
            }

            if showCompare && series.hasCompareSeries {
                Divider()
                if point.isComparePlottable, let cd = point.compareDown, let cu = point.compareUp {
                    let curTotal = point.downBytes &+ point.upBytes
                    let cmpTotal = cd &+ cu
                    let (isNeg, mag) = TrafficFormatters.unsignedDelta(curTotal, cmpTotal)
                    let sign = mag == 0 ? "" : (isNeg ? TrafficFormatters.minusSign : "+")
                    if let cts = point.compareTs {
                        Text(TrafficFormatters.formatShortDateTime(ts: cts, language: language, includeSeconds: series.bucketSec < 60))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelTertiary.color)
                    }
                    Text(
                        isEn
                            ? "Compare: \(TrafficFormatters.formatBytes(cmpTotal)) (\(sign)\(TrafficFormatters.formatBytes(mag)))"
                            : "对比：\(TrafficFormatters.formatBytes(cmpTotal))（\(sign)\(TrafficFormatters.formatBytes(mag))）"
                    )
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)
                } else {
                    Text(isEn ? "Compare: — (not comparable)" : "对比：—（不可比）")
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelTertiary.color)
                }
            }
        }
        .padding(8)
        .frame(width: 200, alignment: .leading)
        .background(theme.surfaceElevated.color.opacity(0.96), in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.separator.color, lineWidth: 1))
        .shadow(color: Color.black.opacity(theme.isDark ? 0.35 : 0.12), radius: 8, y: 3)
    }

    private func gapLabel(for point: TrafficSeriesPoint, isEn: Bool) -> String {
        if point.state == .future {
            return isEn ? "Future interval" : "未来时段"
        }
        switch point.reason {
        case "paused": return isEn ? "Paused" : "已暂停采集"
        case "disconnected": return isEn ? "Disconnected" : "核心断开"
        default: return isEn ? "Uncollected / Unknown" : "未采集 / 未知"
        }
    }

    private var chartAccessibilitySummary: String {
        let isEn = language == "en"
        if let idx = keyboardIndex ?? hoveredIndex, series.points.indices.contains(idx) {
            let pt = series.points[idx]
            let range = TrafficFormatters.formatRangeDisplay(startTs: pt.startTs, endTs: pt.endTs, language: language)
            if !pt.isPlottable {
                return "\(range): \(gapLabel(for: pt, isEn: isEn))"
            }
            let dn = TrafficFormatters.formatBytes(pt.downBytes)
            let up = TrafficFormatters.formatBytes(pt.upBytes)
            return isEn
                ? "\(range): download \(dn), upload \(up)"
                : "\(range)：下载 \(dn)，上传 \(up)"
        }
        return isEn
            ? "Traffic time series chart with \(series.points.count) buckets"
            : "流量时序图，共 \(series.points.count) 个时间桶"
    }
}

/// Coverage timeline strip aligned horizontally with `TimeSeriesChartView`'s plot area.
public struct CoverageStripView: View {
    @Environment(\.picoTheme) private var theme
    public let series: TrafficChartSeries
    public let leftInset: CGFloat
    public let rightInset: CGFloat
    public let language: String
    public let onTapStrip: () -> Void

    public init(
        series: TrafficChartSeries,
        leftInset: CGFloat = 58,
        rightInset: CGFloat = 58,
        language: String = "zh",
        onTapStrip: @escaping () -> Void = {}
    ) {
        self.series = series
        self.leftInset = leftInset
        self.rightInset = rightInset
        self.language = language
        self.onTapStrip = onTapStrip
    }

    public var body: some View {
        let spans = CoverageBarEngine.computeSpans(for: series)
        let summary = series.coverageSummary
        let uncollectedSec: UInt64 = {
            guard let s = summary else { return 0 }
            return s.totalSec > s.coveredSec ? (s.totalSec - s.coveredSec) : 0
        }()
        let isEn = language == "en"

        VStack(alignment: .leading, spacing: 6) {
            Button(action: onTapStrip) {
                Canvas { ctx, size in
                    let stripRect = CGRect(
                        x: leftInset,
                        y: 1,
                        width: max(1, size.width - leftInset - rightInset),
                        height: 5
                    )
                    let clipPath = Path(roundedRect: stripRect, cornerRadius: 2.5)
                    ctx.clip(to: clipPath)
                    ctx.fill(clipPath, with: .color(theme.covFuture.color))

                    for span in spans {
                        let r = span.visualRect(in: stripRect, minGapWidthPt: 2.0)
                        let color: Color
                        switch span.state {
                        case .collected: color = theme.covCollected.color
                        case .uncollected: color = theme.covUncollected.color
                        case .future: color = theme.covFuture.color
                        }
                        ctx.fill(Path(r), with: .color(color))
                    }
                }
                .frame(height: 7)
            }
            .buttonStyle(.plain)
            .help(isEn ? "Click to inspect coverage details" : "点击展开采集覆盖明细")

            HStack(spacing: 8) {
                if uncollectedSec > 0 {
                    Text(
                        isEn
                            ? "\(TrafficFormatters.formatCoverageDuration(uncollectedSec, language: language)) uncollected"
                            : "\(TrafficFormatters.formatCoverageDuration(uncollectedSec, language: language)) 未采集"
                    )
                    .font(PicoTypography.microMonoDigits)
                    .foregroundStyle(theme.labelTertiary.color)
                } else if let s = summary, s.totalSec > 0 {
                    Text(isEn ? "Fully collected" : "已完整采集")
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelTertiary.color)
                }
                Spacer()
                Button(action: onTapStrip) {
                    Text(uncollectedSec > 0 ? (isEn ? "View gaps" : "查看缺口") : (isEn ? "Coverage" : "采集明细"))
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.accent.color)
                }
                .buttonStyle(.plain)
            }
        }
    }
}
