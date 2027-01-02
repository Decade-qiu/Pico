import SwiftUI

// MARK: - Filter Chip & State Models

public enum FilterChipKind: String, Codable, Sendable, Equatable, CaseIterable {
    case app
    case process
    case domain
    case exitNode
    case entryGroup
    case rule
    case keyword

    public var supportsExclude: Bool {
        switch self {
        case .app, .process, .domain, .exitNode, .keyword:
            return true
        case .entryGroup, .rule:
            return false
        }
    }
}

public enum FilterChipMode: String, Codable, Sendable, Equatable {
    case include
    case exclude
}

public struct TrafficFilterChip: Codable, Sendable, Equatable, Hashable, Identifiable {
    public var id: String { "\(kind.rawValue):\(stableKey)" }
    public let kind: FilterChipKind
    public var mode: FilterChipMode
    public let entityId: UInt32?
    public let value: String
    public let stableKey: String
    public let label: String

    public init(
        kind: FilterChipKind,
        mode: FilterChipMode = .include,
        entityId: UInt32? = nil,
        value: String,
        stableKey: String,
        label: String
    ) {
        self.kind = kind
        self.mode = kind.supportsExclude ? mode : .include
        self.entityId = entityId
        self.value = value
        self.stableKey = stableKey
        self.label = label
    }

    public func toSavedChip() -> SavedFilterChip {
        SavedFilterChip(kind: kind.rawValue, mode: mode.rawValue, stableKey: stableKey, label: label)
    }

    public static func fromResolved(_ resolved: ResolvedSavedChipDto) -> TrafficFilterChip? {
        guard let k = FilterChipKind(rawValue: resolved.kind) else { return nil }
        let m: FilterChipMode = (resolved.mode == "exclude" && k.supportsExclude) ? .exclude : .include
        return TrafficFilterChip(
            kind: k,
            mode: m,
            entityId: resolved.id,
            value: resolved.value,
            stableKey: resolved.stableKey,
            label: resolved.label
        )
    }
}

public struct TrafficFilterState: Sendable, Equatable, Hashable {
    public var scope: TrafficScopeValue
    public var protocolFilter: String? // nil | "tcp" | "udp"
    public var chips: [TrafficFilterChip]

    public init(
        scope: TrafficScopeValue = .proxy,
        protocolFilter: String? = nil,
        chips: [TrafficFilterChip] = []
    ) {
        self.scope = scope
        self.protocolFilter = protocolFilter
        self.chips = chips
    }

    public var isDefault: Bool {
        scope == .proxy && protocolFilter == nil && chips.isEmpty
    }

    /// Inserts or replaces a chip by `(kind, stableKey)`, guaranteeing zero duplicate keys and
    /// enforcing include-only constraints for `entryGroup` and `rule`.
    public mutating func upsertChip(_ chip: TrafficFilterChip) {
        let normalized = TrafficFilterChip(
            kind: chip.kind,
            mode: chip.kind.supportsExclude ? chip.mode : .include,
            entityId: chip.entityId,
            value: chip.value,
            stableKey: chip.stableKey,
            label: chip.label
        )
        if let idx = chips.firstIndex(where: { $0.kind == normalized.kind && $0.stableKey == normalized.stableKey }) {
            chips[idx] = normalized
        } else {
            chips.append(normalized)
        }
    }

    public mutating func addKeyword(_ text: String, exclude: Bool) {
        let term = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty else { return }
        let key = term.lowercased()
        upsertChip(TrafficFilterChip(kind: .keyword, mode: exclude ? .exclude : .include,
                                    value: key, stableKey: key, label: term))
    }

    public mutating func removeChip(id: String) {
        chips.removeAll { $0.id == id }
    }

    public mutating func removeAllChips() {
        chips.removeAll()
    }

    public mutating func scrubKeywordsForPrivacy() {
        chips.removeAll { $0.kind == .keyword }
    }

    /// Converts directly into wire `HistoryDimensionFilter` with explicit `trafficScope` & synced `onlyProxy`.
    public func toDimensionFilter() -> HistoryDimensionFilter {
        var f = HistoryDimensionFilter(scope: scope, protocolFilter: protocolFilter)
        for chip in chips {
            switch (chip.kind, chip.mode) {
            case (.app, .include):
                if let id = chip.entityId, !f.includeApps.contains(id) { f.includeApps.append(id) }
            case (.app, .exclude):
                if let id = chip.entityId, !f.excludeApps.contains(id) { f.excludeApps.append(id) }
            case (.process, .include):
                if let id = chip.entityId, !f.includeProcesses.contains(id) { f.includeProcesses.append(id) }
            case (.process, .exclude):
                if let id = chip.entityId, !f.excludeProcesses.contains(id) { f.excludeProcesses.append(id) }
            case (.domain, .include):
                if !f.includeDomains.contains(chip.value) { f.includeDomains.append(chip.value) }
            case (.domain, .exclude):
                if !f.excludeDomains.contains(chip.value) { f.excludeDomains.append(chip.value) }
            case (.exitNode, .include):
                if !f.includeExitNodes.contains(chip.value) { f.includeExitNodes.append(chip.value) }
            case (.exitNode, .exclude):
                if !f.excludeExitNodes.contains(chip.value) { f.excludeExitNodes.append(chip.value) }
            case (.entryGroup, _):
                if !f.includeEntryGroups.contains(chip.value) { f.includeEntryGroups.append(chip.value) }
            case (.rule, _):
                if let id = chip.entityId, !f.includeRules.contains(id) { f.includeRules.append(id) }
            case (.keyword, .include):
                if !f.includeKeywords.contains(chip.value) { f.includeKeywords.append(chip.value) }
            case (.keyword, .exclude):
                if !f.excludeKeywords.contains(chip.value) { f.excludeKeywords.append(chip.value) }
            }
        }
        return f
    }
}

// MARK: - TrafficFilterPopover View

public struct TrafficFilterPopoverView: View {
    @Environment(\.picoTheme) private var theme

    @Binding public var state: TrafficFilterState
    public let disableScopeSelection: Bool
    public let language: String
    public let privacyMode: Bool
    public let onCommit: () -> Void

    public init(
        state: Binding<TrafficFilterState>,
        disableScopeSelection: Bool = false,
        language: String = "zh",
        privacyMode: Bool = false,
        onCommit: @escaping () -> Void = {}
    ) {
        self._state = state
        self.disableScopeSelection = disableScopeSelection
        self.language = language
        self.privacyMode = privacyMode
        self.onCommit = onCommit
    }

    public var body: some View {
        let s = PicoStrings(language: language)
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(s.t("filter.scopeLabel"))
                    Spacer()
                    if state.protocolFilter != nil || (!disableScopeSelection && state.scope != .proxy) {
                        Button(s.t("filter.resetDefault")) {
                            if !disableScopeSelection { state.scope = .proxy }
                            state.protocolFilter = nil
                            onCommit()
                        }
                        .buttonStyle(.link)
                    }
                }
                if disableScopeSelection {
                    Text(s.t("scope.proxyAndDirect")).font(PicoTypography.control)
                } else {
                    PicoSegmentedControl(options: [
                        PicoSegmentedOption(value: TrafficScopeValue.proxy, label: s.t("scope.proxy")),
                        PicoSegmentedOption(value: .direct, label: s.t("scope.direct")),
                        PicoSegmentedOption(value: .proxyAndDirect, label: s.t("scope.proxyAndDirect")),
                        PicoSegmentedOption(value: .all, label: s.t("scope.all"))
                    ], selection: state.scope, compact: true) {
                        state.scope = $0
                        onCommit()
                    }
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                Text(s.t("filter.protocolLabel"))
                PicoSegmentedControl(options: [
                    PicoSegmentedOption(value: "all", label: s.t("scope.all")),
                    PicoSegmentedOption(value: "tcp", label: "TCP"),
                    PicoSegmentedOption(value: "udp", label: "UDP")
                ], selection: state.protocolFilter ?? "all", compact: true) {
                    state.protocolFilter = $0 == "all" ? nil : $0
                    onCommit()
                }
            }
        }
        .font(PicoTypography.micro.weight(.medium))
        .foregroundStyle(theme.labelSecondary.color)
        .padding(12)
        .fixedSize()
    }
}

/// Compact chip bar rendered below toolbars showing active include/exclude filters with full Privacy Redaction.
public struct FlowChipsView: View {
    @Environment(\.picoTheme) private var theme
    public let chips: [TrafficFilterChip]
    public let language: String
    public let privacyMode: Bool
    public let onRemove: (String) -> Void

    public init(
        chips: [TrafficFilterChip],
        language: String,
        privacyMode: Bool,
        onRemove: @escaping (String) -> Void
    ) {
        self.chips = chips
        self.language = language
        self.privacyMode = privacyMode
        self.onRemove = onRemove
    }

    public var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(chips) { chip in
                    let displayText = PrivacyRedactor.shared.maskChipLabel(
                        kind: chip.kind.rawValue,
                        label: chip.label,
                        stableKey: chip.stableKey,
                        language: language,
                        active: privacyMode
                    )
                    let isExclude = chip.mode == .exclude
                    HStack(spacing: 4) {
                        Text(isExclude ? "−" : "+")
                            .font(PicoTypography.micro)
                            .foregroundStyle(isExclude ? theme.statusDanger.color : theme.accent.color)
                        Text(displayText)
                            .font(PicoTypography.micro)
                            .lineLimit(1)
                        Button {
                            onRemove(chip.id)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 8, weight: .bold))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(language == "en" ? "Remove filter \(displayText)" : "移除筛选 \(displayText)")
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(
                        isExclude ? theme.statusDangerSoft.color : theme.accentSoft.color,
                        in: Capsule()
                    )
                    .overlay(
                        Capsule().strokeBorder(
                            isExclude ? theme.statusDanger.color.opacity(0.35) : theme.accentBorder.color,
                            lineWidth: 0.75
                        )
                    )
                }
            }
        }
    }
}
