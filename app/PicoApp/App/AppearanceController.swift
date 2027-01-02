import AppKit
import Combine
import Foundation

public struct WindowAppearanceRequest: Sendable, Equatable {
    public let appearanceMode: String
    public let themeId: String
    public let vibrancy: String
    public let accentId: String
    public let chartPaletteId: String

    public init(
        appearanceMode: String,
        themeId: String,
        vibrancy: String,
        accentId: String = "blue",
        chartPaletteId: String = "classic"
    ) {
        self.appearanceMode = appearanceMode
        self.themeId = themeId
        self.vibrancy = vibrancy
        self.accentId = accentId
        self.chartPaletteId = chartPaletteId
    }
}

/// Shell capability implementing `apply_window_appearance` and unified `PicoThemePalette` resolution
/// across AppKit windows, SwiftUI environment, and system appearance / accessibility changes.
@MainActor
public final class AppearanceController: ObservableObject {
    public private(set) var currentRequest: WindowAppearanceRequest = WindowAppearanceRequest(
        appearanceMode: "system",
        themeId: "native",
        vibrancy: "auto",
        accentId: "blue",
        chartPaletteId: "classic"
    )
    @Published public private(set) var resolvedTheme: PicoThemePalette = PicoThemePalette.resolve()

    private weak var observedWindow: NSWindow?
    private nonisolated(unsafe) var appearanceObservation: NSKeyValueObservation?
    private nonisolated(unsafe) var accessibilityObserver: NSObjectProtocol?

    public init() {
        refreshResolvedTheme(systemDark: Self.detectSystemDark())
        installSystemObservers()
    }

    deinit {
        appearanceObservation?.invalidate()
        if let obs = accessibilityObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
        }
    }

    private func installSystemObservers() {
        if let app = NSApp {
            appearanceObservation = app.observe(\.effectiveAppearance, options: [.new]) { [weak self] _, _ in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.reapplyForSystemChange()
                }
            }
        }
        accessibilityObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.reapplyForSystemChange()
            }
        }
    }

    private func reapplyForSystemChange() {
        applyWindowAppearance(currentRequest, to: observedWindow)
    }

    public func applyWindowAppearance(_ request: WindowAppearanceRequest, to window: NSWindow?) {
        currentRequest = request
        if let window {
            observedWindow = window
        }
        let targetWindow = window ?? observedWindow

        let norm = NormalizedAppearance(
            mode: request.appearanceMode,
            themeId: request.themeId,
            accentId: request.accentId,
            chartPaletteId: request.chartPaletteId,
            vibrancy: request.vibrancy
        )

        let nsAppearance: NSAppearance?
        switch norm.mode {
        case "light":
            nsAppearance = NSAppearance(named: .aqua)
        case "dark":
            nsAppearance = NSAppearance(named: .darkAqua)
        default:
            nsAppearance = nil
        }

        NSApp?.appearance = nsAppearance
        if let targetWindow {
            targetWindow.appearance = nsAppearance
        }

        let sysDark = Self.detectSystemDark(for: targetWindow)
        refreshResolvedTheme(systemDark: sysDark)

        guard let targetWindow else { return }
        if !resolvedTheme.vibrancyEnabled {
            targetWindow.isOpaque = true
            targetWindow.backgroundColor = resolvedTheme.surfaceCanvas.nsColor
        } else {
            // Allow behind-window NSVisualEffectView vibrancy on the sidebar ONLY;
            // the main detail canvas explicitly paints opaque `surfaceCanvas` over the right pane.
            targetWindow.isOpaque = false
            targetWindow.backgroundColor = .clear
        }
    }

    public func refreshResolvedTheme(systemDark: Bool) {
        let ws = NSWorkspace.shared
        resolvedTheme = PicoThemePalette.resolve(
            mode: currentRequest.appearanceMode,
            themeId: currentRequest.themeId,
            accentId: currentRequest.accentId,
            chartPaletteId: currentRequest.chartPaletteId,
            vibrancy: currentRequest.vibrancy,
            systemDark: systemDark,
            reduceTransparency: ws.accessibilityDisplayShouldReduceTransparency,
            increaseContrast: ws.accessibilityDisplayShouldIncreaseContrast,
            reduceMotion: ws.accessibilityDisplayShouldReduceMotion
        )
    }

    public func preferredVisualEffectMaterial() -> NSVisualEffectView.Material {
        guard resolvedTheme.vibrancyEnabled else { return .windowBackground }
        switch resolvedTheme.effectiveThemeId {
        case "oled": return .hudWindow
        case "graphite": return .sidebar
        case "paper": return .contentBackground
        default: return .underWindowBackground
        }
    }

    private static func detectSystemDark(for window: NSWindow? = nil) -> Bool {
        if let app = window?.effectiveAppearance ?? NSApp?.effectiveAppearance {
            return app.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        }
        let style = UserDefaults.standard.string(forKey: "AppleInterfaceStyle")
        return style?.caseInsensitiveCompare("Dark") == .orderedSame
    }
}
