import SwiftUI

/// Exact 1:1 replication of original Pico's 60-second dual-axis `RealtimeWave` card (`3-connections.png`):
/// - Header left: `● ↓ 3.64 KB/s` (blue) + `● ↑ 5.54 KB/s` (pink)
/// - Header right: `60s Peak: 840.3 KB/s  ·  Active: 60  ·  Core Mem: 0 B`
/// - Dual Y-axis (`0 B/s` .. `1 MB/s` blue left / pink right) smooth Fritsch–Carlson spline wave with `HH:MM:SS` X-axis.
public struct RealtimeWaveView: View {
    @Environment(\.picoTheme) private var theme
    public let store: WaveStore
    public let language: String
    public let isPausedGlobally: Bool
    public let height: CGFloat

    public init(
        store: WaveStore,
        language: String,
        isPausedGlobally: Bool = false,
        height: CGFloat = 136
    ) {
        self.store = store
        self.language = language
        self.isPausedGlobally = isPausedGlobally
        self.height = height
    }

    private var peak60sRate: UInt64 {
        var peak: UInt64 = max(store.currentDownRate, store.currentUpRate)
        for pt in store.points where pt.connected {
            peak = max(peak, max(pt.downRate, pt.upRate))
        }
        return peak
    }

    public var body: some View {
        let isEn = language == "en"
        let coreMem = store.latestTick?.coreMemoryBytes ?? 0

        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 14) {
                HStack(spacing: 6) {
                    Circle().fill(theme.metricDown.color).frame(width: 7, height: 7)
                    Text("↓ \(TrafficFormatters.formatRate(store.currentDownRate))")
                        .font(PicoTypography.controlMonoDigits)
                        .fontWeight(.semibold)
                        .foregroundStyle(theme.metricDown.color)
                }

                HStack(spacing: 6) {
                    Circle().fill(theme.metricUp.color).frame(width: 7, height: 7)
                    Text("↑ \(TrafficFormatters.formatRate(store.currentUpRate))")
                        .font(PicoTypography.controlMonoDigits)
                        .fontWeight(.semibold)
                        .foregroundStyle(theme.metricUp.color)
                }

                if isPausedGlobally {
                    Text(isEn ? "Metering Paused" : "全局已暂停")
                        .font(PicoTypography.micro)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Capsule().fill(theme.statusWarnSoft.color))
                        .foregroundStyle(theme.statusWarn.color)
                }

                Spacer()

                HStack(spacing: 8) {
                    Text("\(isEn ? "60s Peak:" : "60 秒峰值:") ")
                        .foregroundStyle(theme.labelTertiary.color)
                    + Text(TrafficFormatters.formatRate(peak60sRate))
                        .foregroundStyle(theme.labelPrimary.color)
                        .fontWeight(.semibold)

                    Text("·").foregroundStyle(theme.labelTertiary.color)

                    Text("\(isEn ? "Active:" : "活跃:") ")
                        .foregroundStyle(theme.labelTertiary.color)
                    + Text(TrafficFormatters.formatCount(store.activeConnections))
                        .foregroundStyle(theme.labelPrimary.color)
                        .fontWeight(.semibold)

                    Text("·").foregroundStyle(theme.labelTertiary.color)

                    Text("\(isEn ? "Core Mem:" : "内核内存:") ")
                        .foregroundStyle(theme.labelTertiary.color)
                    + Text(TrafficFormatters.formatBytes(coreMem))
                        .foregroundStyle(theme.labelPrimary.color)
                        .fontWeight(.semibold)
                }
                .font(PicoTypography.microMonoDigits)
            }

            waveCanvas
                .frame(height: height)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .background(RoundedRectangle(cornerRadius: 14).fill(theme.surfaceCard.color))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilitySummary)
    }

    private var waveCanvas: some View {
        let segments = store.continuousSegments
        let allPoints = store.points
        let themeCopy = theme

        return Canvas { ctx, size in
            guard size.width > 120, size.height > 40 else { return }
            let leftInset: CGFloat = 62
            let rightInset: CGFloat = 62
            let topInset: CGFloat = 6
            let bottomInset: CGFloat = 20
            let plotRect = CGRect(
                x: leftInset,
                y: topInset,
                width: max(1, size.width - leftInset - rightInset),
                height: max(1, size.height - topInset - bottomInset)
            )

            var maxRate: UInt64 = 1024
            for pt in allPoints where pt.connected {
                maxRate = max(maxRate, max(pt.downRate, pt.upRate))
            }
            let symlogTop = ChartScaleMath.symlogTop(maxMapped: ChartScaleMath.toSymlog(maxRate), minTicks: 4)
            let tickIndices: [Int] = ChartScaleMath.symlogTicks(scaleMax: symlogTop)

            // Horizontal gridlines & Left (blue) + Right (pink) Y-axis labels
            let axisFont = Font.system(size: 10, weight: .regular).monospacedDigit()
            for tickIdx in tickIndices {
                guard tickIdx >= 0 && tickIdx < ChartScaleMath.symlogStopsBytes.count else { continue }
                let tick = ChartScaleMath.symlogStopsBytes[tickIdx]
                let yFrac = ChartScaleMath.normalizedY(
                    bytes: tick,
                    mode: .symlog,
                    symlogScaleMax: symlogTop,
                    linearTopBytes: maxRate
                )
                let y = plotRect.maxY - CGFloat(yFrac) * plotRect.height
                var line = Path()
                line.move(to: CGPoint(x: plotRect.minX, y: y))
                line.addLine(to: CGPoint(x: plotRect.maxX, y: y))
                ctx.stroke(line, with: .color(themeCopy.chartGrid.color), lineWidth: 0.75)

                let labelStr = ChartScaleMath.formatSymlogTick(tickIdx, suffix: "/s")
                let leftText = Text(labelStr).font(axisFont).foregroundStyle(themeCopy.metricDownAxis.color)
                let rightText = Text(labelStr).font(axisFont).foregroundStyle(themeCopy.metricUpAxis.color)
                ctx.draw(ctx.resolve(leftText), at: CGPoint(x: plotRect.minX - 6, y: y), anchor: .trailing)
                ctx.draw(ctx.resolve(rightText), at: CGPoint(x: plotRect.maxX + 6, y: y), anchor: .leading)
            }

            // Left/right vertical axis lines
            var lAxis = Path()
            lAxis.move(to: CGPoint(x: plotRect.minX, y: plotRect.minY))
            lAxis.addLine(to: CGPoint(x: plotRect.minX, y: plotRect.maxY))
            ctx.stroke(lAxis, with: .color(themeCopy.metricDownAxisLine.color), lineWidth: 1)

            var rAxis = Path()
            rAxis.move(to: CGPoint(x: plotRect.maxX, y: plotRect.minY))
            rAxis.addLine(to: CGPoint(x: plotRect.maxX, y: plotRect.maxY))
            ctx.stroke(rAxis, with: .color(themeCopy.metricUpAxisLine.color), lineWidth: 1)

            let maxTs = allPoints.last?.ts ?? Int64(Date().timeIntervalSince1970)
            let minTs = maxTs - Int64(WaveStore.maxPoints - 1)
            let span = Double(max(1, maxTs - minTs))

            // X-axis HH:MM:SS labels
            let xSteps = max(4, min(11, Int(plotRect.width / 75)))
            let cal = Calendar.current
            for i in 0...xSteps {
                let frac = Double(i) / Double(xSteps)
                let ts = minTs + Int64(round(frac * span))
                let x = plotRect.minX + CGFloat(frac) * plotRect.width
                let comps = cal.dateComponents([.hour, .minute, .second], from: Date(timeIntervalSince1970: TimeInterval(ts)))
                let tsStr = String(format: "%02d:%02d:%02d", comps.hour ?? 0, comps.minute ?? 0, comps.second ?? 0)
                let resolved = ctx.resolve(Text(tsStr).font(axisFont).foregroundStyle(themeCopy.chartXLabel.color))
                ctx.draw(resolved, at: CGPoint(x: x, y: plotRect.maxY + 12), anchor: .center)
            }

            guard !allPoints.isEmpty else { return }

            func mapPoints(_ seg: [WavePoint], isDown: Bool) -> [CGPoint] {
                seg.map { pt in
                    let xFrac = Double(pt.ts - minTs) / span
                    let x = plotRect.minX + CGFloat(min(1.0, max(0.0, xFrac))) * plotRect.width
                    let val = isDown ? pt.downRate : pt.upRate
                    let yFrac = ChartScaleMath.normalizedY(
                        bytes: val,
                        mode: .symlog,
                        symlogScaleMax: symlogTop,
                        linearTopBytes: maxRate
                    )
                    let y = plotRect.maxY - CGFloat(yFrac) * plotRect.height
                    return CGPoint(x: x, y: y)
                }
            }

            let downPaths = ChartSplineBuilder.buildSegmentedPaths(
                segments: segments.map { mapPoints($0, isDown: true) },
                baselineY: plotRect.maxY,
                minY: plotRect.minY,
                withFill: true
            )
            let upPaths = ChartSplineBuilder.buildSegmentedPaths(
                segments: segments.map { mapPoints($0, isDown: false) },
                baselineY: plotRect.maxY,
                minY: plotRect.minY,
                withFill: true
            )

            let downGrad = Gradient(colors: [themeCopy.metricDownFill.color, themeCopy.metricDownFillFade.color, .clear])
            let upGrad = Gradient(colors: [themeCopy.metricUpFill.color, themeCopy.metricUpFillFade.color, .clear])

            for seg in downPaths {
                if let fill = seg.fill {
                    ctx.fill(fill, with: .linearGradient(downGrad, startPoint: CGPoint(x: 0, y: plotRect.minY), endPoint: CGPoint(x: 0, y: plotRect.maxY)))
                }
                ctx.stroke(seg.stroke, with: .color(themeCopy.metricDown.color), lineWidth: 1.7)
            }

            for seg in upPaths {
                if let fill = seg.fill {
                    ctx.fill(fill, with: .linearGradient(upGrad, startPoint: CGPoint(x: 0, y: plotRect.minY), endPoint: CGPoint(x: 0, y: plotRect.maxY)))
                }
                ctx.stroke(seg.stroke, with: .color(themeCopy.metricUp.color), lineWidth: 1.6)
            }
        }
    }

    private var accessibilitySummary: String {
        let down = TrafficFormatters.formatRate(store.currentDownRate)
        let up = TrafficFormatters.formatRate(store.currentUpRate)
        if language == "en" {
            return "Global realtime traffic: download \(down), upload \(up), \(store.activeConnections) active connections"
        }
        return "全局实时流量：下载 \(down)，上传 \(up)，\(store.activeConnections) 个活跃连接"
    }
}
