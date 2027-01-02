import AppKit
import SwiftUI

/// Unified typography tokens shared across SwiftUI views, AppKit NSTableView cells, and Canvas axes.
public enum PicoTypography {
    public static let kpiSize: CGFloat = 22
    public static let titleSize: CGFloat = 15
    public static let sectionSize: CGFloat = 14
    public static let bodySize: CGFloat = 13.5
    public static let controlSize: CGFloat = 12.5
    public static let microSize: CGFloat = 11

    // SwiftUI Fonts
    public static let kpi: Font = .system(size: kpiSize, weight: .semibold, design: .default).monospacedDigit()
    public static let title: Font = .system(size: titleSize, weight: .semibold)
    public static let section: Font = .system(size: sectionSize, weight: .semibold)
    public static let body: Font = .system(size: bodySize, weight: .regular)
    public static let bodyMedium: Font = .system(size: bodySize, weight: .medium)
    public static let bodyMonoDigits: Font = .system(size: bodySize, weight: .regular).monospacedDigit()
    public static let control: Font = .system(size: controlSize, weight: .medium)
    public static let controlMonoDigits: Font = .system(size: controlSize, weight: .medium).monospacedDigit()
    public static let micro: Font = .system(size: microSize, weight: .regular)
    public static let microMonoDigits: Font = .system(size: microSize, weight: .regular).monospacedDigit()
    public static let code: Font = .system(size: controlSize, weight: .regular, design: .monospaced)
    public static let codeMicro: Font = .system(size: microSize, weight: .regular, design: .monospaced)

    // AppKit NSFonts for NSTableView & Canvas / CoreGraphics
    public static var nsBody: NSFont { .systemFont(ofSize: controlSize, weight: .regular) }
    public static var nsBodyMedium: NSFont { .systemFont(ofSize: controlSize, weight: .medium) }
    public static var nsMonoDigits: NSFont { .monospacedDigitSystemFont(ofSize: controlSize, weight: .regular) }
    public static var nsMonoDigitsMedium: NSFont { .monospacedDigitSystemFont(ofSize: controlSize, weight: .medium) }
    public static var nsMicro: NSFont { .systemFont(ofSize: microSize, weight: .regular) }
    public static var nsMicroMonoDigits: NSFont { .monospacedDigitSystemFont(ofSize: microSize, weight: .regular) }
    public static var nsCode: NSFont { .monospacedSystemFont(ofSize: controlSize, weight: .regular) }
}
