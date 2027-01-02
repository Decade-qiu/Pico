import AppKit
import SwiftUI

/// Exact 1:1 replication of original Pico's Connections page (`3-connections.png`):
/// - Integrated 48pt `PicoUnifiedTopbar`: `Connections` + count pill + `[Active | Closed]` | `[⏸ Pause]` + red `[Close All]` (3s confirm)
/// - Full-width `RealtimeWaveView` dual-axis 60s chart card
/// - Inline Search + `[All | TCP | UDP]` + `[Proxy]` toggle + `[Rate | Total | Time]` segmented controls
/// - Virtualized 48pt 2-line `NativeDataTable<ConnectionTableRow>` card (`App / Process`, `Target & Matched Rule`,
///   `Exit Node` blue/gray pill, `Live Rate`, `Transferred`).
public struct ConnectionsView: View {
    @Environment(\.picoTheme) private var theme

    @ObservedObject var model: PicoAppModel
    let connectionsStore: ConnectionsStore
    let waveStore: WaveStore

    public init(
        model: PicoAppModel,
        connectionsStore: ConnectionsStore,
        waveStore: WaveStore
    ) {
        self.model = model
        self.connectionsStore = connectionsStore
        self.waveStore = waveStore
    }

    public var body: some View {
        let isEn = model.language == "en"
        let s = model.strings

        VStack(spacing: 0) {
            // 1. Pinned 48pt Unified Topbar
            PicoUnifiedTopbar(
                title: s.t("nav.connections"),
                sidebarCollapsed: model.workspaceStore.isSidebarCollapsed
            ) {
                HStack(spacing: 8) {
                    Text("\(connectionsStore.rows.count)")
                        .font(PicoTypography.microMonoDigits)
                        .foregroundStyle(theme.labelSecondary.color)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 2.5)
                        .background(Capsule().fill(theme.surfaceControl.color))

                    PicoSegmentedControl(
                        options: [
                            PicoSegmentedOption(value: "active", label: isEn ? "Active" : "活跃"),
                            PicoSegmentedOption(value: "closed", label: isEn ? "Closed" : "已关闭"),
                        ],
                        selection: connectionsStore.tab,
                        compact: true,
                        onSelect: { connectionsStore.setTab($0) }
                    )
                }
            } rightContent: {
                PicoToolbarPill(
                    active: connectionsStore.isPaused,
                    action: { connectionsStore.setPaused(!connectionsStore.isPaused) }
                ) {
                    HStack(spacing: 5) {
                        Image(systemName: connectionsStore.isPaused ? "play.fill" : "pause.fill")
                            .font(.system(size: 10.5))
                        Text(connectionsStore.isPaused ? (isEn ? "Resume" : "继续") : (isEn ? "Pause" : "暂停"))
                    }
                }

                if connectionsStore.isActiveTab {
                    if let pending = connectionsStore.pendingConfirmation {
                        PicoToolbarPill(
                            destructive: true,
                            action: { _ = connectionsStore.confirmPendingDisconnect() }
                        ) {
                            Text(confirmButtonLabel(pending, isEn: isEn))
                        }
                        PicoToolbarPill(action: { connectionsStore.cancelPendingConfirmation() }) {
                            Text(isEn ? "Cancel" : "取消")
                        }
                    } else if !connectionsStore.selectedRowIds.isEmpty {
                        PicoToolbarPill(
                            destructive: true,
                            disabled: !connectionsStore.canDisconnectNow,
                            action: { _ = connectionsStore.prepareSelectedBatchDisconnect() }
                        ) {
                            Text(isEn ? "Close Selected (\(connectionsStore.selectedRowIds.count))" : "断开所选 (\(connectionsStore.selectedRowIds.count))")
                        }
                    } else {
                        PicoToolbarPill(
                            destructive: true,
                            disabled: !connectionsStore.canDisconnectNow || connectionsStore.rows.isEmpty,
                            action: { _ = connectionsStore.prepareFilteredResultsBatchDisconnect() }
                        ) {
                            Text(isEn ? "Close All" : "断开全部")
                        }
                    }
                }
            }

            // 2. Main Body Container (`padding: 16pt 20pt`, spacing `12pt`)
            VStack(spacing: 12) {
                RealtimeWaveView(
                    store: waveStore,
                    language: model.language,
                    isPausedGlobally: model.traySnapshot?.paused ?? false,
                    height: 124
                )

                // Inline Search + Protocol + Proxy + Sort bar (`3-connections.png`)
                HStack(spacing: 10) {
                    if !model.privacyMode {
                        HStack(spacing: 7) {
                            Image(systemName: "magnifyingglass")
                                .font(.system(size: 12))
                                .foregroundStyle(theme.labelTertiary.color)
                            TextField(
                                isEn ? "Search app, domain, IP, or node…" : "搜索应用、域名、IP 或节点…",
                                text: Binding(
                                    get: { connectionsStore.search },
                                    set: { connectionsStore.updateSearch($0) }
                                )
                            )
                            .textFieldStyle(.plain)
                            .font(PicoTypography.control)
                            .foregroundStyle(theme.labelPrimary.color)
                            if !connectionsStore.search.isEmpty {
                                Button {
                                    connectionsStore.updateSearch("", immediate: true)
                                } label: {
                                    Image(systemName: "xmark.circle.fill")
                                        .font(.system(size: 11))
                                        .foregroundStyle(theme.labelTertiary.color)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, 10)
                        .frame(height: 28)
                        .frame(minWidth: 180, maxWidth: 320)
                        .background(RoundedRectangle(cornerRadius: 8).fill(theme.surfaceControl.color))
                        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.separator.color, lineWidth: 0.5))
                    }
                    Spacer(minLength: 0)

                    PicoSegmentedControl(
                        options: [
                            PicoSegmentedOption(value: "all", label: isEn ? "All" : "全部"),
                            PicoSegmentedOption(value: "tcp", label: "TCP"),
                            PicoSegmentedOption(value: "udp", label: "UDP"),
                        ],
                        selection: connectionsStore.protocolFilter ?? "all",
                        compact: true,
                        onSelect: { connectionsStore.setProtocol($0 == "all" ? nil : $0) }
                    )

                    PicoToolbarPill(
                        active: connectionsStore.onlyProxy,
                        action: { connectionsStore.setOnlyProxy(!connectionsStore.onlyProxy) }
                    ) {
                        Text(isEn ? "Proxy" : "仅代理")
                    }

                    PicoSegmentedControl(
                        options: [
                            PicoSegmentedOption(value: "rate", label: isEn ? "Rate" : "速率"),
                            PicoSegmentedOption(value: "total", label: isEn ? "Total" : "流量"),
                            PicoSegmentedOption(value: "time", label: isEn ? "Time" : "时间"),
                        ],
                        selection: connectionsStore.sortBy,
                        compact: true,
                        onSelect: { connectionsStore.setSort(by: $0, descending: true) }
                    )
                }

                bannersRow(isEn: isEn)

                // 3. Connections Table Card (`surfaceCard`, `cornerRadius: 14`, 48pt two-line rows)
                VStack(spacing: 0) {
                    if connectionsStore.streamState == .waiting && connectionsStore.rows.isEmpty {
                        VStack(spacing: 8) {
                            ProgressView()
                            Text(isEn ? "Waiting for connection stream…" : "正在等待连接数据流…")
                                .font(PicoTypography.micro)
                                .foregroundStyle(theme.labelSecondary.color)
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else if case .ended(let reason) = connectionsStore.streamState, connectionsStore.rows.isEmpty {
                        VStack(spacing: 8) {
                            Image(systemName: "bolt.slash").foregroundStyle(theme.statusWarn.color)
                            Text(model.privacyMode ? (isEn ? "Connection stream disconnected." : "连接数据流已断开。") : reason)
                                .font(PicoTypography.control)
                                .foregroundStyle(theme.labelSecondary.color)
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else if connectionsStore.rows.isEmpty {
                        Text(
                            connectionsStore.isActiveTab
                                ? (isEn ? "No active connections matching filters." : "当前无匹配的活跃连接。")
                                : (isEn ? "No closed connections in buffer." : "最近关闭缓冲区暂无记录。")
                        )
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelTertiary.color)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else {
                        NativeDataTable(
                            rows: connectionsStore.rows,
                            columns: makeColumns(isEn: isEn),
                            selectedIds: connectionsStore.selectedRowIds,
                            sortIntent: NativeTableSortIntent(key: connectionsStore.sortBy, descending: connectionsStore.desc),
                            rowHeight: 48,
                            allowsMultipleSelection: connectionsStore.isActiveTab,
                            followTail: false,
                            privacyMode: model.privacyMode,
                            renderVersion: connectionsStore.queryVersion,
                            iconLoader: model.shellCoordinator.iconLoader,
                            iconsDirectory: model.iconsDirectoryURL,
                            onSelectionChanged: { connectionsStore.selectedRowIds = $0 },
                            onDoubleClickRow: { row in inspectDomain(row.item.target) },
                            onSortChanged: { intent in
                                connectionsStore.setSort(by: intent.key, descending: intent.descending)
                            },
                            contextMenuBuilder: { row, _ in
                                buildContextMenu(for: row, isEn: isEn)
                            }
                        )
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(RoundedRectangle(cornerRadius: 14).fill(theme.surfaceCard.color))
                .clipShape(RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(theme.separator.color, lineWidth: 0.75))
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)
        }
        .background(theme.surfaceCanvas.color)
    }

    // MARK: - Banners & Confirmation Label

    private func confirmButtonLabel(_ pending: PendingDisconnectConfirmation, isEn: Bool) -> String {
        switch pending.scope {
        case .single: return isEn ? "Confirm Close (3s)" : "确认断开 (3s)"
        case .selected(let n): return isEn ? "Confirm Close \(n) (3s)" : "确认断开 \(n) 条 (3s)"
        case .filteredResults(let n): return isEn ? "Confirm Close \(n) (3s)" : "确认断开全部 \(n) 条 (3s)"
        }
    }

    @ViewBuilder
    private func bannersRow(isEn: Bool) -> some View {
        if connectionsStore.isPossiblyTruncated {
            HStack(spacing: 6) {
                Image(systemName: "info.circle").foregroundStyle(theme.statusWarn.color)
                Text(
                    isEn
                        ? "Showing \(connectionsStore.rows.count) rows (query cap \(connectionsStore.limit); global active count shown above)."
                        : "当前显示 \(connectionsStore.rows.count) 条（已达查询上限 \(connectionsStore.limit)，全局活跃连接数见上方波形）。"
                )
                .font(PicoTypography.micro)
                .foregroundStyle(theme.labelSecondary.color)
                Spacer()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 8).fill(theme.statusWarnSoft.color))
        }

        if let fb = connectionsStore.disconnectFeedback {
            HStack(spacing: 8) {
                Image(systemName: fb.isStale || fb.errorMessage != nil ? "exclamationmark.triangle" : "checkmark.circle")
                    .foregroundStyle(fb.isStale || fb.errorMessage != nil ? theme.statusWarn.color : theme.statusOk.color)
                if fb.isStale {
                    Text(isEn ? "Core state changed; connections refreshed. Please re-select before disconnecting." : "核心代次已变更，已刷新连接列表，请重新选择后再断开。")
                        .font(PicoTypography.micro)
                } else if let err = fb.errorMessage {
                    Text(model.privacyMode ? (isEn ? "Disconnect failed." : "断开连接失败。") : err)
                        .font(PicoTypography.micro)
                } else {
                    Text(
                        isEn
                            ? "Disconnected \(fb.closedCount) of \(fb.requestedCount) requested connections."
                            : "已请求断开 \(fb.requestedCount) 条连接，成功 \(fb.closedCount) 条。"
                    )
                    .font(PicoTypography.micro)
                }
                Spacer()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 8).fill(theme.surfaceCard.color))
        }
    }

    // MARK: - 1:1 5-Column Two-Line Layout (`3-connections.png`)

    private func makeColumns(isEn: Bool) -> [NativeTableColumn<ConnectionTableRow>] {
        let priv = model.privacyMode
        let lang = model.language
        let redactor = PrivacyRedactor.shared
        let isActive = connectionsStore.isActiveTab

        var columns: [NativeTableColumn<ConnectionTableRow>] = [
            NativeTableColumn(
                id: "app",
                title: isEn ? "App / Process" : "应用 / 进程",
                minWidth: 122,
                defaultWidth: 198,
                value: { row in
                    redactor.maskAppName(row.item.appName, stableKey: row.item.rawProcess, language: lang, active: priv)
                },
                subtitle: { row in
                    let proto = row.item.protocolName.uppercased()
                    let proc = redactor.maskProcessName(row.item.rawProcess, stableKey: row.item.rawProcess, language: lang, active: priv)
                    if !proc.isEmpty && proc.lowercased() != row.item.appName.lowercased() {
                        return "\(proto) · \(proc)"
                    }
                    return proto
                },
                iconCacheKey: { $0.item.iconCache }
            ),
            NativeTableColumn(
                id: "target",
                title: isEn ? "Target & Matched Rule" : "目标与命中规则",
                minWidth: 145,
                defaultWidth: 268,
                isCodeFont: true,
                value: { row in
                    redactor.maskDomain(row.item.target, active: priv)
                },
                subtitle: { row in
                    redactor.maskRule(row.item.rule, language: lang, active: priv)
                },
                toolTip: { row in
                    redactor.maskDomain(row.item.target, active: priv)
                }
            ),
            NativeTableColumn(
                id: "exit",
                title: isEn ? "Exit Node" : "出口节点",
                minWidth: 90,
                defaultWidth: 165,
                textColor: { row, pal in
                    row.item.isProxy ? pal.accent.nsColor : pal.labelSecondary.nsColor
                },
                value: { row in
                    redactor.maskProxyNode(row.item.exitNode, language: lang, active: priv)
                },
                pillBackground: { row, pal in
                    row.item.isProxy ? pal.accentSoft.nsColor : pal.surfaceControl.nsColor
                },
                toolTip: { row in
                    redactor.maskProxyNode(row.item.chain.isEmpty ? row.item.exitNode : row.item.chain, language: lang, active: priv)
                }
            ),
            NativeTableColumn(
                id: "rate",
                title: isActive ? (isEn ? "Live Rate" : "实时速率") : (isEn ? "Duration" : "持续时长"),
                minWidth: 88,
                defaultWidth: 110,
                alignment: .right,
                sortKey: "rate",
                monospacedDigits: true,
                textColor: { _, pal in isActive ? pal.metricDown.nsColor : pal.labelSecondary.nsColor },
                value: { row in
                    if isActive {
                        return "↓ \(TrafficFormatters.formatRate(row.item.downRate))"
                    }
                    let dur = max(0, (row.item.closedTs ?? row.item.startTs) - row.item.startTs)
                    return TrafficFormatters.formatDuration(UInt64(dur))
                },
                subtitle: { row in
                    isActive ? "↑ \(TrafficFormatters.formatRate(row.item.upRate))" : nil
                },
                subtitleColor: { _, pal in pal.metricUp.nsColor }
            ),
            NativeTableColumn(
                id: "total",
                title: isEn ? "Transferred" : "累计流量",
                minWidth: 105,
                defaultWidth: 147,
                alignment: .right,
                sortKey: "total",
                monospacedDigits: true,
                value: { row in
                    TrafficFormatters.formatBytes(row.item.downBytes &+ row.item.upBytes)
                },
                subtitle: { row in
                    "↓\(TrafficFormatters.formatCompactBytes(row.item.downBytes))  ↑\(TrafficFormatters.formatCompactBytes(row.item.upBytes))"
                },
                subtitleColor: { _, pal in pal.listDown.nsColor }
            ),
        ]
        if isActive {
            columns.append(NativeTableColumn(
                id: "disconnect", title: "", minWidth: 32, defaultWidth: 32, maxWidth: 32,
                value: { _ in isEn ? "Close connection" : "断开连接" },
                button: ("xmark", connectionsStore.canDisconnectNow, { [weak connectionsStore] row in
                    _ = connectionsStore?.requestSingleDisconnect(row: row)
                })
            ))
        }
        return columns
    }

    private func buildContextMenu(for row: ConnectionTableRow, isEn: Bool) -> [NativeTableContextMenuAction<ConnectionTableRow>] {
        var actions: [NativeTableContextMenuAction<ConnectionTableRow>] = [
            NativeTableContextMenuAction(
                id: "inspect-domain",
                title: isEn ? "Inspect Target…" : "查看目标详情…",
                handler: { r in inspectDomain(r.item.target) }
            ),
        ]

        if !model.privacyMode {
            actions.append(
                NativeTableContextMenuAction(
                    id: "copy-rule",
                    title: isEn ? "Copy Clash Rule (DIRECT)" : "复制直连规则 (DIRECT)",
                    handler: { r in
                        let host = stripPort(from: r.item.target)
                        if case .success(let draft) = ClashRuleGenerator.buildDraft(spec: .domain(host), policyTarget: "DIRECT", format: .yaml, privacyMode: false) {
                            let pb = NSPasteboard.general
                            pb.clearContents()
                            pb.setString(draft.previewText, forType: .string)
                        }
                    }
                )
            )
        }

        if connectionsStore.isActiveTab {
            actions.append(
                NativeTableContextMenuAction(
                    id: "disconnect-one",
                    title: isEn ? "Disconnect Connection" : "断开此连接",
                    isDestructive: true,
                    isEnabled: connectionsStore.canDisconnectNow,
                    handler: { r in
                        _ = connectionsStore.requestSingleDisconnect(row: r)
                    }
                )
            )
        }
        return actions
    }

    private func inspectDomain(_ target: String) {
        let host = stripPort(from: target)
        guard !host.isEmpty else { return }
        model.workspaceStore.openInspector(
            EntityInspectorTarget(
                entityType: "domain",
                domain: host,
                sourceRoute: .connections,
                sourceIntent: .rolling(preset: "24h"),
                sourceFilter: HistoryDimensionFilter(scope: .all)
            )
        )
    }

    private func stripPort(from target: String) -> String {
        if target.hasPrefix("[") {
            if let endBracket = target.firstIndex(of: "]") {
                return String(target[target.index(after: target.startIndex)..<endBracket])
            }
            return target
        }
        let parts = target.split(separator: ":")
        if parts.count == 2 {
            return String(parts[0])
        }
        return target
    }
}
