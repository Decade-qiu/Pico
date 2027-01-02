import AppKit
import SwiftUI

/// Exact 1:1 replication of original Pico's 2-column macOS shell:
/// - Left column: `PicoVibrancySidebar` (`180pt` zh / `196pt` en, collapsible to `74pt` icon rail)
///   with native behind-window sidebar vibrancy, traffic lights integration, brand header, 7 nav items,
///   and bottom System Proxy / Rule Mode / Privacy / Settings / Live Speed card.
/// - Right column: 100% OPAQUE `theme.surfaceCanvas` hosting each page's own integrated `48pt`
///   `PicoUnifiedTopbar` + page content (NEVER transparent, NEVER macOS 26 floating Liquid Glass capsules).
/// - Overlays: slide-over `EntityProfileInspectorView` drawer (472pt) and `CommandPaletteView` (`⌘K`).
public struct MainWindowView: View {
    @ObservedObject var model: PicoAppModel
    @ObservedObject var appearanceController: AppearanceController
    let coordinator: WindowCoordinator
    let pages: WindowPagesController

    @State private var showAboutSheet = false
    @State private var commandPaletteStore: CommandPaletteStore

    public init(
        model: PicoAppModel,
        coordinator: WindowCoordinator,
        pages: WindowPagesController? = nil
    ) {
        self.model = model
        self.appearanceController = model.appearanceController
        self.coordinator = coordinator
        self.pages = pages ?? coordinator.pages ?? WindowPagesController(model: model, coordinator: coordinator)
        self._commandPaletteStore = State(initialValue: CommandPaletteStore(service: model.client))
    }

    public var body: some View {
        let workspace = model.workspaceStore
        let s = model.strings
        let theme = appearanceController.resolvedTheme

        ZStack {
            // Base opaque fallback under right side; left sidebar paints its own behind-window vibrancy
            HStack(spacing: 0) {
                PicoVibrancySidebar(
                    model: model,
                    waveStore: pages.waveStore,
                    collapsed: workspace.isSidebarCollapsed,
                    onSelectRoute: { route in
                        coordinator.switchPage(to: route)
                    }
                )

                // Right Main Pane — strictly OPAQUE `theme.surfaceCanvas` (zero desktop bleed-through!)
                ZStack(alignment: .trailing) {
                    theme.surfaceCanvas.color
                        .ignoresSafeArea()

                    detailContent(workspace: workspace, s: s)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)

                    // Slide-over Entity Profile Drawer (exact 1:1 `.profile-drawer`: 472pt right sheet)
                    if workspace.isInspectorPresented {
                        Color.black.opacity(theme.isDark ? 0.32 : 0.16)
                            .ignoresSafeArea()
                            .onTapGesture {
                                workspace.closeInspector()
                            }

                        EntityProfileInspectorView(
                            store: pages.entityProfileStore,
                            language: model.language,
                            privacyMode: model.privacyMode,
                            iconsDirectory: model.dataRoot.isEmpty ? nil : model.iconsDirectoryURL,
                            iconLoader: model.shellCoordinator.iconLoader,
                            onPivotTarget: { nextTarget in
                                workspace.openInspector(nextTarget)
                            },
                            onFilterInOverview: {
                                pages.entityProfileStore.filterInOverview(
                                    workspace: workspace,
                                    overviewStore: pages.overviewStore,
                                    sessionStore: model.sessionStore
                                )
                            },
                            onClose: {
                                workspace.closeInspector()
                            }
                        )
                        .frame(width: 468)
                        .frame(maxHeight: .infinity)
                        .background(theme.surfaceCanvas.color)
                        .overlay(alignment: .leading) {
                            Rectangle()
                                .fill(theme.separator.color)
                                .frame(width: 1)
                        }
                        .shadow(color: Color.black.opacity(theme.isDark ? 0.45 : 0.16), radius: 20, x: -4, y: 0)
                        .transition(.move(edge: .trailing))
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .overlay(alignment: .topLeading) {
                PicoIconButton(
                    systemImage: "sidebar.left",
                    helpText: s.t(workspace.isSidebarCollapsed ? "sidebar.expand" : "sidebar.collapse")
                ) {
                    withAnimation(theme.reduceMotion ? nil : .easeOut(duration: 0.2)) {
                        workspace.toggleSidebar()
                    }
                }
                .frame(height: PicoWindowLayout.toolbarHeight)
                .padding(.leading, workspace.sidebarToggleX)
            }
            .disabled(workspace.isCommandPalettePresented)
            .environment(\.sidebarToggleX, workspace.sidebarToggleX)

            // Floating Command Palette Overlay (⌘K)
            if workspace.isCommandPalettePresented {
                GeometryReader { bounds in
                    Color.black.opacity(0.34)
                        .ignoresSafeArea()
                        .onTapGesture {
                            workspace.isCommandPalettePresented = false
                        }
                    CommandPaletteView(
                        store: commandPaletteStore,
                        language: model.language,
                        privacyMode: model.privacyMode,
                        inAudit: workspace.activeRoute == .audit,
                        onExecute: { action in
                            handleCommandPaletteAction(action)
                        },
                        onDismiss: {
                            workspace.isCommandPalettePresented = false
                        }
                    )
                    .frame(maxWidth: .infinity)
                    .padding(.top, bounds.size.height * 0.11)
                }
                .transition(.opacity)
            }
        }
        .ignoresSafeArea(.container, edges: .top)
        .environment(\.picoTheme, theme)
        .preferredColorScheme(theme.isDark ? .dark : .light)
        .tint(theme.accent.color)
        .onChange(of: workspace.isCommandPalettePresented, initial: true) { _, presented in
            if presented {
                commandPaletteStore.open(
                    privacyGeneration: workspace.privacyGeneration,
                    privacyMode: model.privacyMode
                )
            } else {
                commandPaletteStore.close()
            }
        }
        .onChange(of: workspace.privacyGeneration) { _, gen in
            commandPaletteStore.handlePrivacyToggle(newGeneration: gen, privacyMode: model.privacyMode)
        }
        .onChange(of: workspace.inspectorTarget) { _, nextTarget in
            pages.syncInspector(with: nextTarget)
        }
        .onChange(of: model.coreStatus?.generation) { _, nextGen in
            if let nextGen {
                pages.connectionsStore.updateCoreGeneration(nextGen)
            }
        }
        .onChange(of: model.settings?.overviewRefreshSec) { _, nextSec in
            if let nextSec {
                pages.overviewStore.updateRefreshPreference(nextSec)
            }
        }
        .onKeyPress(.escape) {
            workspace.handleEscapeKey() ? .handled : .ignored
        }
        .sheet(isPresented: $showAboutSheet) {
            VStack(alignment: .leading, spacing: 12) {
                Text(s.t("action.about"))
                    .font(PicoTypography.title)
                Text(s.t("about.body"))
                    .font(PicoTypography.body)
                if let ver = model.coreStatus?.version {
                    Text("Mihomo \(ver) · ABI v1")
                        .font(PicoTypography.microMonoDigits)
                        .foregroundStyle(theme.labelSecondary.color)
                }
                HStack {
                    Spacer()
                    Button("OK") { showAboutSheet = false }
                        .keyboardShortcut(.defaultAction)
                }
            }
            .padding(24)
            .frame(width: 380)
        }
    }

    // MARK: - Detail Page Router

    @ViewBuilder
    private func detailContent(workspace: WorkspaceStore, s: PicoStrings) -> some View {
        switch workspace.activeRoute {
        case .overview:
            OverviewView(
                model: model,
                coordinator: coordinator,
                overviewStore: pages.overviewStore,
                waveStore: pages.waveStore
            )
        case .audit:
            RoutingAuditView(
                model: model,
                auditStore: pages.routingAuditStore
            )
        case .connections:
            ConnectionsView(
                model: model,
                connectionsStore: pages.connectionsStore,
                waveStore: pages.waveStore
            )
        case .logs:
            LogsView(
                model: model,
                logsStore: pages.logsStore
            )
        case .repair:
            VStack(spacing: 0) {
                PicoUnifiedTopbar(
                    title: s.t("menu.openRepair"),
                    sidebarCollapsed: workspace.isSidebarCollapsed
                )
                CoreStatusView(model: model, coordinator: coordinator)
            }
        case .settings:
            SettingsView(model: model, coordinator: coordinator)
        case .proxies, .profiles, .system:
            m4ScopePlaceholder(route: workspace.activeRoute, s: s)
        }
    }

    @ViewBuilder
    private func m4ScopePlaceholder(route: PicoRoute, s: PicoStrings) -> some View {
        let theme = appearanceController.resolvedTheme
        VStack(spacing: 0) {
            PicoUnifiedTopbar(
                title: s.t(route.localizationKey),
                sidebarCollapsed: model.workspaceStore.isSidebarCollapsed
            ) {
                EmptyView()
            } rightContent: {
                PicoToolbarPill(action: { coordinator.switchPage(to: .repair) }) {
                    HStack(spacing: 5) {
                        Image(systemName: "wrench.and.screwdriver")
                            .font(.system(size: 11.5))
                        Text(s.t("menu.openRepair"))
                    }
                }
            }

            VStack(spacing: 16) {
                Image(systemName: route.systemImage)
                    .font(.system(size: 36, weight: .light))
                    .foregroundStyle(theme.labelTertiary.color)
                Text(s.t(route.localizationKey))
                    .font(PicoTypography.title)
                    .foregroundStyle(theme.labelPrimary.color)
                Text(
                    s.isEn
                        ? "Scheduled for Phase 4 (Proxies, Profile Editor, System Monitor). Core status, local import, appearance, privacy and repair controls are available in Core Status & Repair."
                        : "该页面属于 Phase 4 交付范围（代理节点、订阅编辑器、系统资源）。核心状态、本地导入、外观、隐私与修复功能可在「核心状态与修复」中使用。"
                )
                .font(PicoTypography.body)
                .foregroundStyle(theme.labelSecondary.color)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 460)

                HStack(spacing: 10) {
                    PicoToolbarPill(active: true, action: { coordinator.switchPage(to: .repair) }) {
                        Text(s.t("menu.openRepair"))
                    }
                    PicoToolbarPill(action: { coordinator.switchPage(to: .overview) }) {
                        Text(s.isEn ? "Back to Overview" : "返回流量概览")
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .padding(24)
        }
    }

    // MARK: - Command Palette Actions

    func handleCommandPaletteAction(_ action: CommandPaletteAction) {
        let workspace = model.workspaceStore
        workspace.isCommandPalettePresented = false
        let inAudit = workspace.activeRoute == .audit
        let audit = pages.routingAuditStore
        let overview = pages.overviewStore
        switch action {
        case .navigate(let route):
            coordinator.switchPage(to: route)
        case .keyword(let term, let exclude):
            guard !model.privacyMode else { return }
            if inAudit {
                audit.updateSearch(term, immediate: true)
            } else {
                coordinator.switchPage(to: .overview)
                overview.filterState.addKeyword(term, exclude: exclude)
                overview.commitFilterChange()
            }
            pages.persistControls()
        case .inspectLive(let term):
            guard !model.privacyMode else { return }
            coordinator.switchPage(to: .connections)
            pages.connectionsStore.setTab("active")
            pages.connectionsStore.updateSearch(term, immediate: true)
        case .toggleSidebar:
            workspace.toggleSidebar()
        case .toggleCompare:
            coordinator.switchPage(to: .overview)
            overview.setCompare(mode: overview.compareMode == "off" ? "previous_period" : "off")
        case .selectRollingPreset(let preset):
            if inAudit {
                audit.selectIntent(.rolling(preset: preset))
            } else {
                coordinator.switchPage(to: .overview)
                overview.selectIntent(.rolling(preset: preset))
            }
            pages.persistControls()
        case .togglePrivacy:
            Task { await model.togglePrivacyMode() }
        case .toggleProtocol(let proto):
            if inAudit {
                audit.filterState.protocolFilter = audit.filterState.protocolFilter == proto ? nil : proto
                audit.commitFilterChange()
            } else {
                coordinator.switchPage(to: .overview)
                overview.filterState.protocolFilter = overview.filterState.protocolFilter == proto ? nil : proto
                overview.commitFilterChange()
            }
            pages.persistControls()
        case .clearOverviewFilters:
            pages.overviewStore.filterState = TrafficFilterState(scope: .proxy)
            pages.overviewStore.commitFilterChange()
            pages.persistControls()
            coordinator.switchPage(to: .overview)
        case .openExportPreview:
            coordinator.switchPage(to: .overview)
            pages.overviewStore.exportPreviewTrigger &+= 1
        case .addEntityFilter(let entity, let exclude):
            guard !model.privacyMode else { return }
            if inAudit {
                audit.updateSearch(entity.name, immediate: true)
                return
            }
            if let kind = FilterChipKind(rawValue: entity.kind) {
                let chip = TrafficFilterChip(
                    kind: kind,
                    mode: (exclude && kind.supportsExclude) ? .exclude : .include,
                    entityId: entity.id,
                    value: entity.stableKey,
                    stableKey: entity.stableKey,
                    label: entity.name
                )
                coordinator.switchPage(to: .overview)
                if overview.filterState.chips.contains(chip) {
                    overview.filterState.removeChip(id: chip.id)
                } else {
                    overview.filterState.upsertChip(chip)
                }
                overview.commitFilterChange()
                pages.persistControls()
            }
        case .openEntityInspector(let entity):
            guard !model.privacyMode else { return }
            let target = EntityInspectorTarget(
                entityType: entity.kind == "app" ? "app" : "domain",
                appId: entity.kind == "app" ? entity.id : nil,
                appKey: entity.kind == "app" ? entity.stableKey : nil,
                appName: entity.kind == "app" ? entity.name : nil,
                domain: entity.kind == "domain" ? entity.stableKey : nil,
                sourceRoute: workspace.activeRoute,
                sourceIntent: inAudit ? audit.intent : overview.intent,
                sourceZoom: inAudit ? audit.zoom : overview.zoom,
                sourceAnchorTs: inAudit ? audit.listAnchorTs : overview.anchorTs,
                sourceFilter: (inAudit ? audit.filterState : overview.filterState).toDimensionFilter()
            )
            workspace.openInspector(target)
        }
    }
}
