import AppKit
import Foundation
import SwiftUI

// MARK: - Column & Context Menu Models

public struct NativeTableColumn<Row: Identifiable & Equatable>: Identifiable {
    public let id: String
    public let title: String
    public let minWidth: CGFloat
    public let defaultWidth: CGFloat
    public let maxWidth: CGFloat?
    public let alignment: NSTextAlignment
    public let sortKey: String?
    public let monospacedDigits: Bool
    public let isCodeFont: Bool
    public let textColor: ((Row, PicoThemePalette) -> NSColor)?
    public let value: (Row) -> String
    public let subtitle: ((Row) -> String?)?
    public let subtitleColor: ((Row, PicoThemePalette) -> NSColor)?
    public let pillBackground: ((Row, PicoThemePalette) -> NSColor?)?
    public let toolTip: ((Row) -> String?)?
    public let iconCacheKey: ((Row) -> String?)?
    public let accessibilityLabel: ((Row) -> String)?
    public let button: (symbol: String, enabled: Bool, perform: @MainActor (Row) -> Void)?

    public init(
        id: String,
        title: String,
        minWidth: CGFloat = 60,
        defaultWidth: CGFloat = 120,
        maxWidth: CGFloat? = nil,
        alignment: NSTextAlignment = .left,
        sortKey: String? = nil,
        monospacedDigits: Bool = false,
        isCodeFont: Bool = false,
        textColor: ((Row, PicoThemePalette) -> NSColor)? = nil,
        value: @escaping (Row) -> String,
        subtitle: ((Row) -> String?)? = nil,
        subtitleColor: ((Row, PicoThemePalette) -> NSColor)? = nil,
        pillBackground: ((Row, PicoThemePalette) -> NSColor?)? = nil,
        toolTip: ((Row) -> String?)? = nil,
        iconCacheKey: ((Row) -> String?)? = nil,
        accessibilityLabel: ((Row) -> String)? = nil,
        button: (symbol: String, enabled: Bool, perform: @MainActor (Row) -> Void)? = nil
    ) {
        self.id = id
        self.title = title
        self.minWidth = minWidth
        self.defaultWidth = defaultWidth
        self.maxWidth = maxWidth
        self.alignment = alignment
        self.sortKey = sortKey
        self.monospacedDigits = monospacedDigits
        self.isCodeFont = isCodeFont
        self.textColor = textColor
        self.value = value
        self.subtitle = subtitle
        self.subtitleColor = subtitleColor
        self.pillBackground = pillBackground
        self.toolTip = toolTip
        self.iconCacheKey = iconCacheKey
        self.accessibilityLabel = accessibilityLabel
        self.button = button
    }
}

public struct NativeTableSortIntent: Sendable, Equatable {
    public let key: String
    public let descending: Bool

    public init(key: String, descending: Bool) {
        self.key = key
        self.descending = descending
    }
}

public struct NativeTableContextMenuAction<Row: Identifiable>: Identifiable {
    public let id: String
    public let title: String
    public let isDestructive: Bool
    public let isEnabled: Bool
    public let handler: @MainActor (Row) -> Void

    public init(
        id: String,
        title: String,
        isDestructive: Bool = false,
        isEnabled: Bool = true,
        handler: @escaping @MainActor (Row) -> Void
    ) {
        self.id = id
        self.title = title
        self.isDestructive = isDestructive
        self.isEnabled = isEnabled
        self.handler = handler
    }
}

// MARK: - Reusable Cell View with Async Icon Cancellation

@MainActor
final class PicoNativeTableCellView: NSTableCellView {
    private let labelField: NSTextField
    private let subtitleField: NSTextField
    private let textStack: NSStackView
    private let pillBackdrop: NSView
    private let iconImageView: NSImageView
    private var iconTask: Task<Void, Never>?
    private var activeRowIdentity: String = ""
    private var iconLeadingConstraint: NSLayoutConstraint?
    private var stackLeadingWithIcon: NSLayoutConstraint?
    private var stackLeadingNoIcon: NSLayoutConstraint?
    private var stackLeadingPill: NSLayoutConstraint?
    private var labelFullWidthConstraint: NSLayoutConstraint?

    override init(frame frameRect: NSRect) {
        self.labelField = NSTextField(labelWithString: "")
        self.subtitleField = NSTextField(labelWithString: "")
        self.textStack = NSStackView()
        self.pillBackdrop = NSView()
        self.iconImageView = NSImageView()
        super.init(frame: frameRect)

        labelField.translatesAutoresizingMaskIntoConstraints = false
        labelField.lineBreakMode = .byTruncatingMiddle
        labelField.maximumNumberOfLines = 1
        labelField.cell?.truncatesLastVisibleLine = true

        subtitleField.translatesAutoresizingMaskIntoConstraints = false
        subtitleField.lineBreakMode = .byTruncatingTail
        subtitleField.maximumNumberOfLines = 1
        subtitleField.cell?.truncatesLastVisibleLine = true
        subtitleField.isHidden = true

        textStack.translatesAutoresizingMaskIntoConstraints = false
        textStack.orientation = .vertical
        textStack.spacing = 2
        textStack.alignment = .leading
        textStack.addArrangedSubview(labelField)
        textStack.addArrangedSubview(subtitleField)

        pillBackdrop.translatesAutoresizingMaskIntoConstraints = false
        pillBackdrop.wantsLayer = true
        pillBackdrop.layer?.cornerRadius = 5
        pillBackdrop.isHidden = true

        iconImageView.translatesAutoresizingMaskIntoConstraints = false
        iconImageView.imageScaling = .scaleProportionallyDown
        iconImageView.wantsLayer = true
        iconImageView.layer?.cornerRadius = 5
        iconImageView.layer?.masksToBounds = true
        iconImageView.isHidden = true

        addSubview(pillBackdrop)
        addSubview(iconImageView)
        addSubview(textStack)
        self.textField = labelField
        self.imageView = iconImageView

        let lIcon = iconImageView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8)
        let lWithIcon = textStack.leadingAnchor.constraint(equalTo: iconImageView.trailingAnchor, constant: 8)
        let lNoIcon = textStack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8)
        let lPill = textStack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14)
        let labelFullW = labelField.widthAnchor.constraint(equalTo: textStack.widthAnchor)
        self.iconLeadingConstraint = lIcon
        self.stackLeadingWithIcon = lWithIcon
        self.stackLeadingNoIcon = lNoIcon
        self.stackLeadingPill = lPill
        self.labelFullWidthConstraint = labelFullW

        NSLayoutConstraint.activate([
            lIcon,
            iconImageView.centerYAnchor.constraint(equalTo: centerYAnchor),
            iconImageView.widthAnchor.constraint(equalToConstant: 22),
            iconImageView.heightAnchor.constraint(equalToConstant: 22),
            lNoIcon,
            textStack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
            textStack.centerYAnchor.constraint(equalTo: centerYAnchor),
            labelFullW,
            labelField.widthAnchor.constraint(lessThanOrEqualTo: textStack.widthAnchor),
            subtitleField.widthAnchor.constraint(equalTo: textStack.widthAnchor),
            pillBackdrop.leadingAnchor.constraint(equalTo: labelField.leadingAnchor, constant: -7),
            pillBackdrop.trailingAnchor.constraint(equalTo: labelField.trailingAnchor, constant: 7),
            pillBackdrop.centerYAnchor.constraint(equalTo: labelField.centerYAnchor),
            pillBackdrop.heightAnchor.constraint(equalToConstant: 22),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        cancelIconTask()
        iconImageView.image = nil
        iconImageView.isHidden = true
        subtitleField.stringValue = ""
        subtitleField.isHidden = true
        pillBackdrop.isHidden = true
        activeRowIdentity = ""
    }

    func cancelIconTask() {
        iconTask?.cancel()
        iconTask = nil
    }

    func configure(
        rowIdentity: String,
        text: String,
        subtitle: String?,
        subtitleColor: NSColor?,
        pillBg: NSColor?,
        font: NSFont,
        color: NSColor,
        alignment: NSTextAlignment,
        toolTip: String?,
        accessibilityLabel: String?,
        hasIconColumn: Bool,
        iconCacheKey: String?,
        iconLoader: AppIconLoader?,
        iconsDirectory: URL?,
        privacyMode: Bool
    ) {
        cancelIconTask()
        activeRowIdentity = rowIdentity

        labelField.stringValue = text
        labelField.font = font
        labelField.textColor = color
        labelField.alignment = alignment

        if let sub = subtitle, !sub.isEmpty {
            subtitleField.stringValue = sub
            subtitleField.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
            subtitleField.textColor = subtitleColor ?? NSColor.secondaryLabelColor
            subtitleField.alignment = alignment
            subtitleField.isHidden = false
        } else {
            subtitleField.stringValue = ""
            subtitleField.isHidden = true
        }

        if let bg = pillBg {
            pillBackdrop.isHidden = false
            pillBackdrop.layer?.backgroundColor = bg.cgColor
            labelFullWidthConstraint?.isActive = false
            labelField.setContentHuggingPriority(.required, for: .horizontal)
        } else {
            pillBackdrop.isHidden = true
            labelFullWidthConstraint?.isActive = true
            labelField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        }

        self.toolTip = toolTip
        setAccessibilityLabel(accessibilityLabel ?? text)

        if hasIconColumn {
            iconImageView.isHidden = false
            stackLeadingNoIcon?.isActive = false
            stackLeadingPill?.isActive = false
            stackLeadingWithIcon?.isActive = true
            let placeholder = NSImage(systemSymbolName: privacyMode ? "eye.slash" : "app.fill", accessibilityDescription: nil)
            if let loader = iconLoader, let dir = iconsDirectory, let key = iconCacheKey, !privacyMode {
                if let cached = loader.cachedIcon(cacheKey: key, privacyMode: false) {
                    iconImageView.image = cached
                } else {
                    iconImageView.image = placeholder
                    let expectedEpoch = loader.cacheEpoch
                    let expectedPrivacyGen = loader.privacyGeneration
                    let expectedRowId = rowIdentity
                    iconTask = Task { @MainActor [weak self] in
                        let img = await loader.loadIcon(cacheKey: key, iconsDirectory: dir, privacyMode: false)
                        guard !Task.isCancelled,
                              let self,
                              self.activeRowIdentity == expectedRowId,
                              loader.cacheEpoch == expectedEpoch,
                              loader.privacyGeneration == expectedPrivacyGen
                        else {
                            return
                        }
                        if let img {
                            self.iconImageView.image = img
                        }
                    }
                }
            } else {
                iconImageView.image = placeholder
            }
        } else {
            iconImageView.isHidden = true
            iconImageView.image = nil
            stackLeadingWithIcon?.isActive = false
            if pillBg != nil {
                stackLeadingNoIcon?.isActive = false
                stackLeadingPill?.isActive = true
            } else {
                stackLeadingPill?.isActive = false
                stackLeadingNoIcon?.isActive = true
            }
        }
    }
}

// MARK: - NSTableView Subclass Capturing Hit-Row Identity for Context Menus

final class PicoTableHeaderCell: NSTableHeaderCell {
    var foreground = NSColor.secondaryLabelColor
    var fill = NSColor.windowBackgroundColor

    override func draw(withFrame frame: NSRect, in controlView: NSView) {
        fill.setFill()
        frame.fill()
        let style = NSMutableParagraphStyle()
        style.alignment = alignment
        style.lineBreakMode = .byTruncatingTail
        let title = NSAttributedString(string: stringValue, attributes: [
            .font: PicoTypography.nsBodyMedium, .foregroundColor: foreground, .paragraphStyle: style,
        ])
        var rect = frame.insetBy(dx: 9, dy: 0)
        rect.size.height = ceil(title.size().height)
        rect.origin.y = floor(frame.midY - rect.height / 2)
        title.draw(in: rect)
    }
}

final class PicoTableActionButton: NSButton {
    var invoke: (() -> Void)?
    @objc func handlePress() { invoke?() }
}

final class PicoWrappingCell: NSTableCellView {
    private let label = NSTextField(wrappingLabelWithString: "")
    private let indicator = NSImageView()
    private var expanded = false
    static let insets: CGFloat = 44

    override init(frame: NSRect) {
        super.init(frame: frame)
        label.font = PicoTypography.nsCode
        label.cell?.usesSingleLineMode = false
        addSubview(label)
        addSubview(indicator)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    static func overflows(_ message: String, width: CGFloat) -> Bool {
        message.contains("\n") || (message as NSString).size(withAttributes: [.font: PicoTypography.nsCode]).width > width - insets
    }

    func configure(message: String, color: NSColor, expanded: Bool) {
        self.expanded = expanded
        label.stringValue = message
        label.textColor = color
        label.maximumNumberOfLines = expanded ? 0 : 1
        label.lineBreakMode = expanded ? .byCharWrapping : .byTruncatingTail
        indicator.image = NSImage(systemSymbolName: expanded ? "chevron.down" : "chevron.right", accessibilityDescription: nil)
        indicator.contentTintColor = .secondaryLabelColor
        setAccessibilityLabel(message)
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let overflow = expanded || Self.overflows(label.stringValue, width: bounds.width)
        indicator.isHidden = !overflow
        indicator.frame = NSRect(x: bounds.maxX - 25, y: bounds.midY - 6, width: 12, height: 12)
        label.frame = NSRect(x: 8, y: expanded ? 6 : bounds.midY - 8,
                             width: max(1, bounds.width - Self.insets), height: expanded ? bounds.height - 12 : 17)
    }
}

final class PicoContextMenuTableView: NSTableView {
    override func drawGrid(inClipRect clipRect: NSRect) {
        guard numberOfRows > 0 else { return }
        let content = NSRect(x: 0, y: 0, width: bounds.width, height: rect(ofRow: numberOfRows - 1).maxY)
        if content.intersects(clipRect) { super.drawGrid(inClipRect: content.intersection(clipRect)) }
    }

    var onPrepareContextMenu: ((Int, NSMenu) -> Void)?

    override func menu(for event: NSEvent) -> NSMenu? {
        let pt = convert(event.locationInWindow, from: nil)
        let clickedRow = row(at: pt)
        guard clickedRow >= 0 else { return nil }
        let menu = NSMenu()
        menu.autoenablesItems = false
        onPrepareContextMenu?(clickedRow, menu)
        return menu.items.isEmpty ? nil : menu
    }
}

// MARK: - AppKit Table Controller (Directly Testable in Offscreen XCTest & Used by SwiftUI)

@MainActor
public final class NativeTableController<Row: Identifiable & Equatable>: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    public let scrollView: NSScrollView
    public let tableView: NSTableView

    public private(set) var rows: [Row] = []
    public private(set) var columns: [NativeTableColumn<Row>] = []
    public private(set) var selectedIds: Set<Row.ID> = []
    public private(set) var duplicateIdDropsCount: Int = 0
    public private(set) var fullReloadCount: Int = 0
    public private(set) var incrementalUpdateCount: Int = 0
    public private(set) var lastContextMenuRowId: Row.ID?

    public var theme: PicoThemePalette = PicoThemePalette.resolve()
    public var privacyMode: Bool = false
    public var followTail: Bool = false
    public var allowsMultipleSelection: Bool = true {
        didSet { tableView.allowsMultipleSelection = allowsMultipleSelection }
    }
    public var sortIntent: NativeTableSortIntent?
    public var iconLoader: AppIconLoader?
    public var iconsDirectory: URL?

    public var onSelectionChanged: ((Set<Row.ID>) -> Void)?
    public var onDoubleClickRow: ((Row) -> Void)?
    public var onSortChanged: ((NativeTableSortIntent) -> Void)?
    public var onUserScrolledAwayFromTail: (() -> Void)?
    public var contextMenuBuilder: ((Row, Set<Row.ID>) -> [NativeTableContextMenuAction<Row>])?

    private var columnMap: [String: NativeTableColumn<Row>] = [:]
    private var userResizedWidths: [String: CGFloat] = [:]
    private var isProgrammaticSelection = false
    private var isApplyingUpdate = false
    private var isSyncingColumns = false
    private var expandedRowId: Row.ID?
    var onToggleExpanded: ((Row) -> Void)?

    func updateExpandedRow(_ id: Row.ID?, force: Bool = false) {
        guard id != expandedRowId || (force && id != nil) else { return }
        let previous = expandedRowId
        expandedRowId = id
        let dirty = IndexSet(rows.indices.filter { rows[$0].id == id || rows[$0].id == previous })
        guard !dirty.isEmpty else { return }
        tableView.noteHeightOfRows(withIndexesChanged: dirty)
        tableView.reloadData(forRowIndexes: dirty, columnIndexes: IndexSet(integersIn: 0..<tableView.numberOfColumns))
    }

    private var activeMenuActions: [Int: (Row.ID, @MainActor (Row) -> Void)] = [:]
    private var hasLoadedOnce = false

    public init(rowHeight: CGFloat = 26, allowsMultipleSelection: Bool = true) {
        let sv = NSScrollView()
        sv.hasVerticalScroller = true
        sv.hasHorizontalScroller = true
        sv.autohidesScrollers = true
        sv.drawsBackground = false

        let tv = PicoContextMenuTableView()
        tv.rowHeight = rowHeight
        tv.usesAlternatingRowBackgroundColors = false
        tv.backgroundColor = .clear
        tv.gridStyleMask = [.solidHorizontalGridLineMask]
        tv.allowsColumnReordering = false
        tv.allowsColumnResizing = true
        tv.allowsMultipleSelection = allowsMultipleSelection
        tv.allowsEmptySelection = true
        tv.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        tv.style = .plain
        tv.intercellSpacing = .zero
        tv.autoresizingMask = [.width]

        sv.documentView = tv
        self.scrollView = sv
        self.tableView = tv
        self.allowsMultipleSelection = allowsMultipleSelection

        super.init()

        tv.dataSource = self
        tv.delegate = self
        tv.target = self
        tv.action = #selector(handleClick(_:))
        tv.doubleAction = #selector(handleDoubleClick(_:))
        tv.onPrepareContextMenu = { [weak self] rowIdx, menu in
            self?.populateContextMenu(forRowIndex: rowIdx, menu: menu)
        }

        sv.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleClipBoundsNotification(_:)),
            name: NSView.boundsDidChangeNotification,
            object: sv.contentView
        )
    }

    @objc private func handleClipBoundsNotification(_ notification: Notification) {
        handleScrollBoundsChanged()
    }

    public func teardown() {
        NotificationCenter.default.removeObserver(self)
        tableView.enumerateAvailableRowViews { rowView, _ in
            for col in 0..<rowView.numberOfColumns {
                if let cell = rowView.view(atColumn: col) as? PicoNativeTableCellView {
                    cell.cancelIconTask()
                }
            }
        }
        if let ctxTv = tableView as? PicoContextMenuTableView {
            ctxTv.onPrepareContextMenu = nil
        }
        tableView.dataSource = nil
        tableView.delegate = nil
        tableView.target = nil
        activeMenuActions.removeAll()
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    // MARK: - Column Configuration (Preserving User-Resized Widths Across Refreshes & Language Switches)

    public func applyColumns(_ newColumns: [NativeTableColumn<Row>], sortIntent: NativeTableSortIntent?) {
        self.sortIntent = sortIntent
        self.columnMap = Dictionary(uniqueKeysWithValues: newColumns.map { ($0.id, $0) })

        let oldIds = columns.map(\.id)
        let newIds = newColumns.map(\.id)
        self.columns = newColumns

        isSyncingColumns = true
        defer { isSyncingColumns = false }

        if oldIds != newIds {
            tableView.columnAutoresizingStyle = newColumns.contains { $0.button != nil }
                ? .uniformColumnAutoresizingStyle : .lastColumnOnlyAutoresizingStyle
            for col in tableView.tableColumns {
                tableView.removeTableColumn(col)
            }
            for colDef in newColumns {
                let tc = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(colDef.id))
                tc.headerCell = PicoTableHeaderCell(textCell: colDef.title)
                if colDef.button != nil { tc.resizingMask = [] }
                tc.minWidth = colDef.minWidth
                if let maxW = colDef.maxWidth { tc.maxWidth = maxW }
                tc.width = userResizedWidths[colDef.id] ?? colDef.defaultWidth
                tc.headerCell.alignment = colDef.alignment
                if let sortKey = colDef.sortKey {
                    tc.sortDescriptorPrototype = NSSortDescriptor(key: sortKey, ascending: false)
                }
                tableView.addTableColumn(tc)
            }
        } else {
            // Same column structure (e.g. language switch): update titles & sort indicators WITHOUT resetting widths!
            for colDef in newColumns {
                if let tc = tableView.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier(colDef.id)) {
                    if tc.title != colDef.title {
                        tc.title = colDef.title
                    }
                    if let sortKey = colDef.sortKey {
                        tc.sortDescriptorPrototype = NSSortDescriptor(key: sortKey, ascending: false)
                    } else {
                        tc.sortDescriptorPrototype = nil
                    }
                }
            }
        }

        for tc in tableView.tableColumns {
            guard let header = tc.headerCell as? PicoTableHeaderCell else { continue }
            header.foreground = theme.labelSecondary.nsColor
            header.fill = theme.surfaceCard.nsColor
        }
        tableView.headerView?.needsDisplay = true

        // Sync sort indicator
        for tc in tableView.tableColumns {
            if let colDef = columnMap[tc.identifier.rawValue],
               let sk = colDef.sortKey,
               let activeSort = sortIntent,
               activeSort.key == sk {
                let img = NSImage(
                    systemSymbolName: activeSort.descending ? "chevron.down" : "chevron.up",
                    accessibilityDescription: nil
                )
                tableView.setIndicatorImage(img, in: tc)
            } else {
                tableView.setIndicatorImage(nil, in: tc)
            }
        }
    }

    // MARK: - Controlled Deduplication & Incremental Diff Update

    public func applyRows(
        _ incoming: [Row],
        externalSelection: Set<Row.ID>? = nil,
        forceReloadVisible: Bool = false
    ) {
        // 1. Controlled deduplication of duplicate IDs (never crashes NSTableView, no raw text diagnostics)
        var seen = Set<Row.ID>()
        seen.reserveCapacity(incoming.count)
        var deduplicated: [Row] = []
        deduplicated.reserveCapacity(incoming.count)
        for item in incoming {
            if seen.insert(item.id).inserted {
                deduplicated.append(item)
            } else {
                duplicateIdDropsCount += 1
            }
        }

        // Capture selection & scroll anchor BEFORE mutating
        let preservedSelection = externalSelection ?? captureSelectedRowIds()
        let scrollAnchor = captureScrollAnchor()

        isApplyingUpdate = true
        defer { isApplyingUpdate = false }

        if !hasLoadedOnce || rows.isEmpty || deduplicated.isEmpty {
            rows = deduplicated
            hasLoadedOnce = true
            fullReloadCount += 1
            tableView.reloadData()
            restoreSelection(preservedSelection)
            if followTail && !rows.isEmpty {
                scrollToTail()
            } else if let anchor = scrollAnchor {
                restoreScrollAnchor(anchor)
            }
            return
        }

        let oldRows = rows
        let oldIndexById = Dictionary(uniqueKeysWithValues: oldRows.enumerated().map { ($0.element.id, $0.offset) })
        let newIndexById = Dictionary(uniqueKeysWithValues: deduplicated.enumerated().map { ($0.element.id, $0.offset) })

        // Compute removals & insertions
        var removedOldIndices = IndexSet()
        for (idx, row) in oldRows.enumerated() where newIndexById[row.id] == nil {
            removedOldIndices.insert(idx)
        }
        var insertedNewIndices = IndexSet()
        for (idx, row) in deduplicated.enumerated() where oldIndexById[row.id] == nil {
            insertedNewIndices.insert(idx)
        }

        // Build surviving sequence after removals to determine if relative order changed
        var survivingOldIds: [Row.ID] = []
        survivingOldIds.reserveCapacity(oldRows.count - removedOldIndices.count)
        for (idx, row) in oldRows.enumerated() where !removedOldIndices.contains(idx) {
            survivingOldIds.append(row.id)
        }
        let survivingNewIds = deduplicated.compactMap { oldIndexById[$0.id] != nil ? $0.id : nil }
        let orderChanged = survivingOldIds != survivingNewIds

        // Commit data source model
        rows = deduplicated
        incrementalUpdateCount += 1

        if !removedOldIndices.isEmpty || !insertedNewIndices.isEmpty || orderChanged {
            tableView.beginUpdates()
            if !removedOldIndices.isEmpty {
                tableView.removeRows(at: removedOldIndices, withAnimation: [])
            }

            if orderChanged {
                // Reorder surviving rows in-place using deterministic moves
                var working = survivingOldIds
                var posById = Dictionary(uniqueKeysWithValues: working.enumerated().map { ($0.element, $0.offset) })
                for (targetIdx, id) in survivingNewIds.enumerated() {
                    if let curIdx = posById[id], curIdx != targetIdx {
                        tableView.moveRow(at: curIdx, to: targetIdx)
                        working.remove(at: curIdx)
                        working.insert(id, at: targetIdx)
                        let lo = min(curIdx, targetIdx)
                        let hi = max(curIdx, targetIdx)
                        for p in lo...hi {
                            posById[working[p]] = p
                        }
                    }
                }
            }

            if !insertedNewIndices.isEmpty {
                tableView.insertRows(at: insertedNewIndices, withAnimation: [])
            }
            tableView.endUpdates()
        }

        // Refresh ONLY visible rows whose content changed (or all visible on theme/privacy/language switch)
        let visibleRange = tableView.rows(in: tableView.visibleRect)
        let startVis = max(0, visibleRange.location)
        let endVis = min(rows.count, visibleRange.location + visibleRange.length)
        var dirtyVisible = IndexSet()
        if startVis < endVis {
            for newIdx in startVis..<endVis {
                if forceReloadVisible {
                    dirtyVisible.insert(newIdx)
                } else {
                    let row = rows[newIdx]
                    if let oldIdx = oldIndexById[row.id], oldRows[oldIdx] != row {
                        dirtyVisible.insert(newIdx)
                    }
                }
            }
        }
        if !dirtyVisible.isEmpty {
            let allCols = IndexSet(integersIn: 0..<max(1, tableView.numberOfColumns))
            tableView.reloadData(forRowIndexes: dirtyVisible, columnIndexes: allCols)
        }

        // Restore selection strictly by surviving Row.IDs
        restoreSelection(preservedSelection)

        // Restore scroll anchor or follow tail
        if followTail && !rows.isEmpty {
            scrollToTail()
        } else if let anchor = scrollAnchor {
            restoreScrollAnchor(anchor)
        }
    }

    // MARK: - Selection & Scroll Anchoring

    public func currentTopVisibleRowId() -> Row.ID? {
        let vis = tableView.rows(in: tableView.visibleRect)
        guard vis.length > 0, rows.indices.contains(vis.location) else { return nil }
        return rows[vis.location].id
    }

    public func scrollToRow(id: Row.ID, intraRowOffsetY: CGFloat = 0) {
        guard let idx = rows.firstIndex(where: { $0.id == id }) else { return }
        let rowRect = tableView.rect(ofRow: idx)
        let targetY = max(0, rowRect.minY + intraRowOffsetY)
        scrollView.contentView.scroll(to: NSPoint(x: scrollView.contentView.bounds.minX, y: targetY))
        scrollView.reflectScrolledClipView(scrollView.contentView)
    }

    public func scrollToTail() {
        guard !rows.isEmpty else { return }
        tableView.scrollRowToVisible(rows.count - 1)
    }

    public func setSelection(ids: Set<Row.ID>) {
        restoreSelection(ids)
    }

    private struct ScrollAnchor {
        let candidateIds: [Row.ID] // top visible row followed by subsequent visible rows for nearest-survivor fallback
        let intraRowOffsetY: CGFloat
    }

    private func captureScrollAnchor() -> ScrollAnchor? {
        guard !rows.isEmpty else { return nil }
        let visRect = tableView.visibleRect
        let visRange = tableView.rows(in: visRect)
        guard visRange.length > 0, rows.indices.contains(visRange.location) else { return nil }
        let topIdx = visRange.location
        let topRowRect = tableView.rect(ofRow: topIdx)
        let offsetY = visRect.minY - topRowRect.minY
        let endIdx = min(rows.count, topIdx + max(visRange.length, 8))
        let candidates = (topIdx..<endIdx).map { rows[$0].id }
        return ScrollAnchor(candidateIds: candidates, intraRowOffsetY: offsetY)
    }

    private func restoreScrollAnchor(_ anchor: ScrollAnchor) {
        for (rank, candidateId) in anchor.candidateIds.enumerated() {
            if let newIdx = rows.firstIndex(where: { $0.id == candidateId }) {
                let rowRect = tableView.rect(ofRow: newIdx)
                let offset = rank == 0 ? anchor.intraRowOffsetY : 0
                let targetY = max(0, rowRect.minY + offset)
                scrollView.contentView.scroll(to: NSPoint(x: scrollView.contentView.bounds.minX, y: targetY))
                scrollView.reflectScrolledClipView(scrollView.contentView)
                return
            }
        }
    }

    private func captureSelectedRowIds() -> Set<Row.ID> {
        var ids = Set<Row.ID>()
        tableView.selectedRowIndexes.forEach { idx in
            if rows.indices.contains(idx) {
                ids.insert(rows[idx].id)
            }
        }
        return ids
    }

    private func restoreSelection(_ targetIds: Set<Row.ID>) {
        var indexes = IndexSet()
        var surviving = Set<Row.ID>()
        for (idx, row) in rows.enumerated() where targetIds.contains(row.id) {
            indexes.insert(idx)
            surviving.insert(row.id)
        }
        isProgrammaticSelection = true
        tableView.selectRowIndexes(indexes, byExtendingSelection: false)
        selectedIds = surviving
        isProgrammaticSelection = false
    }

    private func handleScrollBoundsChanged() {
        guard !isApplyingUpdate, followTail, !rows.isEmpty else { return }
        let docHeight = tableView.bounds.height
        let clipMaxY = scrollView.contentView.bounds.maxY
        // User scrolled upward away from bottom tail by more than 1.5 rows
        if docHeight - clipMaxY > tableView.rowHeight * 1.5 {
            onUserScrolledAwayFromTail?()
        }
    }

    // MARK: - Context Menu Construction & Late Validation

    public func buildContextMenuForTesting(rowIndex: Int) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        populateContextMenu(forRowIndex: rowIndex, menu: menu)
        return menu
    }

    /// Executes a previously built context menu action, re-verifying the target Row.ID still exists.
    @discardableResult
    public func executeContextMenuItem(_ item: NSMenuItem) -> Bool {
        guard let (targetId, handler) = activeMenuActions[item.tag],
              let currentRow = rows.first(where: { $0.id == targetId })
        else {
            item.isEnabled = false
            return false
        }
        handler(currentRow)
        return true
    }

    private func populateContextMenu(forRowIndex rowIdx: Int, menu: NSMenu) {
        activeMenuActions.removeAll()
        lastContextMenuRowId = nil
        guard rows.indices.contains(rowIdx), let builder = contextMenuBuilder else { return }
        let row = rows[rowIdx]
        lastContextMenuRowId = row.id
        let actions = builder(row, selectedIds)
        for (idx, act) in actions.enumerated() {
            let item = NSMenuItem(title: act.title, action: #selector(handleContextMenuClick(_:)), keyEquivalent: "")
            item.target = self
            item.tag = idx + 1
            item.isEnabled = act.isEnabled
            activeMenuActions[item.tag] = (row.id, act.handler)
            menu.addItem(item)
        }
    }

    @objc private func handleContextMenuClick(_ sender: NSMenuItem) {
        _ = executeContextMenuItem(sender)
    }

    @objc private func handleClick(_ sender: Any?) {
        let row = tableView.clickedRow
        guard let onToggleExpanded, rows.indices.contains(row),
              let column = columns.last, let width = tableView.tableColumns.last?.width else { return }
        let item = rows[row]
        if expandedRowId == item.id || PicoWrappingCell.overflows(column.value(item), width: width) {
            onToggleExpanded(item)
        }
    }

    public func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        guard let expandedRowId, rows.indices.contains(row), rows[row].id == expandedRowId,
              let column = columns.last, let width = tableView.tableColumns.last?.width else { return tableView.rowHeight }
        let message = column.value(rows[row]) as NSString
        let style = NSMutableParagraphStyle()
        style.lineBreakMode = .byCharWrapping
        let rect = message.boundingRect(
            with: NSSize(width: max(1, width - PicoWrappingCell.insets - 4), height: .greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: [.font: PicoTypography.nsCode, .paragraphStyle: style]
        )
        return max(tableView.rowHeight, ceil(rect.height) + 14)
    }

    @objc private func handleDoubleClick(_ sender: Any?) {
        let clicked = tableView.clickedRow
        guard rows.indices.contains(clicked) else { return }
        onDoubleClickRow?(rows[clicked])
    }

    // MARK: - NSTableViewDataSource

    public func numberOfRows(in tableView: NSTableView) -> Int {
        rows.count
    }

    public func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) {
        guard let first = tableView.sortDescriptors.first, let key = first.key else { return }
        let intent = NativeTableSortIntent(key: key, descending: !first.ascending)
        self.sortIntent = intent
        onSortChanged?(intent)
    }

    // MARK: - NSTableViewDelegate

    public func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard let tableColumn,
              rows.indices.contains(row),
              let colDef = columnMap[tableColumn.identifier.rawValue]
        else {
            return nil
        }

        let item = rows[row]
        let cellId = NSUserInterfaceItemIdentifier("PicoCell_\(colDef.id)")
        if let action = colDef.button {
            let button = tableView.makeView(withIdentifier: cellId, owner: self) as? PicoTableActionButton ?? PicoTableActionButton()
            button.identifier = cellId
            button.isBordered = false
            button.imagePosition = .imageOnly
            button.contentTintColor = theme.labelSecondary.nsColor
            button.image = NSImage(systemSymbolName: action.symbol, accessibilityDescription: colDef.value(item))
            button.toolTip = colDef.value(item)
            button.target = button
            button.action = #selector(PicoTableActionButton.handlePress)
            button.isEnabled = action.enabled
            button.invoke = { [weak self, id = item.id, columnId = colDef.id] in
                guard let self, let button = self.columnMap[columnId]?.button, button.enabled,
                      let current = self.rows.first(where: { $0.id == id }) else { return }
                button.perform(current)
            }
            return button
        }
        if onToggleExpanded != nil, colDef.id == columns.last?.id {
            let cell = tableView.makeView(withIdentifier: cellId, owner: self) as? PicoWrappingCell ?? PicoWrappingCell()
            cell.identifier = cellId
            cell.configure(message: colDef.value(item), color: theme.labelPrimary.nsColor, expanded: expandedRowId == item.id)
            return cell
        }
        let cell: PicoNativeTableCellView
        if let reused = tableView.makeView(withIdentifier: cellId, owner: self) as? PicoNativeTableCellView {
            cell = reused
        } else {
            cell = PicoNativeTableCellView()
            cell.identifier = cellId
        }

        let font: NSFont
        if colDef.isCodeFont {
            font = PicoTypography.nsCode
        } else if colDef.monospacedDigits {
            font = PicoTypography.nsMonoDigits
        } else {
            font = PicoTypography.nsBody
        }

        let color = colDef.textColor?(item, theme) ?? theme.labelPrimary.nsColor
        let subText = colDef.subtitle?(item)
        let subColor = colDef.subtitleColor?(item, theme) ?? theme.labelTertiary.nsColor
        let pillBg = colDef.pillBackground?(item, theme)
        let hasIcon = colDef.iconCacheKey != nil
        let iconKey = colDef.iconCacheKey?(item)

        cell.configure(
            rowIdentity: String(describing: item.id),
            text: colDef.value(item),
            subtitle: subText,
            subtitleColor: subColor,
            pillBg: pillBg,
            font: font,
            color: color,
            alignment: colDef.alignment,
            toolTip: colDef.toolTip?(item),
            accessibilityLabel: colDef.accessibilityLabel?(item),
            hasIconColumn: hasIcon,
            iconCacheKey: iconKey,
            iconLoader: iconLoader,
            iconsDirectory: iconsDirectory,
            privacyMode: privacyMode
        )
        return cell
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        guard !isProgrammaticSelection else { return }
        let next = captureSelectedRowIds()
        if next != selectedIds {
            selectedIds = next
            onSelectionChanged?(next)
        }
    }

    public func tableViewColumnDidResize(_ notification: Notification) {
        guard !isSyncingColumns else { return }
        if let tc = notification.userInfo?["NSTableColumn"] as? NSTableColumn {
            userResizedWidths[tc.identifier.rawValue] = tc.width
            if tc == tableView.tableColumns.last { updateExpandedRow(expandedRowId, force: true) }
        }
    }

    public func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
        guard let colDef = columnMap[tableColumn.identifier.rawValue],
              let sortKey = colDef.sortKey
        else { return }
        let nextDesc: Bool
        if let cur = sortIntent, cur.key == sortKey {
            nextDesc = !cur.descending
        } else {
            nextDesc = true
        }
        let next = NativeTableSortIntent(key: sortKey, descending: nextDesc)
        self.sortIntent = next
        onSortChanged?(next)
    }
}

// MARK: - SwiftUI NSViewRepresentable Wrapper

public struct NativeDataTable<Row: Identifiable & Equatable>: NSViewRepresentable {
    @Environment(\.picoTheme) private var theme

    public let rows: [Row]
    public let columns: [NativeTableColumn<Row>]
    public let selectedIds: Set<Row.ID>
    public let sortIntent: NativeTableSortIntent?
    public let rowHeight: CGFloat
    public let allowsMultipleSelection: Bool
    public let followTail: Bool
    public let privacyMode: Bool
    public let renderVersion: UInt64
    public let expandedRowId: Row.ID?
    public let onToggleExpanded: ((Row) -> Void)?
    public let iconLoader: AppIconLoader?
    public let iconsDirectory: URL?

    public let onSelectionChanged: (Set<Row.ID>) -> Void
    public let onDoubleClickRow: (Row) -> Void
    public let onSortChanged: (NativeTableSortIntent) -> Void
    public let onUserScrolledAwayFromTail: () -> Void
    public let contextMenuBuilder: ((Row, Set<Row.ID>) -> [NativeTableContextMenuAction<Row>])?

    public init(
        rows: [Row],
        columns: [NativeTableColumn<Row>],
        selectedIds: Set<Row.ID> = [],
        sortIntent: NativeTableSortIntent? = nil,
        rowHeight: CGFloat = 26,
        allowsMultipleSelection: Bool = true,
        followTail: Bool = false,
        privacyMode: Bool = false,
        renderVersion: UInt64 = 0,
        expandedRowId: Row.ID? = nil,
        onToggleExpanded: ((Row) -> Void)? = nil,
        iconLoader: AppIconLoader? = nil,
        iconsDirectory: URL? = nil,
        onSelectionChanged: @escaping (Set<Row.ID>) -> Void = { _ in },
        onDoubleClickRow: @escaping (Row) -> Void = { _ in },
        onSortChanged: @escaping (NativeTableSortIntent) -> Void = { _ in },
        onUserScrolledAwayFromTail: @escaping () -> Void = {},
        contextMenuBuilder: ((Row, Set<Row.ID>) -> [NativeTableContextMenuAction<Row>])? = nil
    ) {
        self.rows = rows
        self.columns = columns
        self.selectedIds = selectedIds
        self.sortIntent = sortIntent
        self.rowHeight = rowHeight
        self.allowsMultipleSelection = allowsMultipleSelection
        self.followTail = followTail
        self.privacyMode = privacyMode
        self.renderVersion = renderVersion
        self.expandedRowId = expandedRowId
        self.onToggleExpanded = onToggleExpanded
        self.iconLoader = iconLoader
        self.iconsDirectory = iconsDirectory
        self.onSelectionChanged = onSelectionChanged
        self.onDoubleClickRow = onDoubleClickRow
        self.onSortChanged = onSortChanged
        self.onUserScrolledAwayFromTail = onUserScrolledAwayFromTail
        self.contextMenuBuilder = contextMenuBuilder
    }

    public final class Coordinator {
        let controller: NativeTableController<Row>
        var lastRenderVersion: UInt64 = 0
        var lastTheme: PicoThemePalette?
        var lastPrivacy: Bool = false

        @MainActor
        init(rowHeight: CGFloat, allowsMultipleSelection: Bool) {
            self.controller = NativeTableController<Row>(
                rowHeight: rowHeight,
                allowsMultipleSelection: allowsMultipleSelection
            )
        }
    }

    public func makeCoordinator() -> Coordinator {
        Coordinator(rowHeight: rowHeight, allowsMultipleSelection: allowsMultipleSelection)
    }

    public func makeNSView(context: Context) -> NSScrollView {
        let c = context.coordinator.controller
        configure(coordinator: context.coordinator, initial: true)
        return c.scrollView
    }

    public func updateNSView(_ nsView: NSScrollView, context: Context) {
        configure(coordinator: context.coordinator, initial: false)
    }

    public static func dismantleNSView(_ nsView: NSScrollView, coordinator: Coordinator) {
        coordinator.controller.teardown()
    }

    @MainActor
    private func configure(coordinator: Coordinator, initial: Bool) {
        let ctrl = coordinator.controller
        ctrl.allowsMultipleSelection = allowsMultipleSelection
        ctrl.followTail = followTail
        ctrl.theme = theme
        ctrl.scrollView.appearance = NSAppearance(named: theme.isDark ? .darkAqua : .aqua)
        ctrl.tableView.gridColor = theme.separatorSubtle.nsColor
        ctrl.privacyMode = privacyMode
        ctrl.iconLoader = iconLoader
        ctrl.iconsDirectory = iconsDirectory
        ctrl.onSelectionChanged = onSelectionChanged
        ctrl.onDoubleClickRow = onDoubleClickRow
        ctrl.onSortChanged = onSortChanged
        ctrl.onUserScrolledAwayFromTail = onUserScrolledAwayFromTail
        ctrl.contextMenuBuilder = contextMenuBuilder

        ctrl.onToggleExpanded = onToggleExpanded
        let forceVisible = initial
            || ctrl.columns.map(\.title) != columns.map(\.title)
            || ctrl.columns.last?.button?.enabled != columns.last?.button?.enabled
            || coordinator.lastRenderVersion != renderVersion
            || coordinator.lastTheme != theme
            || coordinator.lastPrivacy != privacyMode
        coordinator.lastRenderVersion = renderVersion
        coordinator.lastTheme = theme
        coordinator.lastPrivacy = privacyMode

        ctrl.applyColumns(columns, sortIntent: sortIntent)
        ctrl.applyRows(rows, externalSelection: selectedIds, forceReloadVisible: forceVisible)
        ctrl.updateExpandedRow(expandedRowId, force: forceVisible)
    }
}
