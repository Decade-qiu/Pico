import AppKit
import SwiftUI

/// Exact 1:1 replication of original Pico's Logs page (`7-logs.png`):
/// - Integrated 48pt `PicoUnifiedTopbar`: `Logs` + green `● Live` / gray `● Off` | right `Capture logs` + native blue Toggle switch
/// - Single inline filter bar: flexible `Search logs` input + `[All levels ↕]` + `[⏸ Pause scrolling]` + `[Copy]` + `[🗑 Clear]`
/// - Full-bleed flat `NativeDataTable<LogTableRow>` (`Time | Level | Message`, 32pt rows)
/// - Pinned bottom footer (`36 / 36` + dropped/truncated on left, `Up to 1,000 entries in memory (redacted in Privacy Mode)` on right).
public struct LogsView: View {
    @Environment(\.picoTheme) private var theme

    @ObservedObject var model: PicoAppModel
    let logsStore: LogsStore

    public init(model: PicoAppModel, logsStore: LogsStore) {
        self.model = model
        self.logsStore = logsStore
    }

    public var body: some View {
        let isEn = model.language == "en"
        let s = model.strings

        VStack(spacing: 0) {
            // 1. Pinned 48pt Unified Topbar (`Logs · ● Live` | `Capture logs [toggle]`)
            PicoUnifiedTopbar(
                title: s.t("nav.logs"),
                sidebarCollapsed: model.workspaceStore.isSidebarCollapsed
            ) {
                HStack(spacing: 5) {
                    Circle()
                        .fill(statusColor)
                        .frame(width: 6, height: 6)
                    Text(statusShortLabel(isEn: isEn))
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelSecondary.color)
                }
            } rightContent: {
                HStack(spacing: 8) {
                    Text(isEn ? "Capture logs" : "采集日志")
                        .font(PicoTypography.control)
                        .foregroundStyle(theme.labelPrimary.color)
                    PicoSwitch(
                        isOn: Binding(
                            get: { logsStore.isCapturing },
                            set: { next in
                                logsStore.sendControl(next ? .start : .stop)
                            }
                        ),
                        disabled: logsStore.isControlling
                    )
                }
            }

            // 2. Inline Search & Controls Strip (`7-logs.png`)
            HStack(spacing: 8) {
                HStack(spacing: 7) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 12))
                        .foregroundStyle(theme.labelTertiary.color)
                    TextField(
                        model.privacyMode
                            ? (isEn ? "Search event type / reason…" : "搜索事件类型 / 原因…")
                            : (isEn ? "Search logs" : "搜索日志"),
                        text: Binding(
                            get: { logsStore.search },
                            set: { logsStore.updateSearch($0) }
                        )
                    )
                    .textFieldStyle(.plain)
                    .font(PicoTypography.control)
                    .foregroundStyle(theme.labelPrimary.color)
                    if !logsStore.search.isEmpty {
                        Button {
                            logsStore.updateSearch("", immediate: true)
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
                .frame(maxWidth: .infinity)
                .background(RoundedRectangle(cornerRadius: 8).fill(theme.surfaceControl.color))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.separator.color, lineWidth: 0.5))

                Menu {
                    ForEach(["all", "debug", "info", "warning", "error", "fatal"], id: \.self) { lvl in
                        Button(levelTitle(lvl, isEn: isEn)) {
                            logsStore.setLevelFilter(lvl)
                        }
                    }
                } label: {
                    HStack(spacing: 5) {
                        Text(levelTitle(logsStore.levelFilter, isEn: isEn))
                            .font(PicoTypography.control)
                        Image(systemName: "chevron.up.chevron.down")
                            .font(.system(size: 9.5, weight: .semibold))
                            .opacity(0.7)
                    }
                    .foregroundStyle(theme.labelPrimary.color)
                    .padding(.horizontal, 10)
                    .frame(height: 28)
                    .background(RoundedRectangle(cornerRadius: 8).fill(theme.surfaceControl.color))
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.separator.color, lineWidth: 0.5))
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .fixedSize()

                PicoToolbarPill(
                    active: !logsStore.followTail,
                    action: {
                        if logsStore.followTail {
                            logsStore.pauseFollowTail(topVisibleSeq: logsStore.filteredRows.first?.entry.seq)
                        } else {
                            logsStore.resumeFollowTail()
                        }
                    }
                ) {
                    HStack(spacing: 5) {
                        Image(systemName: logsStore.followTail ? "pause" : "arrow.down.to.line")
                            .font(.system(size: 10.5))
                        Text(logsStore.followTail ? (isEn ? "Pause scrolling" : "暂停跟随") : (isEn ? "Jump to latest" : "回到最新"))
                    }
                }

                PicoToolbarPill(
                    disabled: logsStore.filteredRows.isEmpty,
                    action: {
                        let pb = NSPasteboard.general
                        pb.clearContents()
                        pb.setString(logsStore.formatFilteredLinesForCopy(), forType: .string)
                        logsStore.markCopied(isEn ? "Copied \(logsStore.filteredRows.count) lines." : "已复制 \(logsStore.filteredRows.count) 行。")
                    }
                ) {
                    HStack(spacing: 5) {
                        Image(systemName: "doc.on.doc").font(.system(size: 11))
                        Text(isEn ? "Copy" : "复制")
                    }
                }

                PicoToolbarPill(
                    disabled: logsStore.isControlling || logsStore.allRows.isEmpty,
                    action: { logsStore.sendControl(.clear) }
                ) {
                    HStack(spacing: 5) {
                        Image(systemName: "trash").font(.system(size: 11))
                        Text(isEn ? "Clear" : "清空")
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
            .overlay(alignment: .bottom) {
                Rectangle().fill(theme.separator.color).frame(height: 1)
            }

            statusBanners(isEn: isEn)

            // 3. Full-Bleed Virtualized Log Table (`Time | Level | Message`)
            if logsStore.filteredRows.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "terminal")
                        .font(.system(size: 32, weight: .light))
                        .foregroundStyle(theme.labelTertiary.color)
                    Text(emptyMessage(isEn: isEn))
                        .font(PicoTypography.section)
                        .foregroundStyle(theme.labelPrimary.color)
                    if !logsStore.isCapturing && logsStore.allRows.isEmpty {
                        Text(isEn ? "Toggle Capture logs in the top-right to start streaming runtime logs." : "打开右上角「采集日志」开关即可实时查看内核日志。")
                            .font(PicoTypography.body)
                            .foregroundStyle(theme.labelSecondary.color)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                NativeDataTable(
                    rows: logsStore.filteredRows,
                    columns: makeColumns(isEn: isEn),
                    selectedIds: logsStore.selectedRowIds,
                    sortIntent: nil,
                    rowHeight: 32,
                    allowsMultipleSelection: false,
                    followTail: logsStore.followTail,
                    privacyMode: model.privacyMode,
                    renderVersion: logsStore.filterVersion,
                    expandedRowId: logsStore.expandedRowId,
                    onToggleExpanded: { row in
                        logsStore.expandedRowId = logsStore.expandedRowId == row.id ? nil : row.id
                    },
                    onSelectionChanged: { logsStore.selectedRowIds = $0 },
                    onUserScrolledAwayFromTail: {
                        if logsStore.followTail {
                            logsStore.pauseFollowTail(topVisibleSeq: logsStore.filteredRows.first?.entry.seq)
                        }
                    },
                    contextMenuBuilder: { row, _ in
                        [
                            NativeTableContextMenuAction(
                                id: "copy-line",
                                title: isEn ? "Copy Line" : "复制此行",
                                handler: { r in
                                    let pb = NSPasteboard.general
                                    pb.clearContents()
                                    pb.setString(logsStore.formatLineForCopy(r), forType: .string)
                                    logsStore.markCopied(isEn ? "Copied 1 line." : "已复制 1 行。")
                                }
                            ),
                        ]
                    }
                )
            }

            // 4. Pinned Bottom Footer (`36 / 36` | `Up to 1,000 entries in memory (redacted in Privacy Mode)`)
            HStack(spacing: 14) {
                Text("\(logsStore.filteredRows.count) / \(logsStore.allRows.count)")
                    .font(PicoTypography.controlMonoDigits)
                    .foregroundStyle(theme.labelSecondary.color)

                if logsStore.droppedCount > 0 {
                    Text(isEn ? "Dropped: \(logsStore.droppedCount)" : "已淘汰：\(logsStore.droppedCount)")
                        .font(PicoTypography.microMonoDigits)
                        .foregroundStyle(theme.statusWarn.color)
                }
                if logsStore.truncatedCount > 0 {
                    Text(isEn ? "Truncated: \(logsStore.truncatedCount)" : "已截断：\(logsStore.truncatedCount)")
                        .font(PicoTypography.microMonoDigits)
                        .foregroundStyle(theme.statusWarn.color)
                }
                if let fb = logsStore.copyFeedback {
                    Text(fb)
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.accent.color)
                }

                Spacer()

                Text(isEn ? "Up to 1,000 entries in memory (redacted in Privacy Mode)" : "内存中最多保留 1,000 条记录（隐私模式下自动脱敏）")
                    .font(PicoTypography.control)
                    .foregroundStyle(theme.labelSecondary.color)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 8)
            .background(theme.surfaceCanvas.color)
            .overlay(alignment: .top) {
                Rectangle().fill(theme.separator.color).frame(height: 1)
            }
        }
        .background(theme.surfaceCanvas.color)
    }

    // MARK: - Banners & Expanded Row

    @ViewBuilder
    private func statusBanners(isEn: Bool) -> some View {
        if logsStore.anchorEvictedNotice {
            HStack(spacing: 8) {
                Image(systemName: "clock.arrow.circlepath").foregroundStyle(theme.statusWarn.color)
                Text(isEn ? "Earlier anchor lines were evicted by the 1,000-line / 512 KiB ring limit." : "暂停锚点已被 1,000 行 / 512 KiB 环形缓冲淘汰，已移至最早可用行。")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelPrimary.color)
                Spacer()
                Button(isEn ? "Jump to latest" : "回到最新") { logsStore.resumeFollowTail() }
                    .buttonStyle(.plain)
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.accent.color)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 7)
            .background(theme.statusWarnSoft.color)
        }

        if let err = logsStore.error {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(theme.statusDanger.color)
                Text(model.privacyMode ? (isEn ? "Log stream read failed." : "日志读取失败。") : err)
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelPrimary.color)
                Spacer()
                Button(isEn ? "Retry" : "重试") { _ = logsStore.retry() }
                    .buttonStyle(.plain)
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.accent.color)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 7)
            .background(theme.statusDangerSoft.color)
        }
    }

    // MARK: - Columns & Helpers (`7-logs.png`)

    private func makeColumns(isEn: Bool) -> [NativeTableColumn<LogTableRow>] {
        let priv = model.privacyMode
        return [
            NativeTableColumn(
                id: "time",
                title: isEn ? "Time" : "时间",
                minWidth: 100,
                defaultWidth: 116,
                isCodeFont: true,
                textColor: { _, pal in pal.labelSecondary.nsColor },
                value: { TrafficFormatters.formatLogTimestampMs($0.entry.time) }
            ),
            NativeTableColumn(
                id: "level",
                title: isEn ? "Level" : "级别",
                minWidth: 68,
                defaultWidth: 92,
                textColor: { row, pal in
                    switch row.entry.level.lowercased() {
                    case "error", "fatal": return pal.statusDanger.nsColor
                    case "warning": return pal.statusWarn.nsColor
                    case "info": return pal.accent.nsColor
                    default: return pal.labelSecondary.nsColor
                    }
                },
                value: { levelTitle($0.entry.level, isEn: isEn) }
            ),
            NativeTableColumn(
                id: "message",
                title: isEn ? "Message" : "日志内容",
                minWidth: 360,
                defaultWidth: 720,
                isCodeFont: true,
                value: { LogsStore.visibleMessage(for: $0.entry, privacyMode: priv) },
                toolTip: { LogsStore.visibleMessage(for: $0.entry, privacyMode: priv) }
            ),
        ]
    }

    private func levelTitle(_ raw: String, isEn: Bool) -> String {
        switch raw.lowercased() {
        case "all": return isEn ? "All levels" : "全部级别"
        case "debug": return "Debug"
        case "info": return "Info"
        case "warning": return "Warn"
        case "error": return "Error"
        case "fatal": return "Fatal"
        default: return raw.capitalized
        }
    }

    private var statusColor: Color {
        switch logsStore.status {
        case .live: return theme.statusOk.color
        case .waiting, .connecting, .retrying: return theme.statusWarn.color
        case .off, .unknown: return theme.labelTertiary.color
        }
    }

    private func statusShortLabel(isEn: Bool) -> String {
        switch logsStore.status {
        case .live: return isEn ? "Live" : "实时"
        case .waiting: return isEn ? "Waiting" : "等待中"
        case .connecting: return isEn ? "Connecting" : "连接中"
        case .retrying: return isEn ? "Retrying" : "重试中"
        case .off, .unknown: return isEn ? "Off" : "已关闭"
        }
    }

    private func emptyMessage(isEn: Bool) -> String {
        if !logsStore.isCapturing {
            return isEn ? "Log capture is off" : "日志采集已关闭"
        }
        if !logsStore.allRows.isEmpty {
            return isEn ? "No matching log entries" : "无匹配日志记录"
        }
        return isEn ? "Waiting for log entries…" : "正在等待日志输出…"
    }
}
