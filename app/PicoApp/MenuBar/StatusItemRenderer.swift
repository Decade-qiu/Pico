import AppKit
import Foundation

public struct StatusBarScreenMetrics: Sendable, Equatable {
    public let screenWidth: CGFloat
    public let auxiliaryTopRightWidth: CGFloat
    public let backingScaleFactor: CGFloat

    public init(
        screenWidth: CGFloat,
        auxiliaryTopRightWidth: CGFloat,
        backingScaleFactor: CGFloat = 2.0
    ) {
        self.screenWidth = screenWidth
        self.auxiliaryTopRightWidth = auxiliaryTopRightWidth
        self.backingScaleFactor = max(1.0, backingScaleFactor)
    }

    @MainActor
    public static func from(window: NSWindow?) -> StatusBarScreenMetrics {
        let screen = window?.screen ?? NSScreen.main
        let width = screen?.frame.size.width ?? 1920
        let aux = screen?.auxiliaryTopRightArea?.size.width ?? 0
        let scale = max(1.0, window?.backingScaleFactor ?? screen?.backingScaleFactor ?? 2.0)
        return StatusBarScreenMetrics(
            screenWidth: width,
            auxiliaryTopRightWidth: aux,
            backingScaleFactor: scale
        )
    }
}

public struct RenderedMetricRegion: Equatable {
    public let part: MenuMetricColumn
    public let startX: CGFloat
    public let width: CGFloat
    public let centerX: CGFloat
    public let scale: CGFloat
    let tile: NSBitmapImageRep

    public static func == (lhs: RenderedMetricRegion, rhs: RenderedMetricRegion) -> Bool {
        lhs.part == rhs.part
            && lhs.startX == rhs.startX
            && lhs.width == rhs.width
            && lhs.centerX == rhs.centerX
            && lhs.scale == rhs.scale
    }
}

public struct StatusItemRenderResult {
    public let image: NSImage?
    public let totalWidth: CGFloat
    public let compact: Bool
    public let regions: [RenderedMetricRegion]
    public let accessibilityLabel: String
    public let changed: Bool
}

/// Pure Swift + AppKit port of `status.m` implementing exact F07 column metrics,
/// narrow-screen compaction, edge trimming, 1x/2x Retina tile caching, and hit-testing.
@MainActor
public final class StatusItemRenderer {
    public static let edgeTrimPt: CGFloat = 3
    public static let iconLeadingPt: CGFloat = 22
    public static let heightPt: CGFloat = 22

    public private(set) var regions: [RenderedMetricRegion] = []
    private var cachedSignature: (Bool, CGFloat, CGFloat)?

    public init() {}

    public func render(
        parts: [MenuMetricColumn],
        summaryLabel: String,
        showIcon: Bool,
        baseIcon: NSImage?,
        screenMetrics: StatusBarScreenMetrics
    ) -> StatusItemRenderResult {
        let description = parts.isEmpty ? "Pico" : summaryLabel

        var budget = max(120.0, min(320.0, screenMetrics.screenWidth * 0.23))
        if screenMetrics.auxiliaryTopRightWidth > 0 {
            budget = min(budget, max(110.0, screenMetrics.auxiliaryTopRightWidth * 0.58))
        }

        let leading: CGFloat = (showIcon && !parts.isEmpty) ? Self.iconLeadingPt : 0
        let fullTotal = leading + parts.reduce(CGFloat(0)) { $0 + CGFloat($1.width) }
        let trimEdges: CGFloat = leading > 0 ? 1 : 2
        let compact = (fullTotal - trimEdges * Self.edgeTrimPt) > budget
        let scale = max(1.0, screenMetrics.backingScaleFactor)

        var width = leading
        var nextRegions: [RenderedMetricRegion] = []
        nextRegions.reserveCapacity(parts.count)

        for (idx, part) in parts.enumerated() {
            let leftTrim: CGFloat = (!compact && leading == 0 && nextRegions.isEmpty) ? Self.edgeTrimPt : 0
            let rightTrim: CGFloat = (!compact && idx + 1 == parts.count) ? Self.edgeTrimPt : 0
            let columnWidth = CGFloat(compact ? part.shortWidth : part.width)
            let w = columnWidth - leftTrim - rightTrim
            let centerX = ceil(columnWidth / 2.0) - leftTrim
            if width + w > budget {
                break
            }

            let tile: NSBitmapImageRep
            if nextRegions.count < regions.count {
                let old = regions[nextRegions.count]
                if old.part == part
                    && old.centerX == centerX
                    && old.width == w
                    && old.tile.pixelsWide == Int(round(w * scale))
                {
                    tile = old.tile
                } else {
                    guard let built = Self.renderMetricTile(part: part, width: w, scale: scale, centerX: centerX) else {
                        break
                    }
                    tile = built
                }
            } else {
                guard let built = Self.renderMetricTile(part: part, width: w, scale: scale, centerX: centerX) else {
                    break
                }
                tile = built
            }

            nextRegions.append(
                RenderedMetricRegion(
                    part: part,
                    startX: width,
                    width: w,
                    centerX: centerX,
                    scale: scale,
                    tile: tile
                )
            )
            width += w
        }

        let totalWidth: CGFloat = nextRegions.isEmpty ? 0 : width
        let sameSignature = cachedSignature.map { $0.0 == showIcon && $0.1 == totalWidth && $0.2 == scale } ?? false
        if sameSignature && nextRegions == regions {
            return StatusItemRenderResult(
                image: nil,
                totalWidth: totalWidth,
                compact: compact,
                regions: nextRegions,
                accessibilityLabel: description,
                changed: false
            )
        }

        regions = nextRegions
        cachedSignature = (showIcon, totalWidth, scale)

        guard !nextRegions.isEmpty else {
            return StatusItemRenderResult(
                image: baseIcon,
                totalWidth: 0,
                compact: compact,
                regions: [],
                accessibilityLabel: description,
                changed: true
            )
        }

        guard let composite = Self.makeBitmap(width: totalWidth, scale: scale),
              let ctx = NSGraphicsContext(bitmapImageRep: composite)
        else {
            return StatusItemRenderResult(
                image: baseIcon,
                totalWidth: totalWidth,
                compact: compact,
                regions: nextRegions,
                accessibilityLabel: description,
                changed: true
            )
        }

        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = ctx
        NSRect(x: 0, y: 0, width: totalWidth, height: Self.heightPt).fill(using: .clear)

        if leading > 0, let icon = baseIcon {
            icon.draw(in: NSRect(x: 0, y: 0, width: leading, height: Self.heightPt))
        }

        for region in nextRegions {
            if region.startX > leading {
                NSColor.black.withAlphaComponent(0.7).setFill()
                NSRect(x: region.startX - 0.5, y: 3, width: 1, height: 16).fill()
            }
            region.tile.draw(in: NSRect(x: region.startX, y: 0, width: region.width, height: Self.heightPt))
        }
        NSGraphicsContext.restoreGraphicsState()

        let img = NSImage(size: composite.size)
        img.addRepresentation(composite)
        img.isTemplate = true

        return StatusItemRenderResult(
            image: img,
            totalWidth: totalWidth,
            compact: compact,
            regions: nextRegions,
            accessibilityLabel: description,
            changed: true
        )
    }

    /// Hit-tests a click point in status-button drawing coordinates (points from left edge of rendered image).
    /// Returns the matching column `index` (0..4) or `-1` if on icon / outside metrics.
    public func hitTest(pointX: CGFloat, buttonWidth: CGFloat? = nil, imageWidth: CGFloat? = nil) -> Int {
        let inset: CGFloat
        if let bw = buttonWidth, let iw = imageWidth {
            inset = (bw - iw) / 2.0
        } else {
            inset = 0
        }
        let x = pointX - inset
        for region in regions {
            if x >= region.startX && x < (region.startX + region.width) {
                return region.part.index
            }
        }
        return -1
    }

    private static func makeBitmap(width: CGFloat, scale: CGFloat) -> NSBitmapImageRep? {
        let pxW = max(1, Int(round(width * scale)))
        let pxH = max(1, Int(round(Self.heightPt * scale)))
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: pxW,
            pixelsHigh: pxH,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else {
            return nil
        }
        rep.size = NSSize(width: width, height: Self.heightPt)
        return rep
    }

    @discardableResult
    private static func drawText(
        _ string: String,
        width: CGFloat,
        centerX: CGFloat,
        centerY: CGFloat,
        fontSize: CGFloat
    ) -> CGFloat {
        var font = NSFont.monospacedDigitSystemFont(ofSize: fontSize, weight: .medium)
        var attrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: NSColor.black,
        ]
        var measured = (string as NSString).size(withAttributes: attrs)
        let maxTextWidth = max(4.0, width - 4.0)
        if measured.width > maxTextWidth && measured.width > 0 {
            let scaled = fontSize * maxTextWidth / measured.width
            font = NSFont.monospacedDigitSystemFont(ofSize: max(5.0, scaled), weight: .medium)
            attrs[.font] = font
            measured = (string as NSString).size(withAttributes: attrs)
        }
        let inset = 2.0 + measured.width / 2.0
        let clampedX = max(inset, min(centerX, width - inset))
        let origin = NSPoint(
            x: clampedX - measured.width / 2.0,
            y: centerY - measured.height / 2.0
        )
        (string as NSString).draw(at: origin, withAttributes: attrs)
        return clampedX
    }

    private static func renderMetricTile(
        part: MenuMetricColumn,
        width: CGFloat,
        scale: CGFloat,
        centerX: CGFloat
    ) -> NSBitmapImageRep? {
        guard let rep = makeBitmap(width: width, scale: scale),
              let ctx = NSGraphicsContext(bitmapImageRep: rep)
        else {
            return nil
        }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = ctx
        NSRect(x: 0, y: 0, width: width, height: Self.heightPt).fill(using: .clear)
        let adjustedX = drawText(part.value, width: width, centerX: centerX, centerY: 14, fontSize: 10.5)
        drawText(part.caption, width: width, centerX: adjustedX, centerY: 4, fontSize: 7.0)
        NSGraphicsContext.restoreGraphicsState()
        return rep
    }
}
