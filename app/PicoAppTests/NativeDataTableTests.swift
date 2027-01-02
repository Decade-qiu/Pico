import AppKit
import Foundation
@testable import PicoCoreKit
import XCTest

/// T04 · NativeDataTable 1,000-Row 120-Tick Refresh, Anchoring, Multi-Select,
/// Column-Width Preservation, Context-Menu Target Validation & Duplicate-ID Degradation Tests.
@MainActor
final class NativeDataTableTests: XCTestCase {
    private struct TestConnRow: Identifiable, Equatable {
        let id: String
        var app: String
        var downRate: UInt64
        var upRate: UInt64
    }

    private func makeColumns(english: Bool) -> [NativeTableColumn<TestConnRow>] {
        [
            NativeTableColumn<TestConnRow>(
                id: "app",
                title: english ? "Application" : "应用",
                minWidth: 100,
                defaultWidth: 180,
                sortKey: "app",
                value: { $0.app }
            ),
            NativeTableColumn<TestConnRow>(
                id: "down",
                title: english ? "Download" : "下载速率",
                minWidth: 80,
                defaultWidth: 120,
                alignment: .right,
                sortKey: "rate",
                monospacedDigits: true,
                value: { TrafficFormatters.formatRate($0.downRate) }
            ),
            NativeTableColumn<TestConnRow>(
                id: "up",
                title: english ? "Upload" : "上传速率",
                minWidth: 80,
                defaultWidth: 120,
                alignment: .right,
                monospacedDigits: true,
                value: { TrafficFormatters.formatRate($0.upRate) }
            ),
        ]
    }

    func testRowActionNeverTargetsAReplacementConnection() throws {
        let controller = NativeTableController<TestConnRow>(rowHeight: 48)
        defer { controller.teardown() }
        var closed: [String] = []
        let action = NativeTableColumn<TestConnRow>(
            id: "close", title: "", value: { _ in "Close" },
            button: ("xmark", true, { closed.append($0.id) })
        )
        controller.applyColumns([action], sortIntent: nil)
        controller.applyRows([TestConnRow(id: "first", app: "A", downRate: 0, upRate: 0)])
        let table = controller.tableView
        let view = controller.tableView(table, viewFor: table.tableColumns.first, row: 0)
        let button = try XCTUnwrap(view as? NSButton)
        button.performClick(nil)
        XCTAssertEqual(closed, ["first"])
        controller.applyRows([TestConnRow(id: "second", app: "B", downRate: 0, upRate: 0)])
        button.performClick(nil)
        XCTAssertEqual(closed, ["first"])
    }

    func testOnlyOverflowingMessagesNeedExtraRowHeight() {
        let controller = NativeTableController<TestConnRow>(rowHeight: 32)
        defer { controller.teardown() }
        let text = String(repeating: "example.test ", count: 40)
        XCTAssertFalse(PicoWrappingCell.overflows("Short", width: 250))
        XCTAssertTrue(PicoWrappingCell.overflows(text, width: 250))
        controller.applyColumns([NativeTableColumn(id: "message", title: "Message", value: { $0.app })], sortIntent: nil)
        controller.applyRows([TestConnRow(id: "line", app: text, downRate: 0, upRate: 0)])
        controller.updateExpandedRow("line")
        XCTAssertGreaterThan(controller.tableView(controller.tableView, heightOfRow: 0), 32)
        controller.updateExpandedRow(nil)
        XCTAssertEqual(controller.tableView(controller.tableView, heightOfRow: 0), 32)
    }

    func test1000Rows120RefreshesSelectionAnchorColumnWidthAndContextMenuStability() {
        let ctrl = NativeTableController<TestConnRow>(rowHeight: 24, allowsMultipleSelection: true)
        defer { ctrl.teardown() }

        // Lay out offscreen scroll view so visibleRect & scroll anchoring operate identically to onscreen
        ctrl.scrollView.frame = NSRect(x: 0, y: 0, width: 720, height: 360)
        ctrl.scrollView.layoutSubtreeIfNeeded()
        ctrl.applyColumns(makeColumns(english: true), sortIntent: NativeTableSortIntent(key: "rate", descending: true))

        // Build 1,000 stable rows
        var rows: [TestConnRow] = (0..<1000).map { i in
            TestConnRow(
                id: "conn-\(i)",
                app: "App-\(i % 25)",
                downRate: UInt64((1000 - i) * 1024),
                upRate: UInt64((i % 50) * 128)
            )
        }
        ctrl.applyRows(rows)
        XCTAssertEqual(ctrl.rows.count, 1000)
        XCTAssertEqual(ctrl.fullReloadCount, 1)

        // Multi-select 3 surviving rows & scroll to middle row conn-400
        let trackedSelection: Set<String> = ["conn-400", "conn-405", "conn-410"]
        ctrl.setSelection(ids: trackedSelection)
        ctrl.scrollToRow(id: "conn-400", intraRowOffsetY: 6)
        ctrl.scrollView.layoutSubtreeIfNeeded()
        XCTAssertEqual(ctrl.currentTopVisibleRowId(), "conn-400")

        // User resizes first column from 180 -> 265
        if let appCol = ctrl.tableView.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("app")) {
            appCol.width = 265
            NotificationCenter.default.post(
                name: NSTableView.columnDidResizeNotification,
                object: ctrl.tableView,
                userInfo: ["NSTableColumn": appCol]
            )
        }

        // Setup context menu tracking exact hit row
        var executedTargetIds: [String] = []
        ctrl.contextMenuBuilder = { row, _ in
            [
                NativeTableContextMenuAction(id: "close", title: "Disconnect", isDestructive: true) { target in
                    executedTargetIds.append(target.id)
                },
            ]
        }

        // Run 120 consecutive 1 Hz refresh ticks with rate churn, sorting changes, and intermittent insert/delete
        var tickDurationsMs: [Double] = []
        tickDurationsMs.reserveCapacity(120)

        for tick in 1...120 {
            let tStart = CFAbsoluteTimeGetCurrent()

            // Mutate rates on 100 rows each tick
            for idx in stride(from: tick % 10, to: rows.count, by: 10) {
                rows[idx].downRate = UInt64(((tick * 37 + idx * 13) % 900 + 10) * 1024)
            }

            // Intermittent delete & insert (leaving conn-400, conn-405, conn-410 alive)
            if tick % 15 == 0 {
                rows.removeAll { $0.id == "conn-\(tick)" }
                rows.append(TestConnRow(id: "ephemeral-\(tick)", app: "Burst", downRate: 999_999, upRate: 1024))
            }

            // Mid-run language switch at tick 60 must preserve column width & selection!
            if tick == 60 {
                ctrl.applyColumns(makeColumns(english: false), sortIntent: NativeTableSortIntent(key: "rate", descending: true))
            }

            // Re-sort every 20 ticks
            if tick % 20 == 0 {
                rows.sort {
                    if $0.downRate != $1.downRate { return $0.downRate > $1.downRate }
                    return $0.id < $1.id
                }
            }

            ctrl.applyRows(rows)
            let dtMs = (CFAbsoluteTimeGetCurrent() - tStart) * 1000.0
            tickDurationsMs.append(dtMs)

            // Surviving selection MUST remain intact across every single tick
            XCTAssertEqual(ctrl.selectedIds, trackedSelection, "Selection drifted at tick \(tick)")
            // Scroll anchor MUST stay locked on conn-400 even across reorders & insert/delete!
            XCTAssertEqual(ctrl.currentTopVisibleRowId(), "conn-400", "Scroll anchor drifted at tick \(tick)")
        }

        // Never fell back to full table reloadData() after initial load!
        XCTAssertEqual(ctrl.fullReloadCount, 1)
        XCTAssertEqual(ctrl.incrementalUpdateCount, 120)

        // Verify user-resized column width survived language switch & 120 updates
        let appColAfter = ctrl.tableView.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("app"))
        XCTAssertEqual(appColAfter?.width ?? 0, 265, accuracy: 0.5)
        XCTAssertEqual(appColAfter?.title, "应用")

        // Verify context menu target integrity & removal refusal
        let idx405 = ctrl.rows.firstIndex { $0.id == "conn-405" }!
        let menu = ctrl.buildContextMenuForTesting(rowIndex: idx405)
        XCTAssertEqual(ctrl.lastContextMenuRowId, "conn-405")
        XCTAssertEqual(menu.items.count, 1)
        XCTAssertTrue(ctrl.executeContextMenuItem(menu.items[0]))
        XCTAssertEqual(executedTargetIds, ["conn-405"])

        // Now remove conn-405 while menu item is stale -> execution MUST refuse & disable!
        rows.removeAll { $0.id == "conn-405" }
        ctrl.applyRows(rows)
        XCTAssertEqual(ctrl.selectedIds, ["conn-400", "conn-410"])
        XCTAssertFalse(ctrl.executeContextMenuItem(menu.items[0]))
        XCTAssertFalse(menu.items[0].isEnabled)
        XCTAssertEqual(executedTargetIds, ["conn-405"])
    }

    func testDuplicateIdControlledDegradationAndAnchorFallbackToNearestSurvivor() {
        let ctrl = NativeTableController<TestConnRow>(rowHeight: 24)
        defer { ctrl.teardown() }

        ctrl.scrollView.frame = NSRect(x: 0, y: 0, width: 600, height: 240)
        ctrl.applyColumns(makeColumns(english: true), sortIntent: nil)

        // Duplicate IDs must not crash; drops recorded cleanly without raw text
        let dupInput = [
            TestConnRow(id: "r1", app: "A", downRate: 100, upRate: 10),
            TestConnRow(id: "r1", app: "A-dup", downRate: 200, upRate: 20),
            TestConnRow(id: "r2", app: "B", downRate: 300, upRate: 30),
            TestConnRow(id: "r3", app: "C", downRate: 400, upRate: 40),
        ]
        ctrl.applyRows(dupInput)
        XCTAssertEqual(ctrl.rows.count, 3)
        XCTAssertEqual(ctrl.duplicateIdDropsCount, 1)

        // Scroll anchor on r2; when r2 disappears, anchor falls back cleanly to surviving neighbor r3
        ctrl.scrollToRow(id: "r2")
        ctrl.applyRows([
            TestConnRow(id: "r1", app: "A", downRate: 100, upRate: 10),
            TestConnRow(id: "r3", app: "C", downRate: 400, upRate: 40),
        ])
        XCTAssertEqual(ctrl.rows.map(\.id), ["r1", "r3"])
        XCTAssertNotNil(ctrl.currentTopVisibleRowId())
    }
}
