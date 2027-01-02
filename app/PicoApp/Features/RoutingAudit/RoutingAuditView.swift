import SwiftUI

/// Exact 1:1 replication of original Pico's Routing Audit page (`2-routing-audit.png`):
/// - Integrated 48pt `PicoUnifiedTopbar`: `Routing Audit` | `1m 5m 1h 6h 12h`, `Custom ▾`, Search input, `Filters ▾`, Refresh
/// - Clean underline tab bar (`IP-Only & Unknown` | `MATCH Fallback` | `Direct / Proxy Mix` with 2pt active blue underline)
///   + right inline `☐ Group by network` & `☑ Hide Private IPs` checkboxes (and minBytes / minMix controls)
/// - Crisp flat bordered table (`cornerRadius: 12`, `surfaceCard` header row, 57pt rows, 20×20 AppIcon,
///   blue `Inspect` link + copy icon button, expandable detail drawers)
/// - Pinned bottom footer bar (`Jan 1 22:17 – Jan 2 10:16` on left, `1–19 of 19` + pager on right).
public struct RoutingAuditView: View {
    @Environment(\.picoTheme) private var theme

    @ObservedObject var model: PicoAppModel
    let auditStore: RoutingAuditStore

    @State private var showFilterPopover = false

    public init(model: PicoAppModel, auditStore: RoutingAuditStore) {
        self.model = model
        self.auditStore = auditStore
    }

    public var body: some View {
        let isEn = model.language == "en"
        let s = model.strings

        GeometryReader { geo in
            let w = geo.size.width
            let compactTime = w < (isEn ? 880 : 900)

            VStack(spacing: 0) {
                // 1. Pinned 48pt Unified Topbar
                PicoUnifiedTopbar(
                    title: s.t("nav.audit"),
                    sidebarCollapsed: model.workspaceStore.isSidebarCollapsed
                ) {
                    EmptyView()
                } rightContent: {
                    TimeRangePickerView(
                        activeIntent: auditStore.intent,
                        compact: compactTime,
                        language: model.language,
                        retentionMinuteDays: model.settings?.retentionMinuteDays ?? 7,
                        retentionHourDays: model.settings?.retentionHourDays ?? 90,
                        service: model.client,
                        onSelectIntent: { auditStore.selectIntent($0) }
                    )

                    if !model.privacyMode {
                        auditSearchField(isEn: isEn)
                            .frame(width: w >= 940 ? 244 : 176)
                    }

                    PicoToolbarPill(
                        active: auditStore.filterState.protocolFilter != nil || (!auditStore.isScopeDisabledForSplitTab && auditStore.filterState.scope != .proxy),
                        action: { showFilterPopover.toggle() }
                    ) {
                        HStack(spacing: 5) {
                            Image(systemName: "line.3.horizontal.decrease").font(.system(size: 11.5))
                            Text(isEn ? "Filters" : "筛选")
                            Image(systemName: "chevron.down").font(.system(size: 9.5, weight: .semibold)).opacity(0.7)
                        }
                    }
                    .popover(isPresented: $showFilterPopover, arrowEdge: .bottom) {
                        TrafficFilterPopoverView(
                            state: Binding(
                                get: { auditStore.filterState },
                                set: { auditStore.filterState = $0 }
                            ),
                            disableScopeSelection: auditStore.isScopeDisabledForSplitTab,
                            language: model.language,
                            privacyMode: model.privacyMode,
                            onCommit: { auditStore.commitFilterChange() }
                        )
                    }

                    PicoIconButton(
                        systemImage: "arrow.clockwise",
                        helpText: s.t("filter.refresh"),
                        disabled: auditStore.isLoading,
                        action: { auditStore.manualRefresh() }
                    )
                }

                // 2. Underline Tab Bar + Right Tab Options (`2-routing-audit.png`)
                subTabBar(isEn: isEn, compact: w < 760)

                // 3. Scrollable Table Container
                if auditStore.isLoading && auditStore.response == nil {
                    ProgressView()
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let err = auditStore.error, auditStore.response == nil {
                    VStack(spacing: 10) {
                        Text(model.privacyMode ? (isEn ? "Audit query failed." : "分流审计查询失败。") : err)
                            .font(PicoTypography.control)
                            .foregroundStyle(theme.statusDanger.color)
                        PicoToolbarPill(active: true, action: { auditStore.manualRefresh() }) {
                            Text(isEn ? "Retry" : "重试")
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let resp = auditStore.response {
                    ScrollView(.vertical) {
                        VStack(alignment: .leading, spacing: 12) {
                            bannersRow(resp: resp, isEn: isEn)

                            switch auditStore.activeTab {
                            case .ipAndUnknown:
                                ipAndUnknownContent(resp.ipUnknown, isEn: isEn, compact: w < 860)
                            case .matchFallback:
                                matchFallbackTable(resp.matchItems, isEn: isEn, compact: w < 860)
                            case .splitRoute:
                                splitRouteTable(resp.splitItems, isEn: isEn, compact: w < 860)
                            }
                        }
                        .padding(.horizontal, 20)
                        .padding(.vertical, 16)
                    }

                    // 4. Pinned Bottom Footer (`Jan 1 22:17 – Jan 2 10:16` | `1–19 of 19`)
                    paginationFooter(resp: resp, isEn: isEn)
                }
            }
            .background(theme.surfaceCanvas.color)
        }
    }

    // MARK: - Search Field & Underline Tabs

    @ViewBuilder
    private func auditSearchField(isEn: Bool) -> some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11.5))
                .foregroundStyle(theme.labelTertiary.color)
            TextField(
                isEn ? "Search IP, domain, app or node" : "搜索 IP、域名、应用或节点",
                text: Binding(
                    get: { auditStore.search },
                    set: { auditStore.updateSearch($0) }
                )
            )
            .textFieldStyle(.plain)
            .font(PicoTypography.control)
            .foregroundStyle(theme.labelPrimary.color)
            if !auditStore.search.isEmpty {
                Button {
                    auditStore.updateSearch("", immediate: true)
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(theme.labelTertiary.color)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 9)
        .frame(height: 28)
        .background(RoundedRectangle(cornerRadius: 7).fill(theme.surfaceControl.color))
        .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(theme.separator.color, lineWidth: 0.5))
    }

    @ViewBuilder
    private func subTabBar(isEn: Bool, compact: Bool) -> some View {
        let tabs: [(AuditTabKind, String)] = [
            (.ipAndUnknown, isEn ? "IP-Only & Unknown" : "纯 IP 与未知"),
            (.matchFallback, isEn ? "MATCH Fallback" : "MATCH 兜底"),
            (.splitRoute, isEn ? "Direct / Proxy Mix" : "直连 / 代理混用"),
        ]

        HStack(spacing: compact ? 6 : 18) {
            HStack(spacing: compact ? 12 : 20) {
                ForEach(tabs, id: \.0) { tab, label in
                    let active = auditStore.activeTab == tab
                    Button {
                        auditStore.selectTab(tab)
                    } label: {
                        VStack(spacing: 0) {
                            Text(label)
                                .font(PicoTypography.control)
                                .foregroundStyle(active ? theme.accent.color : theme.labelSecondary.color)
                                .frame(height: 42)
                                .lineLimit(1)
                            Rectangle()
                                .fill(active ? theme.accent.color : Color.clear)
                                .frame(height: 2)
                        }
                        .fixedSize(horizontal: true, vertical: false)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }

            Spacer(minLength: 10)

            HStack(spacing: compact ? 8 : 14) {
                if auditStore.activeTab == .ipAndUnknown {
                    PicoCheckbox(
                        isEn ? (compact ? "Group" : "Group by network") : "按网段分组",
                        isOn: Binding(
                            get: { auditStore.groupByNetwork },
                            set: { auditStore.setGroupByNetwork($0) }
                        )
                    )

                    PicoCheckbox(
                        isEn ? (compact ? "Hide private" : "Hide Private IPs") : "隐藏内网 IP",
                        isOn: Binding(
                            get: { auditStore.hidePrivateIps },
                            set: { auditStore.setHidePrivateIps($0) }
                        )
                    )
                } else {
                    Menu {
                        Button(isEn ? "Min Traffic: Any" : "最小流量：不限") { auditStore.setMinBytes(0) }
                        Button("≥ 100 KB") { auditStore.setMinBytes(100 * 1024) }
                        Button("≥ 1 MB") { auditStore.setMinBytes(1_048_576) }
                        Button("≥ 10 MB") { auditStore.setMinBytes(10 * 1_048_576) }
                    } label: {
                        HStack(spacing: 4) {
                            Text(auditStore.minBytes == 0 ? (isEn ? "Min Traffic" : "最小流量") : "≥ \(TrafficFormatters.formatCompactBytes(auditStore.minBytes))")
                            Image(systemName: "chevron.down").font(.system(size: 9))
                        }
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.labelSecondary.color)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(RoundedRectangle(cornerRadius: 6).fill(theme.surfaceControl.color))
                        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(theme.separator.color, lineWidth: 0.5))
                    }
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .menuIndicator(.hidden)
                    .fixedSize()

                    if auditStore.activeTab == .splitRoute {
                        Menu {
                            Button("≥ 0%") { auditStore.setMinMixPercent(0) }
                            Button("≥ 5%") { auditStore.setMinMixPercent(5) }
                            Button("≥ 10%") { auditStore.setMinMixPercent(10) }
                            Button("≥ 25%") { auditStore.setMinMixPercent(25) }
                        } label: {
                            HStack(spacing: 4) {
                                Text(auditStore.minMixPercent == 0 ? (isEn ? "Min Mix" : "混用阈值") : "≥ \(auditStore.minMixPercent)%")
                                Image(systemName: "chevron.down").font(.system(size: 9))
                            }
                            .font(PicoTypography.micro)
                            .foregroundStyle(theme.labelSecondary.color)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(RoundedRectangle(cornerRadius: 6).fill(theme.surfaceControl.color))
                        }
                        .menuStyle(.borderlessButton)
                        .fixedSize()
                    }
                }
            }
        }
        .padding(.horizontal, 20)
        .overlay(alignment: .bottom) {
            Rectangle().fill(theme.separator.color).frame(height: 1)
        }
    }

    // MARK: - Banners

    @ViewBuilder
    private func bannersRow(resp: RoutingAuditResponse, isEn: Bool) -> some View {
        if resp.scopeIgnoredForAudit {
            HStack(spacing: 6) {
                Image(systemName: "info.circle").foregroundStyle(theme.accent.color)
                Text(isEn ? "Direct / Proxy mix audit inspects both sides together." : "直连 / 代理混用审计自动合并双侧数据。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelSecondary.color)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(RoundedRectangle(cornerRadius: 8).fill(theme.surfaceCard.color))
        }
        if resp.crossesSemanticsCutoff {
            let cut = resp.semanticsV2Ts.map { TrafficFormatters.formatShortDateTime(ts: $0, language: model.language) } ?? ""
            HStack(spacing: 6) {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(theme.statusWarn.color)
                Text(
                    isEn
                        ? "Range spans pre-v2 attribution history (\(cut)); legacy unknown entries are expected."
                        : "区间跨越归因语义升级前的数据（\(cut)），早期未知项并非配置错误。"
                )
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(RoundedRectangle(cornerRadius: 8).fill(theme.statusWarnSoft.color))
        }
    }

    // MARK: - Tab 1: IP-Only & Unknown Table (`2-routing-audit.png`)

    @ViewBuilder
    private func ipAndUnknownContent(_ data: IpAndUnknownAuditDto?, isEn: Bool, compact: Bool) -> some View {
        if let data {
            if let ua = data.unknownApp, ua.totalBytes > 0 {
                unknownSummaryBar(
                    title: isEn ? "Unknown App" : "未知应用",
                    bytes: ua.totalBytes,
                    targetCount: ua.targetCount,
                    detail: .unknownApp,
                    isEn: isEn
                )
            }
            if let ur = data.unknownRouting, (ur.unknownRuleBytes &+ ur.unknownExitBytes) > 0 {
                unknownSummaryBar(
                    title: isEn ? "Unknown Rule / Exit" : "未知规则／出口",
                    bytes: ur.unknownRuleBytes &+ ur.unknownExitBytes,
                    targetCount: ur.targetCount,
                    detail: .unknownRouting,
                    isEn: isEn
                )
            }

            if data.ipGroups.isEmpty {
                emptyState(isEn: isEn)
            } else {
                VStack(spacing: 0) {
                    // Sticky-style header row (`surfaceCard`, 33pt height)
                    HStack(spacing: compact ? 8 : 14) {
                        Text(isEn ? "IP address" : "IP 地址").frame(maxWidth: .infinity, alignment: .leading)
                        Text(isEn ? "Main source" : "主要来源").frame(width: compact ? 126 : 184, alignment: .leading)
                        Text(isEn ? "Main exit" : "主要出口").frame(width: compact ? 128 : 176, alignment: .leading)
                        Text(isEn ? "Traffic" : "流量").frame(width: compact ? 78 : 90, alignment: .trailing)
                        Text("").frame(width: compact ? 86 : 92)
                    }
                    .font(PicoTypography.control)
                    .foregroundStyle(theme.labelSecondary.color)
                    .padding(.horizontal, 16)
                    .frame(height: 35)
                    .background(theme.surfaceCard.color)

                    ForEach(data.ipGroups, id: \.prefix) { grp in
                        let detail = AuditDetail.ipMembers(prefix: grp.prefix)
                        let key = RoutingAuditStore.detailKey(for: detail)
                        let expanded = auditStore.expandedDetails[key]
                        let isCidr = grp.prefix.contains("/")
                        let ruleSpec: ClashRuleSpec = isCidr ? .ipCidr(grp.prefix) : .ipSingle(grp.prefix)
                        let protoMeta = "\(grp.isIpv6 ? "IPv6" : "IPv4") · \(protocolTag(tcp: grp.tcpBytes, udp: grp.udpBytes))"

                        VStack(spacing: 0) {
                            Rectangle().fill(theme.separatorSubtle.color).frame(height: 0.75)

                            HStack(spacing: compact ? 8 : 14) {
                                // Column 1: IP address + protocol subtitle
                                Button {
                                    if isCidr && grp.ipCount > 1 {
                                        auditStore.toggleDetail(detail)
                                    } else {
                                        model.workspaceStore.openInspector(
                                            auditStore.makeInspectorTarget(entityType: "domain", domain: grp.prefix)
                                        )
                                    }
                                } label: {
                                    HStack(spacing: 6) {
                                        if isCidr && grp.ipCount > 1 {
                                            Image(systemName: expanded != nil ? "chevron.down" : "chevron.right")
                                                .font(.system(size: 10, weight: .semibold))
                                                .foregroundStyle(theme.labelTertiary.color)
                                        }
                                        VStack(alignment: .leading, spacing: 3) {
                                            Text(PrivacyRedactor.shared.maskDomain(grp.prefix, active: model.privacyMode))
                                                .font(PicoTypography.code)
                                                .fontWeight(.semibold)
                                                .foregroundStyle(theme.labelPrimary.color)
                                                .lineLimit(1)
                                            Text(isCidr ? "\(protoMeta) · \(grp.ipCount) IPs" : protoMeta)
                                                .font(PicoTypography.micro)
                                                .foregroundStyle(theme.labelSecondary.color)
                                        }
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)

                                // Column 2: Main source (20×20 AppIcon + name)
                                HStack(spacing: 8) {
                                    AppIconView(
                                        rowIdentity: "audit-ip-\(grp.prefix)",
                                        cacheKey: grp.topAppIcon,
                                        iconsDirectory: model.iconsDirectoryURL,
                                        loader: model.shellCoordinator.iconLoader,
                                        privacyMode: model.privacyMode,
                                        size: 20
                                    )
                                    Text(PrivacyRedactor.shared.maskAppName(grp.topAppName, stableKey: grp.topAppKey, language: model.language, active: model.privacyMode))
                                        .font(PicoTypography.control)
                                        .foregroundStyle(theme.labelPrimary.color)
                                        .lineLimit(1)
                                }
                                .frame(width: compact ? 126 : 184, alignment: .leading)

                                // Column 3: Main exit
                                Text(PrivacyRedactor.shared.maskProxyNode(grp.topExit, language: model.language, active: model.privacyMode))
                                    .font(PicoTypography.control)
                                    .foregroundStyle(theme.labelSecondary.color)
                                    .lineLimit(1)
                                    .frame(width: compact ? 128 : 176, alignment: .leading)

                                // Column 4: Traffic bytes
                                Text(TrafficFormatters.formatBytes(grp.totalBytes))
                                    .font(PicoTypography.controlMonoDigits)
                                    .fontWeight(.semibold)
                                    .foregroundStyle(theme.labelPrimary.color)
                                    .frame(width: compact ? 78 : 90, alignment: .trailing)

                                // Column 5: Inspect link + Copy Rule button
                                HStack(spacing: 10) {
                                    Button(isEn ? "Inspect" : "详情") {
                                        model.workspaceStore.openInspector(
                                            auditStore.makeInspectorTarget(entityType: "domain", domain: grp.prefix)
                                        )
                                    }
                                    .buttonStyle(.plain)
                                    .font(PicoTypography.control)
                                    .fontWeight(.medium)
                                    .foregroundStyle(theme.accent.color)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: false)

                                    CopyRuleMenuView(spec: ruleSpec, privacyMode: model.privacyMode, language: model.language, compactIconOnly: true)
                                }
                                .frame(width: compact ? 86 : 92, alignment: .trailing)
                            }
                            .padding(.horizontal, 16)
                            .frame(minHeight: 56)
                            .background(expanded != nil ? theme.surfaceSubtle.color : Color.clear)

                            if let state = expanded {
                                auditDetailDrawer(state: state, isEn: isEn)
                            }
                        }
                    }
                }
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(theme.separator.color, lineWidth: 1))
            }
        } else {
            emptyState(isEn: isEn)
        }
    }

    @ViewBuilder
    private func unknownSummaryBar(
        title: String,
        bytes: UInt64,
        targetCount: Int,
        detail: AuditDetail,
        isEn: Bool
    ) -> some View {
        let key = RoutingAuditStore.detailKey(for: detail)
        let expanded = auditStore.expandedDetails[key]

        VStack(spacing: 0) {
            Button {
                auditStore.toggleDetail(detail)
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: expanded != nil ? "chevron.down" : "chevron.right")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(theme.labelSecondary.color)
                    Text(title)
                        .font(PicoTypography.bodyMedium)
                        .foregroundStyle(theme.labelPrimary.color)
                    Spacer()
                    Text(isEn ? "\(targetCount) targets" : "\(targetCount) 个目标")
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                    Text(TrafficFormatters.formatBytes(bytes))
                        .font(PicoTypography.controlMonoDigits)
                        .fontWeight(.semibold)
                        .foregroundStyle(theme.labelPrimary.color)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if let state = expanded {
                auditDetailDrawer(state: state, isEn: isEn)
            }
        }
        .background(RoundedRectangle(cornerRadius: 10).fill(theme.surfaceCard.color))
    }

    // MARK: - Tab 2: MATCH Fallback Table

    @ViewBuilder
    private func matchFallbackTable(_ items: [MatchFallbackAuditItemDto], isEn: Bool, compact: Bool) -> some View {
        if items.isEmpty {
            emptyState(isEn: isEn)
        } else {
            VStack(spacing: 0) {
                HStack(spacing: compact ? 8 : 14) {
                    Text(isEn ? "Domain / Target" : "域名 / 目标").frame(maxWidth: .infinity, alignment: .leading)
                    Text(isEn ? "Main source" : "主要来源").frame(width: compact ? 126 : 184, alignment: .leading)
                    Text(isEn ? "Main exit" : "主要出口").frame(width: compact ? 144 : 180, alignment: .leading)
                    Text(isEn ? "MATCH Traffic" : "MATCH 流量").frame(width: compact ? 96 : 110, alignment: .trailing)
                    Text("").frame(width: compact ? 86 : 92)
                }
                .font(PicoTypography.control)
                .foregroundStyle(theme.labelSecondary.color)
                .padding(.horizontal, 16)
                .frame(height: 35)
                .background(theme.surfaceCard.color)

                ForEach(items, id: \.domain) { item in
                    let ruleSpec: ClashRuleSpec = item.isIp ? .ipSingle(item.domain) : .domainSuffix(item.domain)
                    Rectangle().fill(theme.separatorSubtle.color).frame(height: 0.75)

                    HStack(spacing: compact ? 8 : 14) {
                        Button {
                            model.workspaceStore.openInspector(
                                auditStore.makeInspectorTarget(entityType: "domain", domain: item.domain)
                            )
                        } label: {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(PrivacyRedactor.shared.maskDomain(item.domain, active: model.privacyMode))
                                    .font(PicoTypography.code)
                                    .fontWeight(.semibold)
                                    .foregroundStyle(theme.labelPrimary.color)
                                    .lineLimit(1)
                                Text(String(format: "MATCH %.1f%% · %@", item.matchShare * 100.0, protocolTag(tcp: item.tcpBytes, udp: item.udpBytes)))
                                    .font(PicoTypography.micro)
                                    .foregroundStyle(theme.labelSecondary.color)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)

                        HStack(spacing: 8) {
                            AppIconView(
                                rowIdentity: "audit-match-\(item.domain)",
                                cacheKey: item.topAppIcon,
                                iconsDirectory: model.iconsDirectoryURL,
                                loader: model.shellCoordinator.iconLoader,
                                privacyMode: model.privacyMode,
                                size: 20
                            )
                            Text(PrivacyRedactor.shared.maskAppName(item.topAppName, stableKey: item.topAppKey, language: model.language, active: model.privacyMode))
                                .font(PicoTypography.control)
                                .foregroundStyle(theme.labelPrimary.color)
                                .lineLimit(1)
                        }
                        .frame(width: compact ? 126 : 184, alignment: .leading)

                        Text(PrivacyRedactor.shared.maskProxyNode(item.topExit, language: model.language, active: model.privacyMode))
                            .font(PicoTypography.control)
                            .foregroundStyle(theme.labelSecondary.color)
                            .lineLimit(1)
                            .frame(width: compact ? 144 : 180, alignment: .leading)

                        Text(TrafficFormatters.formatBytes(item.matchBytes))
                            .font(PicoTypography.controlMonoDigits)
                            .fontWeight(.semibold)
                            .foregroundStyle(theme.labelPrimary.color)
                            .frame(width: compact ? 96 : 110, alignment: .trailing)

                        HStack(spacing: 10) {
                            Button(isEn ? "Inspect" : "详情") {
                                model.workspaceStore.openInspector(
                                    auditStore.makeInspectorTarget(entityType: "domain", domain: item.domain)
                                )
                            }
                            .buttonStyle(.plain)
                            .font(PicoTypography.control)
                            .fontWeight(.medium)
                            .foregroundStyle(theme.accent.color)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)

                            CopyRuleMenuView(spec: ruleSpec, privacyMode: model.privacyMode, language: model.language, compactIconOnly: true)
                        }
                        .frame(width: compact ? 86 : 92, alignment: .trailing)
                    }
                    .padding(.horizontal, 16)
                    .frame(minHeight: 56)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(theme.separator.color, lineWidth: 1))
        }
    }

    // MARK: - Tab 3: Direct / Proxy Mix Table

    @ViewBuilder
    private func splitRouteTable(_ items: [SplitRouteAuditItemDto], isEn: Bool, compact: Bool) -> some View {
        if items.isEmpty {
            emptyState(isEn: isEn)
        } else {
            VStack(spacing: 0) {
                HStack(spacing: compact ? 8 : 14) {
                    Text(isEn ? "Root Domain" : "根域名").frame(maxWidth: .infinity, alignment: .leading)
                    Text(isEn ? "Proxy / Direct" : "代理 / 直连").frame(width: compact ? 144 : 180, alignment: .leading)
                    Text(isEn ? "Minor Side" : "较少一侧").frame(width: compact ? 94 : 115, alignment: .trailing)
                    Text("").frame(width: compact ? 124 : 150)
                }
                .font(PicoTypography.control)
                .foregroundStyle(theme.labelSecondary.color)
                .padding(.horizontal, 16)
                .frame(height: 35)
                .background(theme.surfaceCard.color)

                ForEach(items, id: \.domain) { item in
                    let proxyDetail = AuditDetail.splitPaths(domain: item.domain, side: .proxy)
                    let directDetail = AuditDetail.splitPaths(domain: item.domain, side: .direct)
                    let proxyState = auditStore.expandedDetails[RoutingAuditStore.detailKey(for: proxyDetail)]
                    let directState = auditStore.expandedDetails[RoutingAuditStore.detailKey(for: directDetail)]

                    VStack(spacing: 0) {
                        Rectangle().fill(theme.separatorSubtle.color).frame(height: 0.75)

                        HStack(spacing: compact ? 8 : 14) {
                            Button {
                                model.workspaceStore.openInspector(
                                    auditStore.makeInspectorTarget(entityType: "domain", domain: item.domain)
                                )
                            } label: {
                                VStack(alignment: .leading, spacing: 3) {
                                    HStack(spacing: 6) {
                                        Text(PrivacyRedactor.shared.maskDomain(item.domain, active: model.privacyMode))
                                            .font(PicoTypography.code)
                                            .fontWeight(.semibold)
                                            .foregroundStyle(theme.labelPrimary.color)
                                            .lineLimit(1)
                                        if item.concurrentSplit {
                                            Text(isEn ? "Concurrent" : "并发")
                                                .font(.system(size: 10, weight: .semibold))
                                                .foregroundStyle(theme.statusWarn.color)
                                                .padding(.horizontal, 5)
                                                .padding(.vertical, 1)
                                                .background(RoundedRectangle(cornerRadius: 4).fill(theme.statusWarnSoft.color))
                                        }
                                    }
                                    Text(PrivacyRedactor.shared.maskAppName(item.topAppName, stableKey: item.topAppKey, language: model.language, active: model.privacyMode))
                                        .font(PicoTypography.micro)
                                        .foregroundStyle(theme.labelSecondary.color)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)

                            HStack(spacing: 8) {
                                Text("\(isEn ? "Proxy" : "代理") \(TrafficFormatters.formatCompactBytes(item.proxyBytes))")
                                    .foregroundStyle(theme.accent.color)
                                Text("·").foregroundStyle(theme.labelTertiary.color)
                                Text("\(isEn ? "Direct" : "直连") \(TrafficFormatters.formatCompactBytes(item.directBytes))")
                                    .foregroundStyle(theme.statusOk.color)
                            }
                            .font(PicoTypography.microMonoDigits)
                            .frame(width: compact ? 144 : 180, alignment: .leading)

                            VStack(alignment: .trailing, spacing: 2) {
                                Text(TrafficFormatters.formatBytes(item.minorBytes))
                                    .font(PicoTypography.controlMonoDigits)
                                    .fontWeight(.semibold)
                                    .foregroundStyle(theme.labelPrimary.color)
                                Text(String(format: "%.1f%%", item.minorShare * 100.0))
                                    .font(PicoTypography.microMonoDigits)
                                    .foregroundStyle(theme.labelTertiary.color)
                            }
                            .frame(width: compact ? 94 : 115, alignment: .trailing)

                            HStack(spacing: 8) {
                                Button(isEn ? "Proxy" : "代理路径") { auditStore.toggleDetail(proxyDetail) }
                                    .buttonStyle(.plain)
                                    .font(PicoTypography.micro)
                                    .foregroundStyle(proxyState != nil ? theme.accent.color : theme.labelSecondary.color)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 3)
                                    .background(RoundedRectangle(cornerRadius: 5).fill(proxyState != nil ? theme.accentSoft.color : theme.surfaceControl.color))

                                Button(isEn ? "Direct" : "直连路径") { auditStore.toggleDetail(directDetail) }
                                    .buttonStyle(.plain)
                                    .font(PicoTypography.micro)
                                    .foregroundStyle(directState != nil ? theme.accent.color : theme.labelSecondary.color)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 3)
                                    .background(RoundedRectangle(cornerRadius: 5).fill(directState != nil ? theme.accentSoft.color : theme.surfaceControl.color))

                                CopyRuleMenuView(spec: .domainSuffix(item.domain), privacyMode: model.privacyMode, language: model.language)
                            }
                            .frame(width: compact ? 124 : 150, alignment: .trailing)
                        }
                        .padding(.horizontal, 16)
                        .frame(minHeight: 56)

                        if let ps = proxyState { auditDetailDrawer(state: ps, isEn: isEn) }
                        if let ds = directState { auditDetailDrawer(state: ds, isEn: isEn) }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(theme.separator.color, lineWidth: 1))
        }
    }

    // MARK: - Detail Drawer & Footer

    @ViewBuilder
    private func auditDetailDrawer(state: AuditDetailRowState, isEn: Bool) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if state.isLoading {
                ProgressView().controlSize(.small)
            } else if let err = state.error {
                HStack(spacing: 8) {
                    Text(model.privacyMode ? (isEn ? "Detail load failed." : "详情加载失败。") : err)
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.statusDanger.color)
                    Button(isEn ? "Retry" : "重试") { _ = auditStore.retryDetail(state.detail) }
                        .buttonStyle(.plain)
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.accent.color)
                }
            } else if let resp = state.response {
                ForEach(Array(resp.members.enumerated()), id: \.offset) { _, m in
                    HStack {
                        Text(PrivacyRedactor.shared.maskDomain(m.ip, active: model.privacyMode))
                            .font(PicoTypography.codeMicro)
                            .foregroundStyle(theme.labelPrimary.color)
                        Spacer()
                        Text(PrivacyRedactor.shared.maskProxyNode(m.topExit, language: model.language, active: model.privacyMode))
                            .font(PicoTypography.micro)
                            .foregroundStyle(theme.labelSecondary.color)
                        Text(TrafficFormatters.formatBytes(m.totalBytes))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelPrimary.color)
                    }
                }
                ForEach(Array(resp.targets.enumerated()), id: \.offset) { _, t in
                    HStack {
                        Text(PrivacyRedactor.shared.maskDomain(t.domain, active: model.privacyMode))
                            .font(PicoTypography.control)
                            .foregroundStyle(theme.labelPrimary.color)
                        Spacer()
                        Text(TrafficFormatters.formatBytes(t.totalBytes))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelPrimary.color)
                    }
                }
                ForEach(Array(resp.paths.enumerated()), id: \.offset) { _, p in
                    HStack {
                        Text("\(PrivacyRedactor.shared.maskRule(p.ruleFull, language: model.language, active: model.privacyMode)) → \(PrivacyRedactor.shared.maskProxyNode(p.exitNode, language: model.language, active: model.privacyMode))")
                            .font(PicoTypography.micro)
                            .foregroundStyle(theme.labelSecondary.color)
                            .lineLimit(1)
                        Spacer()
                        Text(TrafficFormatters.formatBytes(p.totalBytes))
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelPrimary.color)
                    }
                }

                if state.offset > 0 || state.hasMore {
                    HStack(spacing: 10) {
                        Text("\(state.offset + 1)–\(min(Int(state.offset) + Int(state.limit), resp.totalCount)) / \(resp.totalCount)")
                            .font(PicoTypography.microMonoDigits)
                            .foregroundStyle(theme.labelTertiary.color)
                        Spacer()
                        PicoIconButton(
                            systemImage: "chevron.left",
                            disabled: state.offset == 0,
                            action: {
                                let prev = state.offset >= RoutingAuditStore.detailPageSize ? state.offset - RoutingAuditStore.detailPageSize : 0
                                _ = auditStore.paginateDetail(state.detail, offset: prev)
                            }
                        )
                        PicoIconButton(
                            systemImage: "chevron.right",
                            disabled: !state.hasMore,
                            action: {
                                _ = auditStore.paginateDetail(state.detail, offset: state.offset + RoutingAuditStore.detailPageSize)
                            }
                        )
                    }
                }
            }
        }
        .padding(.leading, 36)
        .padding(.trailing, 16)
        .padding(.vertical, 10)
        .background(theme.surfaceSubtle.color)
        .overlay(alignment: .top) {
            Rectangle().fill(theme.separatorSubtle.color).frame(height: 0.75)
        }
    }

    @ViewBuilder
    private func paginationFooter(resp: RoutingAuditResponse, isEn: Bool) -> some View {
        let fromIdx = resp.totalCount == 0 ? 0 : (auditStore.offset + 1)
        let toIdx = min(resp.totalCount, auditStore.offset + RoutingAuditStore.listPageSize)
        HStack {
            Text(
                TrafficFormatters.formatRangeDisplay(
                    startTs: resp.range.effectiveStartTs,
                    endTs: resp.range.effectiveEndTs,
                    language: model.language
                )
            )
            .font(PicoTypography.controlMonoDigits)
            .foregroundStyle(theme.labelSecondary.color)

            Spacer()

            HStack(spacing: 10) {
                Text(isEn ? "\(fromIdx)–\(toIdx) of \(resp.totalCount)" : "第 \(fromIdx)–\(toIdx) 项 / 共 \(resp.totalCount) 项")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)

                if auditStore.totalPages > 1 {
                    HStack(spacing: 2) {
                        PicoIconButton(
                            systemImage: "chevron.left",
                            disabled: auditStore.offset == 0 || auditStore.isLoading,
                            action: {
                                let prev = auditStore.offset >= RoutingAuditStore.listPageSize ? auditStore.offset - RoutingAuditStore.listPageSize : 0
                                _ = auditStore.goToPage(offset: prev)
                            }
                        )
                        PicoIconButton(
                            systemImage: "chevron.right",
                            disabled: !resp.hasMore || auditStore.isLoading,
                            action: {
                                _ = auditStore.goToPage(offset: auditStore.offset + RoutingAuditStore.listPageSize)
                            }
                        )
                    }
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 8)
        .background(theme.surfaceCanvas.color)
        .overlay(alignment: .top) {
            Rectangle().fill(theme.separator.color).frame(height: 1)
        }
    }

    private func protocolTag(tcp: UInt64, udp: UInt64) -> String {
        if tcp > 0 && udp > 0 { return "TCP · UDP" }
        if udp > 0 { return "UDP" }
        return "TCP"
    }

    private func emptyState(isEn: Bool) -> some View {
        Text(isEn ? "No audit findings for the current criteria." : "当前条件下未发现分流异常项。")
            .font(PicoTypography.body)
            .foregroundStyle(theme.labelSecondary.color)
            .frame(maxWidth: .infinity, minHeight: 160)
    }
}
