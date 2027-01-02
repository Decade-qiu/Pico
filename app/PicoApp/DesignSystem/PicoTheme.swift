import AppKit
import SwiftUI

/// RGBA color descriptor usable across both SwiftUI (`Color`) and AppKit/CoreGraphics (`NSColor`/`CGColor`).
public struct PicoRGBA: Sendable, Equatable, Hashable {
    public let r: Double
    public let g: Double
    public let b: Double
    public let a: Double

    public init(r: Double, g: Double, b: Double, a: Double = 1.0) {
        self.r = r
        self.g = g
        self.b = b
        self.a = a
    }

    public init(hex: UInt32, alpha: Double = 1.0) {
        self.r = Double((hex >> 16) & 0xFF) / 255.0
        self.g = Double((hex >> 8) & 0xFF) / 255.0
        self.b = Double(hex & 0xFF) / 255.0
        self.a = alpha
    }

    public var color: Color {
        Color(.sRGB, red: r, green: g, blue: b, opacity: a)
    }

    public var nsColor: NSColor {
        NSColor(srgbRed: r, green: g, blue: b, alpha: a)
    }

    public var cgColor: CGColor {
        nsColor.cgColor
    }
}

public struct NormalizedAppearance: Sendable, Equatable {
    public let mode: String          // system | light | dark
    public let themeId: String       // native | oled | graphite | paper
    public let accentId: String      // blue | sky | indigo | purple | pink | orange | green | graphite
    public let chartPaletteId: String // classic | blueGreen | cyanOrange | violetTeal | tealRose | slateAmber | oliveCopper | indigoSand
    public let vibrancy: String      // auto | on | off

    public static let validModes: Set<String> = ["system", "light", "dark"]
    public static let validThemes: Set<String> = ["native", "oled", "graphite", "paper"]
    public static let validAccents: Set<String> = ["blue", "sky", "indigo", "purple", "pink", "orange", "green", "graphite"]
    public static let validChartPalettes: Set<String> = [
        "classic", "blueGreen", "cyanOrange", "violetTeal",
        "tealRose", "slateAmber", "oliveCopper", "indigoSand",
    ]
    public static let validVibrancy: Set<String> = ["auto", "on", "off"]

    public init(
        mode: String = "system",
        themeId: String = "native",
        accentId: String = "blue",
        chartPaletteId: String = "classic",
        vibrancy: String = "auto"
    ) {
        self.mode = Self.validModes.contains(mode) ? mode : "system"
        self.themeId = Self.validThemes.contains(themeId) ? themeId : "native"
        self.accentId = Self.validAccents.contains(accentId) ? accentId : "blue"
        self.chartPaletteId = Self.validChartPalettes.contains(chartPaletteId) ? chartPaletteId : "classic"
        self.vibrancy = Self.validVibrancy.contains(vibrancy) ? vibrancy : "auto"
    }

    public func isDark(systemDark: Bool) -> Bool {
        switch mode {
        case "dark": return true
        case "light": return false
        default: return systemDark
        }
    }

    /// Mirrors `core/pico-core/src/appearance.rs::effective_theme_id`.
    public func effectiveThemeId(isDark: Bool) -> String {
        switch themeId {
        case "oled" where isDark: return "oled"
        case "paper" where !isDark: return "paper"
        case "graphite": return "graphite"
        default: return "native"
        }
    }

    /// Mirrors `core/pico-core/src/appearance.rs::vibrancy_enabled`, also honoring Reduce Transparency.
    public func vibrancyEnabled(isDark: Bool, reduceTransparency: Bool = false) -> Bool {
        if reduceTransparency { return false }
        switch vibrancy {
        case "on": return true
        case "off": return false
        default: return effectiveThemeId(isDark: isDark) != "oled"
        }
    }
}

public struct PicoThemePalette: Sendable, Equatable {
    public let normalized: NormalizedAppearance
    public let isDark: Bool
    public let effectiveThemeId: String
    public let vibrancyEnabled: Bool
    public let increaseContrast: Bool
    public let reduceMotion: Bool

    // Surfaces
    public let surfaceCanvas: PicoRGBA
    public let surfaceSidebar: PicoRGBA
    public let surfaceToolbar: PicoRGBA
    public let surfaceCard: PicoRGBA
    public let surfaceElevated: PicoRGBA
    public let surfaceSegmentedActive: PicoRGBA
    public let surfaceSubtle: PicoRGBA
    public let surfaceControl: PicoRGBA
    public let surfaceControlHover: PicoRGBA
    public let surfaceHover: PicoRGBA
    public let surfaceNavHover: PicoRGBA
    public let separator: PicoRGBA
    public let separatorSubtle: PicoRGBA

    // Labels
    public let labelPrimary: PicoRGBA
    public let labelSecondary: PicoRGBA
    public let labelTertiary: PicoRGBA

    // Accent & Ranking
    public let accent: PicoRGBA
    public let accentFg: PicoRGBA
    public let accentSoft: PicoRGBA
    public let accentBorder: PicoRGBA
    public let rankTrack: PicoRGBA
    public let rankFill: PicoRGBA
    public let rankFillSelected: PicoRGBA
    public let rankBgFill: PicoRGBA
    public let chartLockLine: PicoRGBA
    public let chartLockBand: PicoRGBA

    // Chart & Traffic Direction
    public let metricDown: PicoRGBA
    public let metricDownSoft: PicoRGBA
    public let metricDownFill: PicoRGBA
    public let metricDownFillFade: PicoRGBA
    public let metricDownCmp: PicoRGBA
    public let metricDownAxis: PicoRGBA
    public let metricDownAxisLine: PicoRGBA
    public let metricUp: PicoRGBA
    public let metricUpSoft: PicoRGBA
    public let metricUpFill: PicoRGBA
    public let metricUpFillFade: PicoRGBA
    public let metricUpCmp: PicoRGBA
    public let metricUpAxis: PicoRGBA
    public let metricUpAxisLine: PicoRGBA
    public let listDown: PicoRGBA
    public let listUp: PicoRGBA
    public let chartXLabel: PicoRGBA
    public let chartGrid: PicoRGBA

    // Status, Routing Mode & Coverage
    public let statusOk: PicoRGBA
    public let statusOkSoft: PicoRGBA
    public let statusWarn: PicoRGBA
    public let statusWarnSoft: PicoRGBA
    public let statusDanger: PicoRGBA
    public let statusDangerSoft: PicoRGBA
    public let modeRule: PicoRGBA
    public let modeRuleSoft: PicoRGBA
    public let modeGlobal: PicoRGBA
    public let modeGlobalSoft: PicoRGBA
    public let covCollected: PicoRGBA
    public let covUncollected: PicoRGBA
    public let covFuture: PicoRGBA

    /// 10-color ranking underline bar palette matching original Pico `OverviewPage.tsx`.
    public static let itemPalette: [PicoRGBA] = [
        PicoRGBA(hex: 0x0A84FF),
        PicoRGBA(hex: 0x30B0C7),
        PicoRGBA(hex: 0x34C759),
        PicoRGBA(hex: 0xFF9F0A),
        PicoRGBA(hex: 0xAF52DE),
        PicoRGBA(hex: 0xFF375F),
        PicoRGBA(hex: 0x5856D6),
        PicoRGBA(hex: 0x32ADE6),
        PicoRGBA(hex: 0xFF6B35),
        PicoRGBA(hex: 0x00C7BE),
    ]

    public static func itemBarColor(at index: Int) -> Color {
        itemPalette[abs(index) % itemPalette.count].color
    }

    public static func resolve(
        mode: String = "system",
        themeId: String = "native",
        accentId: String = "blue",
        chartPaletteId: String = "classic",
        vibrancy: String = "auto",
        systemDark: Bool = false,
        reduceTransparency: Bool = false,
        increaseContrast: Bool = false,
        reduceMotion: Bool = false
    ) -> PicoThemePalette {
        let norm = NormalizedAppearance(
            mode: mode,
            themeId: themeId,
            accentId: accentId,
            chartPaletteId: chartPaletteId,
            vibrancy: vibrancy
        )
        let dark = norm.isDark(systemDark: systemDark)
        let effTheme = norm.effectiveThemeId(isDark: dark)
        let vib = norm.vibrancyEnabled(isDark: dark, reduceTransparency: reduceTransparency)

        // 1. Base Light / Dark surfaces & labels (exact app.css & ui-design-tokens.json values)
        var surfaceCanvas = dark ? PicoRGBA(hex: 0x1C1C1E) : PicoRGBA(hex: 0xFFFFFF)
        var surfaceSidebar = dark ? PicoRGBA(hex: 0x1C1C1E) : PicoRGBA(hex: 0xF5F5F7)
        var surfaceToolbar = dark ? PicoRGBA(hex: 0x1C1C1E, alpha: 0.86) : PicoRGBA(hex: 0xFFFFFF, alpha: 0.88)
        var surfaceCard = dark ? PicoRGBA(hex: 0x262629) : PicoRGBA(hex: 0xF6F6F7)
        var surfaceElevated = dark ? PicoRGBA(hex: 0x323236) : PicoRGBA(hex: 0xFFFFFF)
        var surfaceSegmentedActive = dark ? PicoRGBA(hex: 0x545458) : PicoRGBA(hex: 0xFFFFFF)
        let surfaceSubtle = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.03) : PicoRGBA(hex: 0x000000, alpha: 0.026)
        let surfaceControl = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.085) : PicoRGBA(hex: 0x000000, alpha: 0.055)
        let surfaceControlHover = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.13) : PicoRGBA(hex: 0x000000, alpha: 0.09)
        let surfaceHover = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.045) : PicoRGBA(hex: 0x000000, alpha: 0.03)
        let surfaceNavHover = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.07) : PicoRGBA(hex: 0x000000, alpha: 0.05)
        let sepAlpha = increaseContrast ? (dark ? 0.24 : 0.22) : (dark ? 0.075 : 0.065)
        let separator = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: sepAlpha) : PicoRGBA(hex: 0x000000, alpha: sepAlpha)
        let separatorSubtle = dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.055) : PicoRGBA(hex: 0x000000, alpha: 0.05)

        var labelPrimary = dark ? PicoRGBA(hex: 0xF5F5F7) : PicoRGBA(hex: 0x1D1D1F)
        var labelSecondary = dark ? PicoRGBA(hex: 0xA8A8AE) : PicoRGBA(hex: 0x58585E)
        var labelTertiary = dark ? PicoRGBA(hex: 0x78787E) : PicoRGBA(hex: 0x86868B)

        // 2. Theme overrides (oled / graphite / paper)
        switch (effTheme, dark) {
        case ("oled", true):
            surfaceCanvas = PicoRGBA(hex: 0x000000)
            surfaceSidebar = PicoRGBA(hex: 0x000000)
            surfaceToolbar = PicoRGBA(hex: 0x000000, alpha: 0.92)
            surfaceCard = PicoRGBA(hex: 0x111113)
            surfaceElevated = PicoRGBA(hex: 0x1C1C1E)
            surfaceSegmentedActive = PicoRGBA(hex: 0x3A3A3C)
        case ("graphite", false):
            surfaceCanvas = PicoRGBA(hex: 0xEEF0F3)
            surfaceSidebar = PicoRGBA(hex: 0xE6E9ED)
            surfaceToolbar = PicoRGBA(hex: 0xEEF0F3, alpha: 0.90)
            surfaceCard = PicoRGBA(hex: 0xE4E7EB)
            surfaceElevated = PicoRGBA(hex: 0xF7F8FA)
            surfaceSegmentedActive = PicoRGBA(hex: 0xFFFFFF)
            labelPrimary = PicoRGBA(hex: 0x1F242B)
            labelSecondary = PicoRGBA(hex: 0x5B6570)
        case ("graphite", true):
            surfaceCanvas = PicoRGBA(hex: 0x16181C)
            surfaceSidebar = PicoRGBA(hex: 0x121417)
            surfaceToolbar = PicoRGBA(hex: 0x16181C, alpha: 0.90)
            surfaceCard = PicoRGBA(hex: 0x1E2126)
            surfaceElevated = PicoRGBA(hex: 0x2A2E34)
            surfaceSegmentedActive = PicoRGBA(hex: 0x3F4550)
            labelPrimary = PicoRGBA(hex: 0xE8EAED)
            labelSecondary = PicoRGBA(hex: 0xA7ADB6)
        case ("paper", false):
            surfaceCanvas = PicoRGBA(hex: 0xF6F0E6)
            surfaceSidebar = PicoRGBA(hex: 0xEFE6D8)
            surfaceToolbar = PicoRGBA(hex: 0xF6F0E6, alpha: 0.92)
            surfaceCard = PicoRGBA(hex: 0xEFE6D8)
            surfaceElevated = PicoRGBA(hex: 0xFBF7F0)
            surfaceSegmentedActive = PicoRGBA(hex: 0xFFFDF8)
            labelPrimary = PicoRGBA(hex: 0x2C241C)
            labelSecondary = PicoRGBA(hex: 0x6B5E52)
            labelTertiary = PicoRGBA(hex: 0x8D7F72)
        default:
            break
        }

        // 3. Accent resolution (8 presets)
        let accentTokens = resolveAccent(norm.accentId, dark: dark)

        // 4. Chart palette resolution (8 presets)
        let chartTokens = resolveChartPalette(norm.chartPaletteId, dark: dark)

        return PicoThemePalette(
            normalized: norm,
            isDark: dark,
            effectiveThemeId: effTheme,
            vibrancyEnabled: vib,
            increaseContrast: increaseContrast,
            reduceMotion: reduceMotion,
            surfaceCanvas: surfaceCanvas,
            surfaceSidebar: surfaceSidebar,
            surfaceToolbar: surfaceToolbar,
            surfaceCard: surfaceCard,
            surfaceElevated: surfaceElevated,
            surfaceSegmentedActive: surfaceSegmentedActive,
            surfaceSubtle: surfaceSubtle,
            surfaceControl: surfaceControl,
            surfaceControlHover: surfaceControlHover,
            surfaceHover: surfaceHover,
            surfaceNavHover: surfaceNavHover,
            separator: separator,
            separatorSubtle: separatorSubtle,
            labelPrimary: labelPrimary,
            labelSecondary: labelSecondary,
            labelTertiary: labelTertiary,
            accent: accentTokens.accent,
            accentFg: accentTokens.accentFg,
            accentSoft: accentTokens.accentSoft,
            accentBorder: accentTokens.accentBorder,
            rankTrack: dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.07) : PicoRGBA(hex: 0x000000, alpha: 0.05),
            rankFill: accentTokens.rankFill,
            rankFillSelected: accentTokens.rankFillSelected,
            rankBgFill: accentTokens.rankBgFill,
            chartLockLine: accentTokens.chartLockLine,
            chartLockBand: accentTokens.chartLockBand,
            metricDown: chartTokens.down,
            metricDownSoft: chartTokens.downSoft,
            metricDownFill: chartTokens.downFill,
            metricDownFillFade: chartTokens.downFillFade,
            metricDownCmp: chartTokens.downCmp,
            metricDownAxis: chartTokens.downAxis,
            metricDownAxisLine: chartTokens.downAxisLine,
            metricUp: chartTokens.up,
            metricUpSoft: chartTokens.upSoft,
            metricUpFill: chartTokens.upFill,
            metricUpFillFade: chartTokens.upFillFade,
            metricUpCmp: chartTokens.upCmp,
            metricUpAxis: chartTokens.upAxis,
            metricUpAxisLine: chartTokens.upAxisLine,
            listDown: chartTokens.listDown,
            listUp: chartTokens.listUp,
            chartXLabel: dark ? PicoRGBA(hex: 0xEBEBF5, alpha: 0.54) : PicoRGBA(hex: 0x3C3C43, alpha: 0.58),
            chartGrid: dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.045) : PicoRGBA(hex: 0x000000, alpha: 0.04),
            statusOk: dark ? PicoRGBA(hex: 0x30D158) : PicoRGBA(hex: 0x24A148),
            statusOkSoft: dark ? PicoRGBA(hex: 0x30D158, alpha: 0.15) : PicoRGBA(hex: 0x24A148, alpha: 0.12),
            statusWarn: dark ? PicoRGBA(hex: 0xFF9F0A) : PicoRGBA(hex: 0xC77700),
            statusWarnSoft: dark ? PicoRGBA(hex: 0xFF9F0A, alpha: 0.16) : PicoRGBA(hex: 0xC77700, alpha: 0.13),
            statusDanger: dark ? PicoRGBA(hex: 0xFF453A) : PicoRGBA(hex: 0xD93025),
            statusDangerSoft: dark ? PicoRGBA(hex: 0xFF453A, alpha: 0.16) : PicoRGBA(hex: 0xD93025, alpha: 0.11),
            modeRule: dark ? PicoRGBA(hex: 0x5EB884) : PicoRGBA(hex: 0x2F7D56),
            modeRuleSoft: dark ? PicoRGBA(hex: 0x5EB884, alpha: 0.13) : PicoRGBA(hex: 0x2F7D56, alpha: 0.11),
            modeGlobal: dark ? PicoRGBA(hex: 0xE5A13E) : PicoRGBA(hex: 0xB86E0C),
            modeGlobalSoft: dark ? PicoRGBA(hex: 0xE5A13E, alpha: 0.14) : PicoRGBA(hex: 0xB86E0C, alpha: 0.11),
            covCollected: dark ? PicoRGBA(hex: 0x30D158, alpha: 0.68) : PicoRGBA(hex: 0x24A148, alpha: 0.72),
            covUncollected: dark ? PicoRGBA(hex: 0xFF9F0A, alpha: 0.74) : PicoRGBA(hex: 0xD98A00, alpha: 0.68),
            covFuture: dark ? PicoRGBA(hex: 0xFFFFFF, alpha: 0.07) : PicoRGBA(hex: 0x000000, alpha: 0.055)
        )
    }

    private struct AccentTokens {
        let accent: PicoRGBA
        let accentFg: PicoRGBA
        let accentSoft: PicoRGBA
        let accentBorder: PicoRGBA
        let rankFill: PicoRGBA
        let rankFillSelected: PicoRGBA
        let rankBgFill: PicoRGBA
        let chartLockLine: PicoRGBA
        let chartLockBand: PicoRGBA
    }

    private static func resolveAccent(_ id: String, dark: Bool) -> AccentTokens {
        func make(_ hex: UInt32, fg: UInt32, softA: Double, borderA: Double, rfA: Double, rfsHex: UInt32? = nil, rfsA: Double, rbgA: Double, lockHex: UInt32? = nil, lockA: Double, bandA: Double) -> AccentTokens {
            let lh = lockHex ?? hex
            let sh = rfsHex ?? hex
            return AccentTokens(
                accent: PicoRGBA(hex: hex),
                accentFg: PicoRGBA(hex: fg),
                accentSoft: PicoRGBA(hex: hex, alpha: softA),
                accentBorder: PicoRGBA(hex: hex, alpha: borderA),
                rankFill: PicoRGBA(hex: hex, alpha: rfA),
                rankFillSelected: PicoRGBA(hex: sh, alpha: rfsA),
                rankBgFill: PicoRGBA(hex: hex, alpha: rbgA),
                chartLockLine: PicoRGBA(hex: lh, alpha: lockA),
                chartLockBand: PicoRGBA(hex: hex, alpha: bandA)
            )
        }
        switch (id, dark) {
        case ("indigo", false):
            return make(0x55538F, fg: 0xFFFFFF, softA: 0.12, borderA: 0.30, rfA: 0.22, rfsA: 0.65, rbgA: 0.055, lockA: 0.80, bandA: 0.10)
        case ("indigo", true):
            return make(0x8B89C4, fg: 0x1D1D1F, softA: 0.20, borderA: 0.38, rfA: 0.34, rfsA: 0.80, rbgA: 0.10, lockA: 0.85, bandA: 0.14)
        case ("purple", false):
            return make(0x7D5D90, fg: 0xFFFFFF, softA: 0.12, borderA: 0.30, rfA: 0.22, rfsA: 0.65, rbgA: 0.055, lockA: 0.80, bandA: 0.10)
        case ("purple", true):
            return make(0xB394C4, fg: 0x1D1D1F, softA: 0.20, borderA: 0.38, rfA: 0.34, rfsA: 0.80, rbgA: 0.10, lockA: 0.85, bandA: 0.14)
        case ("pink", false):
            return make(0xB0556C, fg: 0xFFFFFF, softA: 0.12, borderA: 0.30, rfA: 0.22, rfsA: 0.65, rbgA: 0.055, lockA: 0.80, bandA: 0.10)
        case ("pink", true):
            return make(0xD08AA0, fg: 0x1D1D1F, softA: 0.20, borderA: 0.38, rfA: 0.34, rfsA: 0.80, rbgA: 0.10, lockA: 0.85, bandA: 0.14)
        case ("orange", false):
            return make(0xB87A38, fg: 0xFFFFFF, softA: 0.14, borderA: 0.32, rfA: 0.24, rfsA: 0.70, rbgA: 0.06, lockA: 0.85, bandA: 0.12)
        case ("orange", true):
            return make(0xD4A56A, fg: 0x1D1D1F, softA: 0.20, borderA: 0.38, rfA: 0.34, rfsA: 0.82, rbgA: 0.10, lockA: 0.88, bandA: 0.16)
        case ("green", false):
            return make(0x2F7D56, fg: 0xFFFFFF, softA: 0.14, borderA: 0.32, rfA: 0.24, rfsA: 0.70, rbgA: 0.06, lockA: 0.85, bandA: 0.12)
        case ("green", true):
            return make(0x62B484, fg: 0x052E12, softA: 0.20, borderA: 0.38, rfA: 0.34, rfsA: 0.82, rbgA: 0.10, lockA: 0.88, bandA: 0.16)
        case ("graphite", false):
            return make(0x8E8E93, fg: 0x1D1D1F, softA: 0.16, borderA: 0.34, rfA: 0.26, rfsHex: 0x636366, rfsA: 0.72, rbgA: 0.07, lockHex: 0x636366, lockA: 0.85, bandA: 0.14)
        case ("graphite", true):
            return make(0x98989D, fg: 0x1D1D1F, softA: 0.22, borderA: 0.40, rfA: 0.34, rfsHex: 0xAEAEB2, rfsA: 0.82, rbgA: 0.10, lockHex: 0xAEAEB2, lockA: 0.88, bandA: 0.16)
        case ("sky", false):
            return make(0x2F86A8, fg: 0xFFFFFF, softA: 0.14, borderA: 0.32, rfA: 0.24, rfsA: 0.70, rbgA: 0.06, lockA: 0.85, bandA: 0.12)
        case ("sky", true):
            return make(0x6AAFC8, fg: 0x062433, softA: 0.20, borderA: 0.38, rfA: 0.34, rfsA: 0.82, rbgA: 0.10, lockA: 0.88, bandA: 0.16)
        case (_, true): // blue dark
            return AccentTokens(
                accent: PicoRGBA(hex: 0x0A84FF),
                accentFg: PicoRGBA(hex: 0xFFFFFF),
                accentSoft: PicoRGBA(hex: 0x0A84FF, alpha: 0.18),
                accentBorder: PicoRGBA(hex: 0x0A84FF, alpha: 0.36),
                rankFill: PicoRGBA(hex: 0x3CA3F7, alpha: 0.34),
                rankFillSelected: PicoRGBA(hex: 0x0A84FF, alpha: 0.80),
                rankBgFill: PicoRGBA(hex: 0x0A84FF, alpha: 0.09),
                chartLockLine: PicoRGBA(hex: 0x0A84FF, alpha: 0.85),
                chartLockBand: PicoRGBA(hex: 0x0A84FF, alpha: 0.14)
            )
        default: // blue light
            return make(0x007AFF, fg: 0xFFFFFF, softA: 0.11, borderA: 0.28, rfA: 0.22, rfsA: 0.65, rbgA: 0.055, lockA: 0.80, bandA: 0.10)
        }
    }

    private struct ChartTokens {
        let down: PicoRGBA
        let downSoft: PicoRGBA
        let downFill: PicoRGBA
        let downFillFade: PicoRGBA
        let downCmp: PicoRGBA
        let downAxis: PicoRGBA
        let downAxisLine: PicoRGBA
        let up: PicoRGBA
        let upSoft: PicoRGBA
        let upFill: PicoRGBA
        let upFillFade: PicoRGBA
        let upCmp: PicoRGBA
        let upAxis: PicoRGBA
        let upAxisLine: PicoRGBA
        let listDown: PicoRGBA
        let listUp: PicoRGBA
    }

    private static func resolveChartPalette(_ id: String, dark: Bool) -> ChartTokens {
        func make(
            _ downHex: UInt32,
            _ upHex: UInt32,
            downAxisHex: UInt32? = nil,
            upAxisHex: UInt32? = nil,
            listDownHex: UInt32? = nil,
            listUpHex: UInt32? = nil
        ) -> ChartTokens {
            let da = downAxisHex ?? downHex
            let ua = upAxisHex ?? upHex
            let ld = listDownHex ?? downHex
            let lu = listUpHex ?? upHex
            return ChartTokens(
                down: PicoRGBA(hex: downHex),
                downSoft: PicoRGBA(hex: downHex, alpha: dark ? 0.18 : 0.14),
                downFill: PicoRGBA(hex: downHex, alpha: dark ? 0.24 : 0.22),
                downFillFade: PicoRGBA(hex: downHex, alpha: dark ? 0.04 : 0.03),
                downCmp: PicoRGBA(hex: downHex, alpha: dark ? 0.58 : 0.52),
                downAxis: PicoRGBA(hex: da, alpha: 0.85),
                downAxisLine: PicoRGBA(hex: downHex, alpha: dark ? 0.24 : 0.22),
                up: PicoRGBA(hex: upHex),
                upSoft: PicoRGBA(hex: upHex, alpha: dark ? 0.18 : 0.14),
                upFill: PicoRGBA(hex: upHex, alpha: dark ? 0.22 : 0.20),
                upFillFade: PicoRGBA(hex: upHex, alpha: 0.03),
                upCmp: PicoRGBA(hex: upHex, alpha: dark ? 0.54 : 0.50),
                upAxis: PicoRGBA(hex: ua, alpha: 0.85),
                upAxisLine: PicoRGBA(hex: upHex, alpha: dark ? 0.24 : 0.22),
                listDown: PicoRGBA(hex: ld),
                listUp: PicoRGBA(hex: lu)
            )
        }

        switch (id, dark) {
        case ("blueGreen", false):
            return make(0x0B7BE5, 0x179C52)
        case ("blueGreen", true):
            return make(0x4DABFF, 0x34D375, downAxisHex: 0x7DC4FF, upAxisHex: 0x5CE094)
        case ("cyanOrange", false):
            return make(0x0E8A9A, 0xE07A1F, upAxisHex: 0xC46212, listUpHex: 0xC46A16)
        case ("cyanOrange", true):
            return make(0x64D2FF, 0xFF9F0A, downAxisHex: 0x8CE0FF, upAxisHex: 0xFFB84D)
        case ("violetTeal", false):
            return make(0x5856D6, 0x0F9D9A)
        case ("violetTeal", true):
            return make(0x7D7AFF, 0x64D2FF, downAxisHex: 0xA8A6FF, upAxisHex: 0x8CE0FF)
        case ("tealRose", false):
            return make(0x2F8F86, 0xC2657C)
        case ("tealRose", true):
            return make(0x5CB8AE, 0xD992A4, downAxisHex: 0x7ECEC4, upAxisHex: 0xE6B0BE)
        case ("slateAmber", false):
            return make(0x5D7388, 0xC48945, upAxisHex: 0xA87030, listUpHex: 0xB87A38)
        case ("slateAmber", true):
            return make(0x8AA0B3, 0xD4A56A, downAxisHex: 0xB0C2D0, upAxisHex: 0xE2BE8C)
        case ("oliveCopper", false):
            return make(0x6A8A62, 0xB56D4A)
        case ("oliveCopper", true):
            return make(0x8FB086, 0xD49272, downAxisHex: 0xB0CCA8, upAxisHex: 0xE2B096)
        case ("indigoSand", false):
            return make(0x5C6B9A, 0xB08968)
        case ("indigoSand", true):
            return make(0x8B97C4, 0xD0B08A, downAxisHex: 0xB0BADC, upAxisHex: 0xE0C8A8)
        case (_, true): // classic dark
            return make(0x3CA3F7, 0xF25C82, downAxisHex: 0x68B9FC, upAxisHex: 0xF57696, listDownHex: 0x4DABFF, listUpHex: 0x34D375)
        default: // classic light
            return make(0x218CE0, 0xDF3F67, downAxisHex: 0x1C7AC6, upAxisHex: 0xCD345C, listDownHex: 0x0B7BE5, listUpHex: 0x179C52)
        }
    }
}

private struct PicoThemeEnvironmentKey: EnvironmentKey {
    static let defaultValue: PicoThemePalette = PicoThemePalette.resolve()
}

extension EnvironmentValues {
    public var picoTheme: PicoThemePalette {
        get { self[PicoThemeEnvironmentKey.self] }
        set { self[PicoThemeEnvironmentKey.self] = newValue }
    }
}
