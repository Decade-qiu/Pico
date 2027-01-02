import Foundation
import Observation

/// Stable table row for LogsView anchored by `(view, seq)` so core ring eviction and
/// incremental appends preserve viewport stability in `NativeDataTable`.
public struct LogTableRow: Identifiable, Equatable, Sendable {
    public let id: String
    public let view: UInt64
    public let entry: LogEntry

    public init(view: UInt64, entry: LogEntry) {
        self.id = "\(view)#\(entry.seq)"
        self.view = view
        self.entry = entry
    }
}

/// `@MainActor @Observable` Logs page store implementing the strict Pull + ACK state machine:
/// - Separates Capture (`off/waiting/connecting/live/retrying`), Reading (at most ONE outstanding
///   `nextLogBatch(cursor:)` per valid view, never pulling when `status == .off`), and Viewport `followTail`.
/// - Enforces initial `snapshot == true`, monotonic `(epoch, revision)` ordering, contiguous `[first...cursor.seq]`
///   verification (allowing empty ring `first == seq + 1`), automatic view reopen on gap/missing-snapshot,
///   and non-accumulating core `dropped`/`truncated` display.
/// - Serializes `controlLogs(.start/.stop/.clear)` so control replies & pull reads never race.
/// - Synchronously wipes rows/search/expanded/copy state on privacy toggle; detaches on leave/hide;
///   resets to empty + `off` on window close. Never writes logs to disk or WindowSessionSnapshot.
@MainActor
@Observable
public final class LogsStore {
    public static let searchDebounceNs: UInt64 = 120_000_000
    public static let maxConsecutivePullFailures: Int = 3

    // Core session status & ring metadata
    public private(set) var status: LogStatus = .off
    public private(set) var cursor: LogCursor?
    public private(set) var firstSeq: UInt64 = 1
    public private(set) var droppedCount: UInt64 = 0
    public private(set) var truncatedCount: UInt64 = 0
    public private(set) var allRows: [LogTableRow] = []
    public private(set) var filteredRows: [LogTableRow] = []

    // Local viewport & filtering state (strictly transient — NEVER persisted!)
    public var levelFilter: String = "all" // all | debug | info | warning | error | fatal
    public var search: String = ""
    public var followTail: Bool = true
    public private(set) var pausedAnchorSeq: UInt64?
    public private(set) var anchorEvictedNotice: Bool = false
    public var selectedRowIds: Set<String> = []
    public var expandedRowId: String?
    public private(set) var copyFeedback: String?
    public private(set) var isControlling: Bool = false
    public private(set) var error: String?
    public private(set) var filterVersion: UInt64 = 0

    // Instrumentation & coordinator hooks
    public private(set) var outstandingPullCount: Int = 0
    public private(set) var reopenCount: Int = 0
    @ObservationIgnored public var onTrackLogView: ((UInt64) -> Void)?
    @ObservationIgnored public var onUntrackLogView: ((UInt64) -> Void)?

    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private var isVisible: Bool = false
    @ObservationIgnored private var privacyMode: Bool = false
    @ObservationIgnored private var viewSessionSeq: UInt64 = 0
    @ObservationIgnored private var hasInitialSnapshot: Bool = false
    @ObservationIgnored private var consecutiveFailures: Int = 0
    @ObservationIgnored private var openTask: Task<Void, Never>?
    @ObservationIgnored private var pullTask: Task<Void, Never>?
    @ObservationIgnored private var controlTask: Task<Void, Never>?
    @ObservationIgnored private var searchDebounceTask: Task<Void, Never>?
    @ObservationIgnored private var pendingControlQueue: [LogAction] = []

    public init(service: any PicoTrafficService) {
        self.service = service
    }

    public var isCapturing: Bool {
        status != .off && status != .unknown
    }

    // MARK: - Lifecycle

    public func activate(privacyMode: Bool) {
        self.privacyMode = privacyMode
        self.isVisible = true
        self.error = nil
        openView()
    }

    /// Leaves logs page or hides window: cancels pull/open/search, detaches current view ONLY,
    /// wipes Swift rows & cursor while keeping core capture running if started.
    public func deactivate() {
        isVisible = false
        invalidateViewAndDetach(clearSearch: false, resetStatusToOff: false)
    }

    /// Called on main window close: core runs `logs.close()`, so Swift wipes everything and resets to `.off`.
    public func handleWindowClosed() {
        isVisible = false
        invalidateViewAndDetach(clearSearch: true, resetStatusToOff: true)
    }

    /// Synchronously wipes ALL rows, search, expanded detail, copy feedback, and active view on privacy switch.
    public func handlePrivacyChanged(enabled: Bool) {
        privacyMode = enabled
        invalidateViewAndDetach(clearSearch: true, resetStatusToOff: false)
        if isVisible {
            openView()
        }
    }

    private func invalidateViewAndDetach(clearSearch: Bool, resetStatusToOff: Bool) {
        viewSessionSeq &+= 1
        openTask?.cancel()
        openTask = nil
        pullTask?.cancel()
        pullTask = nil
        controlTask?.cancel()
        controlTask = nil
        pendingControlQueue.removeAll()
        searchDebounceTask?.cancel()
        searchDebounceTask = nil
        isControlling = false
        hasInitialSnapshot = false
        consecutiveFailures = 0

        let oldView = cursor?.view
        cursor = nil
        allRows = []
        filteredRows = []
        selectedRowIds.removeAll()
        expandedRowId = nil
        copyFeedback = nil
        pausedAnchorSeq = nil
        anchorEvictedNotice = false
        error = nil
        filterVersion &+= 1

        if clearSearch {
            search = ""
            levelFilter = "all"
            followTail = true
        }
        if resetStatusToOff {
            status = .off
            firstSeq = 1
            droppedCount = 0
            truncatedCount = 0
        }

        if let viewToDetach = oldView {
            onUntrackLogView?(viewToDetach)
            let svc = service
            Task { try? await svc.detachLogView(view: viewToDetach) }
        }
    }

    // MARK: - Open View & Pull + ACK Loop

    @discardableResult
    public func retry() -> Task<Void, Never>? {
        guard isVisible else { return nil }
        error = nil
        consecutiveFailures = 0
        if cursor != nil && hasInitialSnapshot {
            ensurePullLoopIfNeeded()
            return pullTask
        }
        return openView()
    }

    @discardableResult
    private func openView() -> Task<Void, Never> {
        openTask?.cancel()
        pullTask?.cancel()
        pullTask = nil
        viewSessionSeq &+= 1
        let mySession = viewSessionSeq
        hasInitialSnapshot = false
        consecutiveFailures = 0

        let svc = service
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let batch = try await svc.openLogView()
                guard let batch else {
                    // Window invisible or core closed -> wait for next foreground activation
                    return
                }
                // If user already left/hid before openLogView returned, immediately detach this exact view!
                guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else {
                    try? await svc.detachLogView(view: batch.cursor.view)
                    return
                }
                guard batch.snapshot else {
                    // First batch MUST be snapshot=true
                    try? await svc.detachLogView(view: batch.cursor.view)
                    self.scheduleReopenAfterGap(oldView: nil, session: mySession)
                    return
                }
                self.onTrackLogView?(batch.cursor.view)
                self.applyAuthoritativeBatch(batch, isControlReply: false)
                self.ensurePullLoopIfNeeded()
            } catch {
                guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else { return }
                self.error = error.localizedDescription
            }
        }
        openTask = task
        return task
    }

    private func ensurePullLoopIfNeeded() {
        guard isVisible, hasInitialSnapshot, let cur = cursor else { return }
        guard status != .off && status != .unknown else {
            pullTask?.cancel()
            pullTask = nil
            return
        }
        // Strictly AT MOST ONE outstanding nextLogBatch per valid view!
        guard pullTask == nil && outstandingPullCount == 0 else { return }

        let mySession = viewSessionSeq
        let myView = cur.view
        let svc = service

        pullTask = Task { @MainActor [weak self] in
            guard let self else { return }
            defer {
                if self.viewSessionSeq == mySession {
                    self.pullTask = nil
                }
            }

            while !Task.isCancelled && self.isVisible && self.viewSessionSeq == mySession {
                guard let activeCursor = self.cursor,
                      activeCursor.view == myView,
                      self.status != .off,
                      self.status != .unknown
                else {
                    break
                }

                self.outstandingPullCount += 1
                let result: Result<LogBatch?, Error>
                do {
                    let next = try await svc.nextLogBatch(cursor: activeCursor)
                    result = .success(next)
                } catch {
                    result = .failure(error)
                }
                self.outstandingPullCount -= 1

                guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else {
                    break
                }

                switch result {
                case .success(let maybeBatch):
                    self.consecutiveFailures = 0
                    guard let batch = maybeBatch else {
                        // Returned nil (e.g. cancelled by stop/clear/detach): check latest cursor status
                        if let latest = self.cursor,
                           latest.view == myView,
                           self.status != .off,
                           self.status != .unknown,
                           latest != activeCursor {
                            // Control advanced cursor (e.g. rapid stop -> start): keep reading with latest cursor!
                            continue
                        }
                        return
                    }
                    let outcome = self.applyAuthoritativeBatch(batch, isControlReply: false)
                    if outcome == .needsReopen {
                        self.scheduleReopenAfterGap(oldView: myView, session: mySession)
                        return
                    }
                    if self.status == .off || self.status == .unknown {
                        return
                    }

                case .failure(let err):
                    self.consecutiveFailures += 1
                    if self.consecutiveFailures >= Self.maxConsecutivePullFailures {
                        self.error = err.localizedDescription
                        return
                    }
                    try? await Task.sleep(nanoseconds: 200_000_000)
                }
            }
        }
    }

    private func scheduleReopenAfterGap(oldView: UInt64?, session: UInt64) {
        guard isVisible, viewSessionSeq == session else { return }
        reopenCount += 1
        // Detach old view WITHOUT affecting the newly opened view
        if let oldView {
            onUntrackLogView?(oldView)
            let svc = service
            Task { try? await svc.detachLogView(view: oldView) }
        }
        cursor = nil
        allRows = []
        filteredRows = []
        hasInitialSnapshot = false
        openView()
    }

    // MARK: - Serialized Capture Controls (.start / .stop / .clear)

    public func sendControl(_ action: LogAction) {
        guard isVisible else { return }
        pendingControlQueue.append(action)
        drainControlQueueIfNeeded()
    }

    private func drainControlQueueIfNeeded() {
        guard controlTask == nil, !pendingControlQueue.isEmpty else { return }
        let mySession = viewSessionSeq
        let svc = service
        isControlling = true

        controlTask = Task { @MainActor [weak self] in
            guard let self else { return }
            defer {
                if self.viewSessionSeq == mySession {
                    self.controlTask = nil
                    self.isControlling = false
                }
            }

            while !self.pendingControlQueue.isEmpty {
                guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else { break }
                let action = self.pendingControlQueue.removeFirst()

                // Ensure view is open before sending control
                if self.cursor == nil {
                    do {
                        if let opened = try await svc.openLogView() {
                            guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else {
                                try? await svc.detachLogView(view: opened.cursor.view)
                                return
                            }
                            self.onTrackLogView?(opened.cursor.view)
                            self.applyAuthoritativeBatch(opened, isControlReply: false)
                        }
                    } catch {
                        self.error = error.localizedDescription
                        continue
                    }
                }
                guard let activeCursor = self.cursor else { continue }

                do {
                    if let reply = try await svc.controlLogs(cursor: activeCursor, action: action) {
                        guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else { break }
                        if action == .clear {
                            self.expandedRowId = nil
                            self.copyFeedback = nil
                            self.selectedRowIds.removeAll()
                        }
                        self.applyAuthoritativeBatch(reply, isControlReply: true)
                        if self.status == .off {
                            self.pullTask?.cancel()
                            self.pullTask = nil
                        } else {
                            self.ensurePullLoopIfNeeded()
                        }
                    }
                } catch {
                    guard !Task.isCancelled, self.isVisible, self.viewSessionSeq == mySession else { break }
                    self.error = error.localizedDescription
                }
            }
        }
    }

    // MARK: - Batch Acceptance, Contiguity Verification & Merge

    private enum MergeOutcome {
        case applied
        case ignoredStale
        case needsReopen
    }

    @discardableResult
    private func applyAuthoritativeBatch(_ batch: LogBatch, isControlReply: Bool) -> MergeOutcome {
        if let cur = cursor {
            // Only accept batches belonging to the current active view
            guard batch.cursor.view == cur.view else {
                return .ignoredStale
            }
            // Monotonic (epoch, revision) guard: older epoch/revision NEVER rolls back newer state!
            if batch.cursor.epoch < cur.epoch {
                return .ignoredStale
            }
            if batch.cursor.epoch == cur.epoch && batch.cursor.revision < cur.revision {
                return .ignoredStale
            }
            // Reject duplicate same-revision non-control read batches with identical seq
            if !isControlReply
                && batch.cursor.epoch == cur.epoch
                && batch.cursor.revision == cur.revision
                && batch.cursor.seq == cur.seq
                && !batch.snapshot
                && batch.entries.isEmpty
                && batch.status == status {
                return .ignoredStale
            }
        } else {
            // Very first batch for a view MUST be snapshot=true!
            guard batch.snapshot else {
                return .needsReopen
            }
        }

        // Core cumulative counts — replace, NEVER accumulate across batches!
        status = batch.status
        droppedCount = batch.dropped
        truncatedCount = batch.truncated
        error = nil

        if batch.snapshot {
            // Verify snapshot contiguity: empty ring allows first == seq + 1; otherwise [first...seq]
            if !verifyContiguous(entries: batch.entries, first: batch.first, lastSeq: batch.cursor.seq) {
                return .needsReopen
            }
            allRows = batch.entries.map { LogTableRow(view: batch.cursor.view, entry: $0) }
            firstSeq = batch.first
            cursor = batch.cursor
            hasInitialSnapshot = true
            checkPausedAnchorEviction(newFirst: batch.first)
            rebuildFilteredRows()
            return .applied
        }

        // Incremental delta merge: requires prior initial snapshot
        guard hasInitialSnapshot, let cur = cursor else {
            return .needsReopen
        }

        // 1. Evict rows older than batch.first
        var merged = allRows.filter { $0.entry.seq >= batch.first }

        // 2. Append strictly newer entries (seq > cur.seq)
        let lastExistingSeq = merged.last?.entry.seq ?? cur.seq
        var prevSeq = lastExistingSeq
        for entry in batch.entries where entry.seq > cur.seq {
            if entry.seq <= prevSeq {
                return .needsReopen // Duplicate or out-of-order seq -> reopen cleanly
            }
            merged.append(LogTableRow(view: batch.cursor.view, entry: entry))
            prevSeq = entry.seq
        }

        // 3. Verify merged buffer covers contiguous [batch.first ... batch.cursor.seq] (or empty ring first == seq + 1)
        let rawEntries = merged.map(\.entry)
        guard verifyContiguous(entries: rawEntries, first: batch.first, lastSeq: batch.cursor.seq) else {
            return .needsReopen
        }

        allRows = merged
        firstSeq = batch.first
        cursor = batch.cursor
        checkPausedAnchorEviction(newFirst: batch.first)
        rebuildFilteredRows()
        return .applied
    }

    private func verifyContiguous(entries: [LogEntry], first: UInt64, lastSeq: UInt64) -> Bool {
        if entries.isEmpty {
            // Empty ring allows first == lastSeq + 1 (or initial 0/0 or 1/0)
            return first == lastSeq &+ 1 || (first == 0 && lastSeq == 0)
        }
        guard let firstEntry = entries.first, let lastEntry = entries.last else { return true }
        guard firstEntry.seq == first, lastEntry.seq == lastSeq else { return false }
        let expectedCount = lastSeq &- first &+ 1
        guard UInt64(entries.count) == expectedCount else { return false }
        for i in 1..<entries.count {
            if entries[i].seq != entries[i - 1].seq &+ 1 {
                return false
            }
        }
        return true
    }

    private func checkPausedAnchorEviction(newFirst: UInt64) {
        guard !followTail, let anchor = pausedAnchorSeq else { return }
        if newFirst > anchor {
            anchorEvictedNotice = true
            pausedAnchorSeq = allRows.first?.entry.seq
        }
    }

    // MARK: - Viewport Follow & Local Filtering (Visible Fields Only)

    public func pauseFollowTail(topVisibleSeq: UInt64?) {
        followTail = false
        pausedAnchorSeq = topVisibleSeq ?? filteredRows.first?.entry.seq ?? allRows.first?.entry.seq
    }

    public func resumeFollowTail() {
        followTail = true
        pausedAnchorSeq = nil
        anchorEvictedNotice = false
    }

    public func setLevelFilter(_ level: String) {
        let valid: Set<String> = ["all", "debug", "info", "warning", "error", "fatal"]
        let norm = valid.contains(level.lowercased()) ? level.lowercased() : "all"
        guard levelFilter != norm else { return }
        levelFilter = norm
        rebuildFilteredRows()
    }

    public func updateSearch(_ text: String, immediate: Bool = false) {
        search = String(text.prefix(256))
        searchDebounceTask?.cancel()
        searchDebounceTask = nil

        let trimmed = search.trimmingCharacters(in: .whitespacesAndNewlines)
        if immediate || trimmed.isEmpty {
            rebuildFilteredRows()
            return
        }
        searchDebounceTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: Self.searchDebounceNs)
            guard let self, !Task.isCancelled else { return }
            self.rebuildFilteredRows()
        }
    }

    private func rebuildFilteredRows() {
        let lvl = levelFilter
        let needle = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let priv = privacyMode

        filteredRows = allRows.filter { row in
            let e = row.entry
            if lvl != "all" && e.level.lowercased() != lvl {
                return false
            }
            if !needle.isEmpty {
                // Search visible fields ONLY (never leak hidden/private fields)
                let visibleMsg = Self.visibleMessage(for: e, privacyMode: priv).lowercased()
                let matches = e.level.lowercased().contains(needle)
                    || e.kind.lowercased().contains(needle)
                    || visibleMsg.contains(needle)
                if !matches { return false }
            }
            return true
        }
        filterVersion &+= 1
        if let exp = expandedRowId, !filteredRows.contains(where: { $0.id == exp }) {
            expandedRowId = nil
        }
    }

    /// Formats a single log entry's visible message honoring Privacy Mode (`payload == nil` or redacted).
    public static func visibleMessage(for entry: LogEntry, privacyMode: Bool) -> String {
        if privacyMode || entry.payload == nil {
            if let reason = entry.reason, !reason.isEmpty {
                return "[\(entry.kind)] \(reason)"
            }
            return "[\(entry.kind)]"
        }
        return entry.payload ?? "[\(entry.kind)]"
    }

    /// Unified privacy-safe line formatter shared by single-row copy and filtered-result copy.
    public func formatLineForCopy(_ row: LogTableRow) -> String {
        let e = row.entry
        let ts = TrafficFormatters.formatLogTimestampMs(e.time)
        let msg = Self.visibleMessage(for: e, privacyMode: privacyMode)
        return "\(ts) [\(e.level.uppercased())] \(msg)"
    }

    public func formatFilteredLinesForCopy() -> String {
        filteredRows.map { formatLineForCopy($0) }.joined(separator: "\n")
    }

    public func markCopied(_ message: String) {
        copyFeedback = message
    }
}
