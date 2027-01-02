import AppKit
import Foundation

public struct WindowAppearanceRequest: Sendable, Equatable {
    public let appearanceMode: String
    public let themeId: String
    public let vibrancy: String

    public init(appearanceMode: String, themeId: String, vibrancy: String) {
        self.appearanceMode = appearanceMode
        self.themeId = themeId
        self.vibrancy = vibrancy
    }
}

/// Shell capability implementing `apply_window_appearance` for native AppKit windows.
@MainActor
public final class AppearanceController {
    public private(set) var currentRequest: WindowAppearanceRequest = WindowAppearanceRequest(
        appearanceMode: "system",
        themeId: "native",
        vibrancy: "standard"
    )

    public init() {}

    public func applyWindowAppearance(_ request: WindowAppearanceRequest, to window: NSWindow?) {
        currentRequest = request
        let nsAppearance: NSAppearance?
        switch request.appearanceMode {
        case "light":
            nsAppearance = NSAppearance(named: .aqua)
        case "dark":
            nsAppearance = NSAppearance(named: .darkAqua)
        default:
            nsAppearance = nil
        }

        NSApp?.appearance = nsAppearance
        guard let window else { return }
        window.appearance = nsAppearance

        if request.vibrancy == "off" {
            window.isOpaque = true
            window.backgroundColor = resolvedOpaqueBackground(themeId: request.themeId, appearance: window.effectiveAppearance)
        } else {
            window.isOpaque = false
            window.backgroundColor = .clear
        }
    }

    public func preferredVisualEffectMaterial() -> NSVisualEffectView.Material {
        switch currentRequest.vibrancy {
        case "off":
            return .windowBackground
        case "subtle":
            return .underWindowBackground
        default:
            switch currentRequest.themeId {
            case "oled": return .hudWindow
            case "graphite": return .sidebar
            case "paper": return .contentBackground
            default: return .underWindowBackground
            }
        }
    }

    private func resolvedOpaqueBackground(themeId: String, appearance: NSAppearance) -> NSColor {
        let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        switch (themeId, isDark) {
        case ("oled", true): return NSColor(calibratedRed: 0.015, green: 0.015, blue: 0.02, alpha: 1.0)
        case ("graphite", true): return NSColor(calibratedRed: 0.09, green: 0.10, blue: 0.12, alpha: 1.0)
        case ("paper", false): return NSColor(calibratedRed: 0.97, green: 0.96, blue: 0.94, alpha: 1.0)
        default: return .windowBackgroundColor
        }
    }
}
