import AppKit
import Foundation
import Observation
import SwiftUI

public enum CommandPaletteAction: Sendable, Equatable {
    case navigate(PicoRoute)
    case selectRollingPreset(String)
    case keyword(String, exclude: Bool)
    case inspectLive(String)
    case toggleSidebar
    case toggleCompare
    case togglePrivacy
    case toggleProtocol(String)
    case clearOverviewFilters
    case openExportPreview
    case addEntityFilter(QuickSearchItemDto, exclude: Bool)
    case openEntityInspector(QuickSearchItemDto)
}

public struct CommandPaletteEntry: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let subtitle: String?
    public let systemImage: String
    public let action: CommandPaletteAction
    public let secondaryAction: CommandPaletteAction?
    public let badge: String?
    public let isRemoteEntity: Bool

    public init(
        id: String,
        title: String,
        subtitle: String? = nil,
        systemImage: String,
        action: CommandPaletteAction,
        secondaryAction: CommandPaletteAction? = nil,
        badge: String? = nil,
        isRemoteEntity: Bool = false
    ) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.systemImage = systemImage
        self.action = action
        self.secondaryAction = secondaryAction
        self.badge = badge
        self.isRemoteEntity = isRemoteEntity
    }
}

/// `@Observable` command & entity quick-search store supporting 120ms debounced `quickSearchEntities`
/// (capped at 30, deduplicated by `kind + stableKey`), immediate discard on close/query-change/privacy-toggle,
/// and graceful degradation keeping local commands available when remote search fails.
@MainActor
@Observable
public final class CommandPaletteStore {
    public var query: String = ""
    public var selectedIndex: Int = 0
    public private(set) var remoteEntities: [QuickSearchItemDto] = []
    public private(set) var isSearchingRemote: Bool = false
    public private(set) var remoteSearchFailed: Bool = false
    public private(set) var hasSearchedRemote: Bool = false

    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private let debounceNanoseconds: UInt64
    @ObservationIgnored private var searchTask: Task<Void, Never>?
    @ObservationIgnored private var searchSeq: UInt64 = 0
    @ObservationIgnored private var activePrivacyGen: UInt64 = 0
    @ObservationIgnored private var isOpen: Bool = false

    public init(service: any PicoTrafficService, debounceMs: UInt64 = 120) {
        self.service = service
        self.debounceNanoseconds = debounceMs * 1_000_000
    }

    public func open(privacyGeneration: UInt64, privacyMode: Bool) {
        isOpen = true
        activePrivacyGen = privacyGeneration
        query = ""
        selectedIndex = 0
        remoteEntities = []
        remoteSearchFailed = false
        hasSearchedRemote = false
        if !privacyMode {
            scheduleRemoteSearch(for: "", privacyMode: false)
        }
    }

    public func close() {
        isOpen = false
        searchSeq &+= 1
        searchTask?.cancel()
        searchTask = nil
        isSearchingRemote = false
        query = ""
        remoteEntities = []
        remoteSearchFailed = false
        hasSearchedRemote = false
        selectedIndex = 0
    }

    public func handlePrivacyToggle(newGeneration: UInt64, privacyMode: Bool) {
        activePrivacyGen = newGeneration
        searchSeq &+= 1
        searchTask?.cancel()
        searchTask = nil
        isSearchingRemote = false
        remoteEntities = []
        remoteSearchFailed = false
        hasSearchedRemote = false
        if privacyMode {
            query = ""
        }
    }

    public func updateQuery(_ next: String, privacyMode: Bool) {
        query = next
        selectedIndex = 0
        guard isOpen else { return }
        if privacyMode {
            searchSeq &+= 1
            searchTask?.cancel()
            remoteEntities = []
            isSearchingRemote = false
            return
        }
        scheduleRemoteSearch(for: next, privacyMode: false)
    }

    public func entries(language: String, privacyMode: Bool, inAudit: Bool = false) -> [CommandPaletteEntry] {
        let s = PicoStrings(language: language)
        let isEn = s.isEn
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()

        let localAll: [CommandPaletteEntry] = [
            CommandPaletteEntry(id: "nav.overview", title: s.t("cmd.action.goOverview"), subtitle: "⌘1", systemImage: "chart.line.uptrend.xyaxis", action: .navigate(.overview)),
            CommandPaletteEntry(id: "nav.audit", title: s.t("cmd.action.goAudit"), subtitle: "⌘4", systemImage: "point.topleft.down.to.point.bottomright.curvepath", action: .navigate(.audit)),
            CommandPaletteEntry(id: "nav.connections", title: s.t("cmd.action.goConnections"), subtitle: "⌘2", systemImage: "waveform.path.ecg", action: .navigate(.connections)),
            CommandPaletteEntry(id: "nav.logs", title: s.t("nav.logs"), systemImage: "terminal", action: .navigate(.logs)),
            CommandPaletteEntry(id: "nav.settings", title: s.t("cmd.action.goSettings"), subtitle: "⌘,", systemImage: "slider.horizontal.3", action: .navigate(.settings)),
            CommandPaletteEntry(id: "nav.repair", title: s.t("menu.openRepair"), systemImage: PicoRoute.repair.systemImage, action: .navigate(.repair)),
            CommandPaletteEntry(id: "action.sidebar", title: s.t("cmd.action.toggleSidebar"), subtitle: "⌘\\", systemImage: "sidebar.left", action: .toggleSidebar),
            CommandPaletteEntry(id: "action.compare", title: s.t("cmd.action.toggleCompare"), systemImage: "chart.xyaxis.line", action: .toggleCompare),
            CommandPaletteEntry(id: "time.1m", title: isEn ? "Time Range: Last 1m" : "时间范围：最近 1 分钟 (1m)", systemImage: "clock", action: .selectRollingPreset("1m")),
            CommandPaletteEntry(id: "time.5m", title: isEn ? "Time Range: Last 5m" : "时间范围：最近 5 分钟 (5m)", systemImage: "clock", action: .selectRollingPreset("5m")),
            CommandPaletteEntry(id: "time.1h", title: isEn ? "Time Range: Last 1h" : "时间范围：最近 1 小时 (1h)", systemImage: "clock", action: .selectRollingPreset("1h")),
            CommandPaletteEntry(id: "time.6h", title: isEn ? "Time Range: Last 6h" : "时间范围：最近 6 小时 (6h)", systemImage: "clock", action: .selectRollingPreset("6h")),
            CommandPaletteEntry(id: "time.12h", title: isEn ? "Time Range: Last 12h" : "时间范围：最近 12 小时 (12h)", systemImage: "clock", action: .selectRollingPreset("12h")),
            CommandPaletteEntry(id: "time.24h", title: isEn ? "Time Range: Last 24h" : "时间范围：最近 24 小时 (24h)", systemImage: "clock", action: .selectRollingPreset("24h")),
            CommandPaletteEntry(id: "time.7d", title: isEn ? "Time Range: Last 7d" : "时间范围：最近 7 天 (7d)", systemImage: "calendar", action: .selectRollingPreset("7d")),
            CommandPaletteEntry(id: "time.30d", title: isEn ? "Time Range: Last 30d" : "时间范围：最近 30 天 (30d)", systemImage: "calendar", action: .selectRollingPreset("30d")),
            CommandPaletteEntry(id: "action.privacy", title: s.t(privacyMode ? "cmd.action.privacyOff" : "cmd.action.privacyOn"), subtitle: "⇧⌘P", systemImage: "eye.slash", action: .togglePrivacy),
            CommandPaletteEntry(id: "action.tcp", title: s.t("cmd.action.filterTcp"), systemImage: "network", action: .toggleProtocol("tcp")),
            CommandPaletteEntry(id: "action.udp", title: s.t("cmd.action.filterUdp"), systemImage: "network", action: .toggleProtocol("udp")),
            CommandPaletteEntry(id: "action.clear", title: s.t("cmd.action.clearFilters"), systemImage: "line.3.horizontal.decrease.circle", action: .clearOverviewFilters),
            CommandPaletteEntry(id: "action.export", title: s.t("cmd.action.exportPreview"), systemImage: "square.and.arrow.up", action: .openExportPreview),
        ]

        let filteredLocal = needle.isEmpty
            ? localAll
            : localAll.filter {
                $0.title.lowercased().contains(needle)
                    || ($0.subtitle?.lowercased().contains(needle) ?? false)
                    || $0.id.lowercased().contains(needle)
            }

        var combined: [CommandPaletteEntry] = []
        if !privacyMode {
            let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
            if !term.isEmpty {
                let key = inAudit ? "cmd.keyword.audit" : "cmd.keyword.overview"
                combined.append(CommandPaletteEntry(
                    id: "keyword", title: s.t(key + "Title", ["q": term]),
                    subtitle: s.t(key + "Subtitle"), systemImage: "magnifyingglass",
                    action: .keyword(term, exclude: false),
                    badge: s.t(inAudit ? "nav.audit" : "overview.chip.keyword")
                ))
            }
            for entity in remoteEntities {
                if inAudit && (entity.kind == "process" || entity.kind == "rule") { continue }
                let icon: String
                switch entity.kind {
                case "app": icon = "app.fill"
                case "process": icon = "gearshape.2"
                case "domain": icon = "globe"
                case "exitNode": icon = "arrow.triangle.branch"
                case "entryGroup": icon = "square.stack.3d.up"
                default: icon = "list.bullet.rectangle"
                }
                let canInspect = entity.kind == "app" || entity.kind == "domain"
                combined.append(
                    CommandPaletteEntry(
                        id: "entity:\(entity.kind):\(entity.stableKey)",
                        title: entity.name,
                        subtitle: entity.subLabel == "subdomain" ? s.t("cmd.subdomain") : entity.subLabel,
                        systemImage: icon,
                        action: .addEntityFilter(entity, exclude: false),
                        secondaryAction: canInspect ? .openEntityInspector(entity) : nil,
                        badge: s.t("overview.chip.\(entity.kind)"),
                        isRemoteEntity: true
                    )
                )
            }
        }
        return combined + filteredLocal
    }

    // Read the latest text when Return arrives, even if SwiftUI has not yet rendered the new rows.
    func submission(language: String, privacyMode: Bool, inAudit: Bool) -> CommandPaletteAction? {
        guard isOpen else { return nil }
        let current = entries(language: language, privacyMode: privacyMode, inAudit: inAudit)
        guard current.indices.contains(selectedIndex) else { return nil }
        let item = current[selectedIndex]
        guard !isSearchingRemote || item.id == "keyword" else { return nil }
        return item.action
    }

    public func moveSelection(delta: Int, totalCount: Int) {
        guard totalCount > 0 else { selectedIndex = 0; return }
        selectedIndex = (selectedIndex + delta + totalCount) % totalCount
    }

    private func scheduleRemoteSearch(for queryText: String, privacyMode: Bool) {
        searchSeq &+= 1
        let seq = searchSeq
        let expectedPrivacyGen = activePrivacyGen
        searchTask?.cancel()
        remoteEntities = []
        hasSearchedRemote = false
        isSearchingRemote = true
        remoteSearchFailed = false

        let delay = debounceNanoseconds
        let svc = service
        searchTask = Task { @MainActor [weak self] in
            if delay > 0 {
                try? await Task.sleep(nanoseconds: delay)
            }
            guard let self, !Task.isCancelled, self.isOpen, self.searchSeq == seq, self.activePrivacyGen == expectedPrivacyGen, !privacyMode else {
                return
            }
            do {
                let raw = try await svc.quickSearchEntities(
                    QuickSearchParams(query: queryText, kindFilter: nil, limit: 30)
                )
                guard !Task.isCancelled, self.isOpen, self.searchSeq == seq, self.activePrivacyGen == expectedPrivacyGen else {
                    return
                }
                // Deduplicate strictly by kind + stableKey, hard-capped at 30
                var seen = Set<String>()
                var dedup: [QuickSearchItemDto] = []
                dedup.reserveCapacity(min(raw.count, 30))
                for item in raw {
                    let key = "\(item.kind)\0\(item.stableKey)"
                    if seen.insert(key).inserted {
                        dedup.append(item)
                        if dedup.count >= 30 { break }
                    }
                }
                self.remoteEntities = dedup
                self.remoteSearchFailed = false
                self.hasSearchedRemote = true
                self.isSearchingRemote = false
            } catch {
                guard !Task.isCancelled, self.isOpen, self.searchSeq == seq, self.activePrivacyGen == expectedPrivacyGen else {
                    return
                }
                self.remoteEntities = []
                self.remoteSearchFailed = true
                self.hasSearchedRemote = true
                self.isSearchingRemote = false
            }
        }
    }
}

/// SwiftUI view for the floating Command Palette (usable inside a floating `NSPanel` or sheet overlay).
public struct CommandPaletteView: View {
    @Environment(\.picoTheme) private var theme

    public let store: CommandPaletteStore
    public let language: String
    public let privacyMode: Bool
    public let onExecute: (CommandPaletteAction) -> Void
    public let onDismiss: () -> Void

    public let inAudit: Bool
    @FocusState private var searchFocused: Bool
    @State private var pointer = NSEvent.mouseLocation

    public init(
        store: CommandPaletteStore,
        language: String,
        privacyMode: Bool,
        inAudit: Bool = false,
        onExecute: @escaping (CommandPaletteAction) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.inAudit = inAudit
        self.store = store
        self.language = language
        self.privacyMode = privacyMode
        self.onExecute = onExecute
        self.onDismiss = onDismiss
    }

    private var strings: PicoStrings { PicoStrings(language: language) }

    private func section(_ item: CommandPaletteEntry) -> String {
        if item.id == "keyword" { return "cmd.section.keyword" }
        return item.isRemoteEntity ? "cmd.section.entities" : "cmd.section.actions"
    }

    public var body: some View {
        let items = store.entries(language: language, privacyMode: privacyMode, inAudit: inAudit)
        let s = strings
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").foregroundStyle(theme.labelSecondary.color)
                TextField(privacyMode ? (s.isEn ? "Search commands…" : "搜索命令…") : s.t("cmd.placeholder"),
                          text: Binding(get: { store.query }, set: { store.updateQuery($0, privacyMode: privacyMode) }))
                    .textFieldStyle(.plain)
                    .font(PicoTypography.body)
                    .focused($searchFocused)
                    .onSubmit {
                        if let action = store.submission(language: language, privacyMode: privacyMode, inAudit: inAudit) {
                            onExecute(action)
                        }
                    }
                if privacyMode { badge(s.t("privacy.badge")) }
                if !store.query.isEmpty {
                    PicoIconButton(systemImage: "xmark", helpText: s.t("filter.clearAll")) {
                        store.updateQuery("", privacyMode: privacyMode)
                        searchFocused = true
                    }
                }
                Button(action: onDismiss) { badge("ESC") }.buttonStyle(.plain)
            }
            .padding(.horizontal, 14)
            .frame(height: 44)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(spacing: 2) {
                        ForEach(Array(items.enumerated()), id: \.element.id) { idx, item in
                            if idx == 0 || section(item) != section(items[idx - 1]) {
                                let count = item.isRemoteEntity ? " (\(items.filter(\.isRemoteEntity).count)/30)" : ""
                                Text(s.t(section(item)) + count)
                                    .font(PicoTypography.micro.weight(.semibold))
                                    .foregroundStyle(theme.labelTertiary.color)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(.horizontal, 10).padding(.top, 8).padding(.bottom, 4)
                            }
                            entryRow(item, selected: idx == store.selectedIndex)
                                .id(item.id)
                                .onContinuousHover { phase in
                                    guard case .active = phase, pointer != NSEvent.mouseLocation else { return }
                                    pointer = NSEvent.mouseLocation
                                    store.selectedIndex = idx
                                }
                        }
                        if items.isEmpty || store.isSearchingRemote || store.remoteSearchFailed {
                            Text(store.remoteSearchFailed
                                 ? (s.isEn ? "Entity search failed. Local commands remain available." : "实体检索失败，本地命令仍可用。")
                                 : s.t(store.isSearchingRemote ? "cmd.searching" : "cmd.empty"))
                                .font(PicoTypography.control)
                                .foregroundStyle(theme.labelTertiary.color)
                                .padding(.vertical, 12)
                        }
                    }
                    .padding(6)
                    .id("palette.top")
                }
                .frame(maxHeight: 380)
                .onChange(of: store.query) { _, _ in
                    pointer = NSEvent.mouseLocation
                    proxy.scrollTo("palette.top", anchor: .top)
                }
                .onChange(of: store.selectedIndex) { _, index in
                    if index == 0 { proxy.scrollTo("palette.top", anchor: .top) }
                    else if items.indices.contains(index) { proxy.scrollTo(items[index].id) }
                }
            }
            Divider()
            HStack {
                Text(s.t("cmd.footerHint"))
                Spacer()
                Text(s.t("cmd.capHint"))
            }
            .font(PicoTypography.micro)
            .foregroundStyle(theme.labelTertiary.color)
            .padding(.horizontal, 14).frame(height: 32)
            .background(theme.surfaceSubtle.color)
        }
        .frame(width: 560)
        .background(theme.surfaceElevated.color)
        .clipShape(RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(theme.separator.color))
        .shadow(color: .black.opacity(theme.isDark ? 0.45 : 0.18), radius: 22, y: 8)
        .onAppear { searchFocused = true }
        .onKeyPress(.upArrow) { store.moveSelection(delta: -1, totalCount: items.count); return .handled }
        .onKeyPress(.downArrow) { store.moveSelection(delta: 1, totalCount: items.count); return .handled }
        .onExitCommand(perform: onDismiss)
    }

    private func badge(_ text: String) -> some View {
        Text(text).font(PicoTypography.micro)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .foregroundStyle(theme.labelSecondary.color)
            .background(theme.surfaceControl.color, in: RoundedRectangle(cornerRadius: 4))
            .fixedSize()
    }

    private func entryRow(_ item: CommandPaletteEntry, selected: Bool) -> some View {
        HStack(spacing: 6) {
            Button { onExecute(item.action) } label: {
                HStack(spacing: 10) {
                    Image(systemName: item.systemImage)
                        .font(.system(size: 11, weight: .medium))
                        .frame(width: 20, height: 20)
                        .foregroundStyle(selected ? theme.accentFg.color : theme.labelSecondary.color)
                        .background(selected ? theme.accent.color : theme.surfaceControl.color, in: RoundedRectangle(cornerRadius: 6))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.title).font(PicoTypography.control)
                            .foregroundStyle(selected ? theme.accent.color : theme.labelPrimary.color)
                        if let subtitle = item.subtitle, !subtitle.hasPrefix("⌘"), !subtitle.hasPrefix("⇧") {
                            Text(subtitle).font(PicoTypography.micro).foregroundStyle(theme.labelTertiary.color)
                        }
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                    if let text = item.subtitle, text.hasPrefix("⌘") || text.hasPrefix("⇧") { badge(text) }
                    if let text = item.badge { badge(text) }
                }
                .padding(.vertical, 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if selected {
                switch item.action {
                case .keyword(let term, _):
                    quickActions(term, exclude: .keyword(term, exclude: true))
                case .addEntityFilter(let entity, _):
                    let canExclude = FilterChipKind(rawValue: entity.kind)?.supportsExclude == true
                    if let secondary = item.secondaryAction {
                        Button(strings.t("cmd.openProfile")) { onExecute(secondary) }
                            .buttonStyle(.plain).foregroundStyle(theme.accent.color).font(PicoTypography.micro)
                    }
                    quickActions(entity.kind == "process" ? entity.subLabel ?? entity.name : entity.name,
                                 exclude: canExclude ? .addEntityFilter(entity, exclude: true) : nil)
                default: EmptyView()
                }
            }
        }
        .padding(.horizontal, 10)
        .background(selected ? theme.accentSoft.color : .clear, in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder
    private func quickActions(_ term: String, exclude: CommandPaletteAction?) -> some View {
        if !inAudit, let exclude {
            PicoIconButton(systemImage: "nosign", helpText: strings.t("ctx.exclude")) { onExecute(exclude) }
        }
        PicoIconButton(systemImage: "arrow.right", helpText: strings.t("ctx.inspectLive")) { onExecute(.inspectLive(term)) }
    }
}

/// Floating `NSPanel` host for `CommandPaletteView` preserving previous first responder focus on dismiss.
@MainActor
public final class CommandPalettePanelController {
    private var panel: NSPanel?
    private weak var previousFirstResponder: NSResponder?
    private weak var hostWindow: NSWindow?

    public init() {}

    public var isVisible: Bool {
        panel?.isVisible ?? false
    }

    public func present(
        over window: NSWindow?,
        theme: PicoThemePalette,
        store: CommandPaletteStore,
        language: String,
        privacyMode: Bool,
        onExecute: @escaping (CommandPaletteAction) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        dismiss()
        hostWindow = window
        previousFirstResponder = window?.firstResponder

        let p = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 560, height: 420),
            styleMask: [.nonactivatingPanel, .borderless, .fullSizeContentView],
            backing: .buffered,
            defer: true
        )
        p.isFloatingPanel = true
        p.level = .floating
        p.backgroundColor = .clear
        p.isOpaque = false
        p.hasShadow = false
        p.hidesOnDeactivate = true

        let root = CommandPaletteView(
            store: store,
            language: language,
            privacyMode: privacyMode,
            onExecute: onExecute,
            onDismiss: onDismiss
        )
        .environment(\.picoTheme, theme)
        p.contentViewController = NSHostingController(rootView: root)

        if let window {
            let wf = window.frame
            let x = wf.midX - 280
            let y = wf.maxY - 480
            p.setFrameOrigin(NSPoint(x: x, y: max(wf.minY + 40, y)))
            window.addChildWindow(p, ordered: .above)
        }
        p.makeKeyAndOrderFront(nil)
        self.panel = p
    }

    public func dismiss() {
        if let p = panel {
            hostWindow?.removeChildWindow(p)
            p.orderOut(nil)
            panel = nil
        }
        if let host = hostWindow, let prev = previousFirstResponder {
            host.makeFirstResponder(prev)
        }
        previousFirstResponder = nil
    }
}
