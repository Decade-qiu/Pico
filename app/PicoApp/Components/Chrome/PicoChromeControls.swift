import AppKit
import SwiftUI

// MARK: - Native Sidebar Vibrancy & Window Dragging Helpers

/// True macOS behind-window sidebar vibrancy strictly scoped to the left sidebar column.
/// Falls back cleanly to opaque `surfaceSidebar` when vibrancy is off or Reduce Transparency is active.
public struct SidebarVisualEffectBackground: NSViewRepresentable {
    public let vibrancyEnabled: Bool
    public let material: NSVisualEffectView.Material
    public let fallbackColor: NSColor

    public init(
        vibrancyEnabled: Bool,
        material: NSVisualEffectView.Material = .sidebar,
        fallbackColor: NSColor
    ) {
        self.vibrancyEnabled = vibrancyEnabled
        self.material = material
        self.fallbackColor = fallbackColor
    }

    public func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.blendingMode = .behindWindow
        view.wantsLayer = true
        update(view)
        return view
    }

    public func updateNSView(_ nsView: NSVisualEffectView, context: Context) {
        update(nsView)
    }

    private func update(_ view: NSVisualEffectView) {
        view.material = material
        view.state = vibrancyEnabled ? .followsWindowActiveState : .inactive
        if vibrancyEnabled {
            view.layer?.backgroundColor = NSColor.clear.cgColor
        } else {
            view.layer?.backgroundColor = fallbackColor.cgColor
        }
    }
}

/// Transparent hit-testable drag surface enabling native macOS window dragging on the 48pt topbar
/// and sidebar brand area without interfering with interactive buttons.
public struct WindowDragArea: NSViewRepresentable {
    public init() {}

    public func makeNSView(context: Context) -> NSView {
        DragHostingView()
    }

    public func updateNSView(_ nsView: NSView, context: Context) {}

    private final class DragHostingView: NSView {
        override var mouseDownCanMoveWindow: Bool { true }

        override func mouseDown(with event: NSEvent) {
            window?.performDrag(with: event)
        }
    }
}

// MARK: - Exact 1:1 Original Pico Controls (`.macos-segmented`, `.macos-icon-btn`, pills)

public struct PicoSegmentedOption<Value: Hashable>: Identifiable {
    public let id: Value
    public let value: Value
    public let label: String
    public let help: String?

    public init(value: Value, label: String, help: String? = nil) {
        self.id = value
        self.value = value
        self.label = label
        self.help = help
    }
}

/// Exact 1:1 SwiftUI implementation of `.macos-segmented` + `.macos-segmented-btn` from original Pico.
public struct PicoSegmentedControl<Value: Hashable>: View {
    @Environment(\.picoTheme) private var theme

    public let options: [PicoSegmentedOption<Value>]
    public let selection: Value
    public let compact: Bool
    public let monospaced: Bool
    public let onSelect: (Value) -> Void

    public init(
        options: [PicoSegmentedOption<Value>],
        selection: Value,
        compact: Bool = false,
        monospaced: Bool = false,
        onSelect: @escaping (Value) -> Void
    ) {
        self.options = options
        self.selection = selection
        self.compact = compact
        self.monospaced = monospaced
        self.onSelect = onSelect
    }

    public var body: some View {
        HStack(spacing: 1) {
            ForEach(options) { opt in
                let active = opt.value == selection
                Button {
                    onSelect(opt.value)
                } label: {
                    Text(opt.label)
                        .font(monospaced ? PicoTypography.controlMonoDigits : PicoTypography.control)
                        .lineLimit(1)
                        .padding(.horizontal, compact ? 7 : 9)
                        .frame(height: compact ? 21 : 23)
                        .foregroundStyle(active ? theme.labelPrimary.color : theme.labelSecondary.color)
                        .background(
                            RoundedRectangle(cornerRadius: 6)
                                .fill(active ? theme.surfaceSegmentedActive.color : Color.clear)
                                .shadow(
                                    color: active ? Color.black.opacity(theme.isDark ? 0.38 : 0.09) : .clear,
                                    radius: active ? 1.5 : 0,
                                    y: active ? 0.8 : 0
                                )
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 6))
                }
                .buttonStyle(.plain)
                .help(opt.help ?? "")
            }
        }
        .padding(2)
        .background(
            RoundedRectangle(cornerRadius: 8)
                .fill(theme.surfaceControl.color)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(theme.separator.color, lineWidth: 0.5)
        )
    }
}

/// Exact 28×28 `.macos-icon-btn` from original Pico.
public struct PicoIconButton: View {
    @Environment(\.picoTheme) private var theme

    public let systemImage: String
    public let helpText: String
    public let active: Bool
    public let disabled: Bool
    public let action: () -> Void

    @State private var isHovered = false

    public init(
        systemImage: String,
        helpText: String = "",
        active: Bool = false,
        disabled: Bool = false,
        action: @escaping () -> Void
    ) {
        self.systemImage = systemImage
        self.helpText = helpText
        self.active = active
        self.disabled = disabled
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.system(size: systemImage == "sidebar.left" ? 14 : 12, weight: .semibold))
                .frame(width: 28, height: 28)
                .foregroundStyle(active ? theme.accent.color : (isHovered ? theme.labelPrimary.color : theme.labelSecondary.color))
                .background(
                    RoundedRectangle(cornerRadius: 7)
                        .fill(active ? theme.accentSoft.color : (isHovered ? theme.surfaceControl.color : Color.clear))
                )
                .contentShape(RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.4 : 1.0)
        .onHover { isHovered = $0 }
        .help(helpText)
    }
}

/// Exact original Pico toolbar pill button (`Custom ▾`, `Filters ▾`, `Search... ⌘K`, `Pause`, etc.).
public struct PicoToolbarPill<LabelContent: View>: View {
    @Environment(\.picoTheme) private var theme

    public let active: Bool
    public let destructive: Bool
    public let disabled: Bool
    public let action: () -> Void
    @ViewBuilder public let label: () -> LabelContent

    @State private var isHovered = false

    public init(
        active: Bool = false,
        destructive: Bool = false,
        disabled: Bool = false,
        action: @escaping () -> Void,
        @ViewBuilder label: @escaping () -> LabelContent
    ) {
        self.active = active
        self.destructive = destructive
        self.disabled = disabled
        self.action = action
        self.label = label
    }

    public var body: some View {
        Button(action: action) {
            label()
                .font(PicoTypography.control)
                .foregroundStyle(foregroundColor)
                .padding(.horizontal, 9)
                .frame(height: 28)
                .background(
                    RoundedRectangle(cornerRadius: 7)
                        .fill(backgroundColor)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 7)
                        .strokeBorder(borderColor, lineWidth: 0.5)
                )
                .contentShape(RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.45 : 1.0)
        .onHover { isHovered = $0 }
    }

    private var foregroundColor: Color {
        if destructive { return theme.statusDanger.color }
        if active { return theme.accent.color }
        return isHovered ? theme.labelPrimary.color : theme.labelSecondary.color
    }

    private var backgroundColor: Color {
        if destructive { return theme.statusDangerSoft.color }
        if active { return theme.accentSoft.color }
        return isHovered ? theme.surfaceControlHover.color : theme.surfaceControl.color
    }

    private var borderColor: Color {
        if destructive { return theme.statusDanger.color.opacity(0.28) }
        if active { return theme.accentBorder.color }
        return theme.separator.color
    }
}

/// Exact 1:1 macOS accent capsule toggle switch (matches `7-logs.png` Capture logs switch).
public struct PicoSwitch: View {
    @Environment(\.picoTheme) private var theme

    @Binding public var isOn: Bool
    public let disabled: Bool

    public init(isOn: Binding<Bool>, disabled: Bool = false) {
        self._isOn = isOn
        self.disabled = disabled
    }

    public var body: some View {
        Button {
            guard !disabled else { return }
            withAnimation(theme.reduceMotion ? nil : .easeInOut(duration: 0.14)) {
                isOn.toggle()
            }
        } label: {
            ZStack(alignment: isOn ? .trailing : .leading) {
                Capsule()
                    .fill(isOn ? theme.accent.color : theme.surfaceControl.color)
                    .overlay(
                        Capsule()
                            .strokeBorder(isOn ? Color.clear : theme.separator.color, lineWidth: 0.75)
                    )
                    .frame(width: 34, height: 19)

                Circle()
                    .fill(Color.white)
                    .shadow(color: Color.black.opacity(0.22), radius: 1.5, y: 0.75)
                    .frame(width: 15, height: 15)
                    .padding(2)
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.45 : 1.0)
    }
}

/// Exact 1:1 rounded square checkbox (matches `2-routing-audit.png` Group by network / Hide Private IPs).
public struct PicoCheckbox: View {
    @Environment(\.picoTheme) private var theme

    public let label: String
    @Binding public var isOn: Bool

    public init(_ label: String, isOn: Binding<Bool>) {
        self.label = label
        self._isOn = isOn
    }

    public var body: some View {
        Button {
            isOn.toggle()
        } label: {
            HStack(spacing: 6) {
                ZStack {
                    RoundedRectangle(cornerRadius: 4)
                        .fill(isOn ? theme.accent.color : theme.surfaceControl.color)
                        .overlay(
                            RoundedRectangle(cornerRadius: 4)
                                .strokeBorder(isOn ? Color.clear : theme.separator.color, lineWidth: 1)
                        )
                        .frame(width: 14, height: 14)

                    if isOn {
                        Image(systemName: "checkmark")
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(.white)
                    }
                }
                Text(label)
                    .font(PicoTypography.control)
                    .foregroundStyle(theme.labelSecondary.color)
                    .lineLimit(1)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

private struct SidebarToggleXKey: EnvironmentKey {
    static let defaultValue: CGFloat = 91
}

extension EnvironmentValues {
    var sidebarToggleX: CGFloat {
        get { self[SidebarToggleXKey.self] }
        set { self[SidebarToggleXKey.self] = newValue }
    }
}

struct PicoToolbarLayout {
    static func leading(collapsed: Bool, toggleX: CGFloat) -> CGFloat {
        collapsed ? toggleX + PicoWindowLayout.toggleSize + 8 + 6 - PicoWindowLayout.railWidth : 20
    }
}

/// Exact 48pt unified macOS page topbar integrated flush with window titlebar (`app-topbar-main`).
public struct PicoUnifiedTopbar<LeftExtra: View, RightContent: View>: View {
    @Environment(\.picoTheme) private var theme

    public let title: String
    @Environment(\.sidebarToggleX) private var toggleX
    public let sidebarCollapsed: Bool
    @ViewBuilder public let leftExtra: () -> LeftExtra
    @ViewBuilder public let rightContent: () -> RightContent

    public init(
        title: String,
        sidebarCollapsed: Bool = false,
        @ViewBuilder leftExtra: @escaping () -> LeftExtra = { EmptyView() },
        @ViewBuilder rightContent: @escaping () -> RightContent = { EmptyView() }
    ) {
        self.title = title
        self.sidebarCollapsed = sidebarCollapsed
        self.leftExtra = leftExtra
        self.rightContent = rightContent
    }

    public var body: some View {
        ZStack {
            theme.surfaceCanvas.color
            WindowDragArea()

            HStack(spacing: 12) {
                HStack(spacing: 10) {
                    Text(title)
                        .font(PicoTypography.title)
                        .foregroundStyle(theme.labelPrimary.color)
                        .lineLimit(1)
                    leftExtra()
                }
                .layoutPriority(1)

                Spacer(minLength: 8)

                HStack(spacing: 8) {
                    rightContent()
                }
            }
            .padding(.leading, PicoToolbarLayout.leading(collapsed: sidebarCollapsed, toggleX: toggleX))
            .padding(.trailing, 20)
        }
        .frame(height: PicoWindowLayout.toolbarHeight)
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(theme.separator.color)
                .frame(height: 1)
        }
    }
}

// MARK: - 1:1 Original Vibrancy Sidebar (`VibrancySidebar.tsx`)

/// Exact 1:1 replication of Pico's left VibrancySidebar across `1-overview-A.png`, `2-routing-audit.png`,
/// `3-connections.png`, and `7-logs.png`:
/// - Top 48pt macOS traffic light row + stationary sidebar collapse toggle button (`sidebar.left`)
/// - Brand header (`pico-logo.png` + "Pico" + live status dot `Mihomo · Rule`)
/// - 7 primary navigation items with solid accent active pill + `Connections` live count badge
/// - Bottom utility zone: System Proxy toggle, split Rule Mode toggle/menu, Privacy OFF/ON toggle,
///   Settings item, and persistent Live Speed (`Down`, `Up`, `Today Proxy`) mini card.
public struct PicoVibrancySidebar: View {
    @Environment(\.picoTheme) private var theme

    @ObservedObject var model: PicoAppModel
    let waveStore: WaveStore
    let collapsed: Bool
    let onSelectRoute: (PicoRoute) -> Void

    @State private var hoveredRoute: PicoRoute?
    @State private var showModePopover = false

    private static let cachedLogoImage: NSImage? = {
        for bundle in [Bundle.main, Bundle(for: WindowCoordinator.self)] {
            if let url = bundle.url(forResource: "pico-logo", withExtension: "png", subdirectory: "Assets"),
               let img = NSImage(contentsOf: url) {
                return img
            }
            if let url = bundle.url(forResource: "pico-logo", withExtension: "png"),
               let img = NSImage(contentsOf: url) {
                return img
            }
        }
        return nil
    }()

    public init(
        model: PicoAppModel,
        waveStore: WaveStore,
        collapsed: Bool,
        onSelectRoute: @escaping (PicoRoute) -> Void
    ) {
        self.model = model
        self.waveStore = waveStore
        self.collapsed = collapsed
        self.onSelectRoute = onSelectRoute
    }

    private var expandedWidth: CGFloat {
        model.language == "en" ? 196 : 180
    }

    private var sidebarWidth: CGFloat {
        collapsed ? PicoWindowLayout.railWidth : expandedWidth
    }

    private var canControlCore: Bool {
        if let snap = model.traySnapshot, snap.connected || snap.canControl { return true }
        if let cs = model.coreStatus, cs.source == .managed, cs.active != nil { return true }
        return waveStore.isConnected
    }

    private var currentModeNormalized: String {
        let raw = waveStore.backendMode != .unknown
            ? waveStore.backendMode.displayLabel
            : (model.traySnapshot?.backendMode ?? "Rule")
        return TrafficFormatters.normalizeRoutingMode(raw).normalized
    }

    private var activeConnsCount: UInt64 {
        waveStore.latestTick?.activeConns ?? 0
    }

    private var downRate: UInt64 {
        waveStore.latestTick?.downRate ?? 0
    }

    private var upRate: UInt64 {
        waveStore.latestTick?.upRate ?? 0
    }

    private var todayProxyTotal: UInt64 {
        if let t = waveStore.latestTick {
            return t.todayProxyDown &+ t.todayProxyUp
        }
        if let snap = model.traySnapshot {
            return snap.todayProxyDown &+ snap.todayProxyUp
        }
        return 0
    }

    private static let primaryRoutes: [PicoRoute] = [
        .overview, .audit, .connections, .proxies, .profiles, .system, .logs,
    ]

    public var body: some View {
        let isEn = model.language == "en"
        let s = model.strings
        let activeRoute = model.workspaceStore.activeRoute

        ZStack {
            SidebarVisualEffectBackground(
                vibrancyEnabled: theme.vibrancyEnabled,
                material: model.appearanceController.preferredVisualEffectMaterial(),
                fallbackColor: theme.surfaceSidebar.nsColor
            )
            .ignoresSafeArea()

            VStack(spacing: 0) {
                WindowDragArea()
                    .frame(height: PicoWindowLayout.toolbarHeight)
                    .background(collapsed ? theme.surfaceCanvas.color : .clear)
                    .overlay(alignment: .bottom) {
                        if collapsed { Rectangle().fill(theme.separator.color).frame(height: 1) }
                    }

                // 2. Brand Identity Header (Pico logo + status dot)
                ZStack {
                    WindowDragArea()
                    brandHeader(isEn: isEn, s: s)
                }
                .frame(height: collapsed ? 56 : 47)

                // 3. 7 Primary Workspace Nav Items (single clean stack, matching original Pico 1:1)
                GeometryReader { available in
                    let count = CGFloat(Self.primaryRoutes.count)
                    let gap: CGFloat = collapsed && available.size.height >= count * 48 ? 6 : 2
                    let rowHeight = floor((available.size.height - 4 - gap * (count - 1)) / count)
                    VStack(spacing: gap) {
                        ForEach(Self.primaryRoutes) { route in
                            navButton(
                                route: route,
                                isActive: activeRoute == route,
                                badgeCount: route == .connections ? activeConnsCount : nil,
                                s: s,
                                rowHeight: max(24, min(collapsed ? 42 : 31, rowHeight))
                            )
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .top)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                }
                .frame(maxWidth: .infinity)

                // 4. Bottom Utility Zone: System Proxy + Rule Mode + Privacy + Settings + Live Telemetry
                VStack(spacing: 8) {
                    VStack(spacing: 4) {
                        Rectangle()
                            .fill(theme.separator.color)
                            .frame(height: 1)
                            .padding(.bottom, 4)

                        systemProxyButton(isEn: isEn, s: s)
                        routingModeRow(isEn: isEn, s: s)
                        privacyToggleButton(isEn: isEn, s: s)
                        navButton(
                            route: .settings,
                            isActive: activeRoute == .settings || activeRoute == .repair,
                            badgeCount: nil,
                            s: s
                        )
                    }
                    .frame(width: collapsed ? 42 : nil)

                    liveTelemetryCard(isEn: isEn, s: s)
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 10)
                .padding(.top, 8)
            }
        }
        .frame(width: sidebarWidth)
        .clipped()
        .onChange(of: collapsed) { _, _ in showModePopover = false }
        .overlay(alignment: .trailing) {
            Rectangle()
                .fill(theme.separator.color)
                .frame(width: 1)
                .padding(.top, collapsed ? PicoWindowLayout.toolbarHeight : 0)
        }
    }

    // MARK: - Brand Header

    @ViewBuilder
    private func brandHeader(isEn: Bool, s: PicoStrings) -> some View {
        if collapsed {
            ZStack(alignment: .bottomTrailing) {
                logoView(size: 32, cornerRadius: 8)
                Circle()
                    .fill(canControlCore ? theme.statusOk.color : theme.statusWarn.color)
                    .frame(width: 9, height: 9)
                    .overlay(Circle().stroke(theme.surfaceSidebar.color, lineWidth: 1.5))
                    .offset(x: 2, y: 2)
            }
            .frame(maxWidth: .infinity)
        } else {
            HStack(spacing: 10) {
                logoView(size: 28, cornerRadius: 7)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        Text("Pico")
                            .font(PicoTypography.section)
                            .foregroundStyle(theme.labelPrimary.color)
                            .lineLimit(1)
                        if model.capabilities.isolated {
                            Text(isEn ? "ISO" : "隔离")
                                .font(.system(size: 9, weight: .semibold))
                                .padding(.horizontal, 4)
                                .padding(.vertical, 1)
                                .foregroundStyle(theme.statusWarn.color)
                                .background(theme.statusWarnSoft.color, in: RoundedRectangle(cornerRadius: 4))
                        }
                    }
                    HStack(spacing: 5) {
                        Circle()
                            .fill(canControlCore ? theme.statusOk.color : theme.statusWarn.color)
                            .frame(width: 6, height: 6)
                        Text(
                            canControlCore
                                ? "Mihomo · \(modeShortDisplay(currentModeNormalized))"
                                : s.t("sidebar.waiting")
                        )
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                        .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .padding(.bottom, 10)
        }
    }

    @ViewBuilder
    private func logoView(size: CGFloat, cornerRadius: CGFloat) -> some View {
        if let img = Self.cachedLogoImage {
            Image(nsImage: img)
                .resizable()
                .interpolation(.high)
                .scaledToFit()
                .frame(width: size, height: size)
                .clipShape(RoundedRectangle(cornerRadius: cornerRadius))
                .overlay(
                    RoundedRectangle(cornerRadius: cornerRadius)
                        .strokeBorder(Color.white.opacity(theme.isDark ? 0.14 : 0.10), lineWidth: 0.75)
                )
        } else {
            Image(systemName: "waveform.path.ecg")
                .font(.system(size: size * 0.55, weight: .semibold))
                .frame(width: size, height: size)
                .background(theme.accent.color, in: RoundedRectangle(cornerRadius: cornerRadius))
                .foregroundStyle(.white)
        }
    }

    // MARK: - Nav Row

    @ViewBuilder
    private func navButton(
        route: PicoRoute,
        isActive: Bool,
        badgeCount: UInt64?,
        s: PicoStrings,
        rowHeight: CGFloat? = nil
    ) -> some View {
        let hovered = hoveredRoute == route
        let label = navLabel(for: route, s: s)

        Button {
            onSelectRoute(route)
        } label: {
            if collapsed {
                ZStack(alignment: .topTrailing) {
                    Image(systemName: sidebarSymbol(for: route))
                        .font(.system(size: 16, weight: .medium))
                        .frame(width: 42, height: rowHeight ?? 42)
                        .foregroundStyle(isActive ? theme.accentFg.color : theme.labelPrimary.color.opacity(0.85))
                        .background(
                            RoundedRectangle(cornerRadius: 10)
                                .fill(isActive ? theme.accent.color : (hovered ? theme.surfaceNavHover.color : Color.clear))
                        )
                    if let badgeCount, badgeCount > 0 {
                        Text(badgeCount > 99 ? "99" : "\(badgeCount)")
                            .font(.system(size: 9.5, weight: .semibold).monospacedDigit())
                            .padding(.horizontal, 4)
                            .frame(minWidth: 16, minHeight: 15)
                            .foregroundStyle(isActive ? theme.accent.color : theme.accentFg.color)
                            .background(Capsule().fill(isActive ? Color.white : theme.accent.color))
                            .offset(x: -2, y: 2)
                    }
                }
                .contentShape(RoundedRectangle(cornerRadius: 10))
            } else {
                HStack(spacing: 10) {
                    Image(systemName: sidebarSymbol(for: route))
                        .font(.system(size: 14, weight: .medium))
                        .frame(width: 16)
                        .opacity(isActive ? 1.0 : 0.78)
                    Text(label)
                        .font(PicoTypography.bodyMedium)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    if let badgeCount {
                        Text("\(badgeCount)")
                            .font(PicoTypography.microMonoDigits)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1.5)
                            .frame(minWidth: 22)
                            .foregroundStyle(isActive ? theme.accentFg.color : theme.labelSecondary.color)
                            .background(
                                Capsule()
                                    .fill(isActive ? Color.white.opacity(0.22) : theme.surfaceControl.color)
                            )
                    }
                }
                .foregroundStyle(isActive ? theme.accentFg.color : theme.labelPrimary.color)
                .padding(.horizontal, 10)
                .frame(height: rowHeight ?? 31)
                .background(
                    RoundedRectangle(cornerRadius: 8)
                        .fill(isActive ? theme.accent.color : (hovered ? theme.surfaceNavHover.color : Color.clear))
                )
                .contentShape(RoundedRectangle(cornerRadius: 8))
            }
        }
        .buttonStyle(.plain)
        .onHover { over in hoveredRoute = over ? route : (hoveredRoute == route ? nil : hoveredRoute) }
        .help(collapsed ? label : "")
    }

    // MARK: - Bottom Utility Controls (System Proxy, Rule Mode, Privacy, Live Telemetry)

    @ViewBuilder
    private func systemProxyButton(isEn: Bool, s: PicoStrings) -> some View {
        let sp = model.sysProxyStatus
        let isRepair = sp?.state == .needsRepair || model.shutdownVetoReason != nil
        let isConflict = sp?.state == .externalModified || sp?.conflict != nil
        let isActive = sp?.state == .active && (sp?.osMatchesPico ?? true)

        let fgColor: Color = isRepair
            ? theme.statusDanger.color
            : (isConflict ? theme.statusWarn.color : (isActive ? theme.modeRule.color : theme.labelSecondary.color))
        let bgColor: Color = isRepair
            ? theme.statusDangerSoft.color
            : (isConflict ? theme.statusWarnSoft.color : (isActive ? theme.modeRuleSoft.color : Color.clear))

        Button {
            if isRepair || isConflict {
                onSelectRoute(.repair)
            } else {
                Task { await model.toggleSystemProxy() }
            }
        } label: {
            if collapsed {
                Image(systemName: "globe")
                    .font(.system(size: 14, weight: .medium))
                    .frame(width: 42, height: 36)
                    .contentShape(Rectangle())
                    .foregroundStyle(fgColor)
                    .background(RoundedRectangle(cornerRadius: 9).fill(bgColor))
            } else {
                HStack(spacing: 8) {
                    Image(systemName: "globe")
                        .font(.system(size: 14, weight: .medium))
                        .frame(width: 16)
                    Text(s.t("sysproxy.label"))
                        .font(PicoTypography.bodyMedium)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    if isRepair || isConflict {
                        Text(isRepair ? (isEn ? "Fix" : "修复") : "!")
                            .font(.system(size: 10, weight: .semibold))
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1)
                            .foregroundStyle(.white)
                            .background(RoundedRectangle(cornerRadius: 4).fill(fgColor))
                    }
                }
                .foregroundStyle(fgColor)
                .padding(.horizontal, 10)
                .frame(height: 31)
                .background(RoundedRectangle(cornerRadius: 8).fill(bgColor))
                .contentShape(RoundedRectangle(cornerRadius: 8))
            }
        }
        .buttonStyle(.plain)
        .disabled(model.isBusyAction)
        .help(isEn ? "Toggle System Proxy" : "切换系统代理")
    }

    @ViewBuilder
    private func routingModeRow(isEn: Bool, s: PicoStrings) -> some View {
        let mode = currentModeNormalized
        let fg: Color = mode == "rule"
            ? theme.modeRule.color
            : (mode == "global" ? theme.modeGlobal.color : theme.labelSecondary.color)
        let bg: Color = mode == "rule"
            ? theme.modeRuleSoft.color
            : (mode == "global" ? theme.modeGlobalSoft.color : Color.clear)
        let titleText: String = {
            switch mode {
            case "direct": return s.t("mode.directFull")
            case "global": return s.t("mode.globalFull")
            default: return s.t("mode.ruleFull")
            }
        }()

        if collapsed {
            Button { showModePopover.toggle() } label: {
                Image(systemName: "arrow.triangle.branch")
                    .font(.system(size: 14, weight: .medium))
                    .frame(width: 42, height: 36)
                    .contentShape(Rectangle())
                    .foregroundStyle(fg)
                    .background(RoundedRectangle(cornerRadius: 9).fill(bg))
            }
            .buttonStyle(.plain)
            .popover(isPresented: $showModePopover, arrowEdge: .trailing) {
                modePickerPopover(current: mode, s: s)
            }
        } else {
            HStack(spacing: 0) {
                Button {
                    let next = TrafficFormatters.normalizeRoutingMode(mode).nextQuickToggle
                    Task { await model.selectMode(next) }
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "arrow.triangle.branch")
                            .font(.system(size: 13.5, weight: .medium))
                            .frame(width: 16)
                        Text(titleText)
                            .font(PicoTypography.bodyMedium)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                    }
                    .padding(.leading, 10)
                    .frame(height: 31)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)

                Button {
                    showModePopover.toggle()
                } label: {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10.5, weight: .semibold))
                        .padding(.horizontal, 9)
                        .frame(height: 31)
                        .opacity(0.8)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .popover(isPresented: $showModePopover, arrowEdge: .top) {
                    modePickerPopover(current: mode, s: s)
                }
            }
            .foregroundStyle(fg)
            .background(RoundedRectangle(cornerRadius: 8).fill(bg))
        }
    }

    @ViewBuilder
    private func modePickerPopover(current: String, s: PicoStrings) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(s.t("mode.label"))
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelTertiary.color)
                .padding(.horizontal, 8)
                .padding(.top, 4)

            ForEach(["rule", "direct", "global"], id: \.self) { m in
                let active = current == m
                let title = m == "rule" ? s.t("mode.ruleFull") : (m == "direct" ? s.t("mode.directFull") : s.t("mode.globalFull"))
                let desc = m == "rule" ? s.t("mode.ruleDesc") : (m == "direct" ? s.t("mode.directDesc") : s.t("mode.globalDesc"))
                let accentColor: Color = m == "rule" ? theme.modeRule.color : (m == "global" ? theme.modeGlobal.color : theme.labelPrimary.color)

                Button {
                    showModePopover = false
                    Task { await model.selectMode(m) }
                } label: {
                    HStack(alignment: .top, spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(title)
                                .font(PicoTypography.bodyMedium)
                                .foregroundStyle(active ? accentColor : theme.labelPrimary.color)
                            Text(desc)
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelTertiary.color)
                        }
                        Spacer()
                        if active {
                            Image(systemName: "checkmark")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(accentColor)
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 6)
                    .background(
                        RoundedRectangle(cornerRadius: 7)
                            .fill(active ? theme.surfaceControl.color : Color.clear)
                    )
                    .contentShape(RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.plain)
            }
        }
        .padding(8)
        .frame(width: 224)
    }

    @ViewBuilder
    private func privacyToggleButton(isEn: Bool, s: PicoStrings) -> some View {
        let on = model.privacyMode
        Button {
            Task { await model.togglePrivacyMode() }
        } label: {
            if collapsed {
                Image(systemName: on ? "checkmark.shield.fill" : "checkmark.shield")
                    .font(.system(size: 14, weight: .medium))
                    .frame(width: 42, height: 36)
                    .contentShape(Rectangle())
                    .foregroundStyle(on ? theme.accent.color : theme.labelSecondary.color)
                    .background(RoundedRectangle(cornerRadius: 9).fill(on ? theme.accentSoft.color : Color.clear))
            } else {
                HStack(spacing: 8) {
                    Image(systemName: on ? "checkmark.shield.fill" : "checkmark.shield")
                        .font(.system(size: 14, weight: .medium))
                        .frame(width: 16)
                    Text(s.t("privacy.badge"))
                        .font(PicoTypography.bodyMedium)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text(on ? s.t("privacy.on") : s.t("privacy.off"))
                        .font(.system(size: 10, weight: .semibold))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .foregroundStyle(on ? theme.accentFg.color : theme.labelTertiary.color)
                        .background(
                            RoundedRectangle(cornerRadius: 4)
                                .fill(on ? theme.accent.color : theme.surfaceControl.color)
                        )
                }
                .foregroundStyle(on ? theme.accent.color : theme.labelSecondary.color)
                .padding(.horizontal, 10)
                .frame(height: 31)
                .background(RoundedRectangle(cornerRadius: 8).fill(on ? theme.accentSoft.color : Color.clear))
                .contentShape(RoundedRectangle(cornerRadius: 8))
            }
        }
        .buttonStyle(.plain)
        .help("\(s.t("privacy.toggle")) (⇧⌘P)")
    }

    @ViewBuilder
    private func liveTelemetryCard(isEn: Bool, s: PicoStrings) -> some View {
        Button {
            onSelectRoute(.connections)
        } label: {
            if collapsed {
                VStack(spacing: 5) {
                    HStack(spacing: 3) {
                        Circle().fill(theme.metricDown.color).frame(width: 5, height: 5)
                        Text(TrafficFormatters.formatCompactBytes(downRate))
                            .font(.system(size: 11, weight: .medium).monospacedDigit())
                            .minimumScaleFactor(0.75)
                            .foregroundStyle(theme.metricDown.color)
                            .lineLimit(1)
                    }
                    HStack(spacing: 3) {
                        Circle().fill(theme.metricUp.color).frame(width: 5, height: 5)
                        Text(TrafficFormatters.formatCompactBytes(upRate))
                            .font(.system(size: 11, weight: .medium).monospacedDigit())
                            .minimumScaleFactor(0.75)
                            .foregroundStyle(theme.metricUp.color)
                            .lineLimit(1)
                    }
                }
                .padding(.vertical, 8)
                .padding(.horizontal, 6)
                .frame(maxWidth: .infinity)
                .background(RoundedRectangle(cornerRadius: 11).fill(theme.surfaceSubtle.color))
            } else {
                VStack(spacing: 6) {
                    HStack {
                        HStack(spacing: 5) {
                            Circle().fill(theme.metricDown.color).frame(width: 6, height: 6)
                            Text(s.t("sidebar.downRate"))
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                        }
                        Spacer()
                        Text(TrafficFormatters.formatRate(downRate))
                            .font(PicoTypography.microMonoDigits)
                            .fontWeight(.medium)
                            .foregroundStyle(theme.metricDown.color)
                    }
                    HStack {
                        HStack(spacing: 5) {
                            Circle().fill(theme.metricUp.color).frame(width: 6, height: 6)
                            Text(s.t("sidebar.upRate"))
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                        }
                        Spacer()
                        Text(TrafficFormatters.formatRate(upRate))
                            .font(PicoTypography.microMonoDigits)
                            .fontWeight(.medium)
                            .foregroundStyle(theme.metricUp.color)
                    }
                    Rectangle()
                        .fill(theme.separatorSubtle.color)
                        .frame(height: 0.5)
                    HStack {
                        Text(s.t("sidebar.todayProxy"))
                            .font(PicoTypography.micro)
                            .foregroundStyle(theme.labelTertiary.color)
                        Spacer()
                        Text(TrafficFormatters.formatBytes(todayProxyTotal))
                            .font(PicoTypography.microMonoDigits)
                            .fontWeight(.semibold)
                            .foregroundStyle(theme.labelPrimary.color)
                    }
                }
                .padding(.horizontal, 10)
                .frame(height: 83)
                .background(RoundedRectangle(cornerRadius: 11).fill(theme.surfaceSubtle.color))
                .contentShape(RoundedRectangle(cornerRadius: 11))
            }
        }
        .buttonStyle(.plain)
    }

    private func navLabel(for route: PicoRoute, s: PicoStrings) -> String {
        switch route {
        case .overview: return s.t("nav.overview")
        case .audit: return s.t("nav.audit")
        case .connections: return s.t("nav.connections")
        case .proxies: return s.t("nav.proxies")
        case .profiles: return s.t("nav.profiles")
        case .system: return s.t("nav.system")
        case .logs: return s.t("nav.logs")
        case .settings: return s.t("nav.settings")
        case .repair: return s.t("menu.openRepair")
        }
    }

    private func sidebarSymbol(for route: PicoRoute) -> String {
        switch route {
        case .overview: return "chart.line.uptrend.xyaxis"
        case .audit: return "point.topleft.down.to.point.bottomright.curvepath"
        case .connections: return "waveform.path.ecg"
        case .proxies: return "globe"
        case .profiles: return "square.stack.3d.up"
        case .system: return "cpu"
        case .logs: return "terminal"
        case .settings: return "slider.horizontal.3"
        case .repair: return "wrench.and.screwdriver"
        }
    }

    private func modeShortDisplay(_ norm: String) -> String {
        switch norm {
        case "direct": return "Direct"
        case "global": return "Global"
        default: return "Rule"
        }
    }
}
