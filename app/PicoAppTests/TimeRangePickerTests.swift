import Foundation
@testable import PicoCoreKit
import XCTest

/// T05 · TimeRangePicker, TrafficFilter, CommandPalette & CopyRuleMenu Tests
@MainActor
final class TimeRangePickerTests: XCTestCase {
    private func loadJSONFixture(_ relativePath: String) throws -> JSONValue {
        let url = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent(relativePath)
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode(JSONValue.self, from: data)
    }

    // MARK: - F02 Custom Range Vectors (Against Real Rust Core)

    func testF02CustomRangeCasesAgainstRealRustCore() async throws {
        let f02 = try loadJSONFixture("tests/fixtures/f02-time-windows.json")
        guard let cases = f02["customRangeCases"]?.arrayValue else {
            XCTFail("Missing customRangeCases in f02-time-windows.json")
            return
        }

        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-f02-\(UUID().uuidString)", isDirectory: true)
        let prod = base.appendingPathComponent("prod", isDirectory: true)
        let iso = base.appendingPathComponent("iso", isDirectory: true)
        try FileManager.default.createDirectory(at: prod, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: iso, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let geo = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent("core/resources/geo")

        let client = PicoCoreClient()
        _ = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        try await client.startBackground()

        for item in cases {
            let name = item["name"]?.stringValue ?? ""
            let anchor = item["anchorTs"]?.int64Value ?? 1_798_308_000
            let clock = FixedPicoClock(unixSec: anchor)
            let draft = TimeRangeDraftModel(service: client, clock: clock)
            draft.startDate = item["startDate"]?.stringValue ?? ""
            draft.startTime = item["startTime"]?.stringValue ?? ""
            draft.endDate = item["endDate"]?.stringValue ?? ""
            draft.endTime = item["endTime"]?.stringValue ?? ""
            await draft.scheduleValidation().value

            let expectOk = item["expectOk"]?.boolValue ?? false
            XCTAssertEqual(draft.validation?.ok, expectOk, "F02 case \(name) ok mismatch")
            XCTAssertEqual(draft.canApply, expectOk, "F02 case \(name) canApply mismatch")
            if let err = item["expectError"]?.stringValue {
                XCTAssertEqual(draft.validation?.errorCode, err, "F02 case \(name) error mismatch")
                XCTAssertNil(draft.buildValidatedIntent())
            }
            if let clip = item["expectClipped"]?.boolValue {
                XCTAssertEqual(draft.validation?.clippedToNow, clip, "F02 case \(name) clipped mismatch")
            }
        }

        _ = try await client.beginGracefulShutdown(reason: .userQuit)
        try await client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    // MARK: - DST Ambiguity, Nonexistent Spring-Forward, Out-of-Order Validation & Granularity

    func testDSTAmbiguousNonexistentOffsetClearingAndOutOfOrderValidation() async throws {
        let mock = MockPicoTrafficService()
        let clock = FixedPicoClock(unixSec: 1_798_308_000)

        // 1. Ambiguous DST fallback time (e.g. 2026-11-01 01:30 with -14400 vs -18000 candidates)
        mock.onValidateCustomRange = { params in
            if params.startDate == "2026-11-01" && params.startTime == "01:30" && params.startUtcOffsetSec == nil {
                return LocalTimeValidation(
                    ok: false,
                    errorCode: "ambiguous_local_time",
                    startOffsetCandidates: [
                        OffsetCandidate(offsetSec: -14400, label: "UTC-04:00", ts: 1_793_511_000),
                        OffsetCandidate(offsetSec: -18000, label: "UTC-05:00", ts: 1_793_514_600),
                    ]
                )
            }
            if params.startDate == "2026-03-08" && params.startTime == "02:30" {
                return LocalTimeValidation(
                    ok: false,
                    errorCode: "nonexistent_local_time",
                    suggestedStartTime: "03:00"
                )
            }
            return LocalTimeValidation(ok: true, startTs: 1_793_514_600, endTs: 1_793_550_000)
        }

        let draft = TimeRangeDraftModel(service: mock, clock: clock)
        draft.startDate = "2026-11-01"
        draft.startTime = "01:30"
        draft.endDate = "2026-11-01"
        draft.endTime = "12:00"
        await draft.scheduleValidation().value
        XCTAssertFalse(draft.canApply)
        XCTAssertEqual(draft.validation?.errorCode, "ambiguous_local_time")
        XCTAssertEqual(draft.validation?.startOffsetCandidates.count, 2)

        // Select second candidate (-18000) -> revalidates & enables Apply with offset preserved
        draft.selectStartOffset(-18000)
        try await Task.sleep(nanoseconds: 20_000_000)
        XCTAssertTrue(draft.canApply)
        if case .customLocal(_, _, let startOff, _, _, _) = draft.buildValidatedIntent() {
            XCTAssertEqual(startOff, -18000)
        } else {
            XCTFail("Expected customLocal with startUtcOffsetSec = -18000")
        }

        // Changing start time clears stale offset automatically!
        draft.updateStartTime("02:30")
        XCTAssertNil(draft.startUtcOffsetSec)

        // 2. Nonexistent spring-forward time -> accept suggestion -> valid
        draft.startDate = "2026-03-08"
        draft.startTime = "02:30"
        await draft.scheduleValidation().value
        XCTAssertFalse(draft.canApply)
        XCTAssertEqual(draft.validation?.suggestedStartTime, "03:00")
        draft.acceptSuggestedStartTime()
        try await Task.sleep(nanoseconds: 20_000_000)
        XCTAssertEqual(draft.startTime, "03:00")
        XCTAssertTrue(draft.canApply)

        // 3. Out-of-order validation: older request finishes AFTER newer request -> newer wins!
        final class OrderGate: @unchecked Sendable {
            private let lock = NSLock()
            var firstCont: CheckedContinuation<LocalTimeValidation, Never>?
            func holdFirst() async -> LocalTimeValidation {
                await withCheckedContinuation { c in
                    lock.lock(); firstCont = c; lock.unlock()
                }
            }
            func releaseFirst(_ v: LocalTimeValidation) {
                lock.lock(); let c = firstCont; firstCont = nil; lock.unlock()
                c?.resume(returning: v)
            }
        }
        let gate = OrderGate()
        mock.onValidateCustomRange = { params in
            if params.startDate == "2026-10-01" {
                return await gate.holdFirst()
            }
            return LocalTimeValidation(ok: false, errorCode: "inverted_or_empty_range")
        }

        draft.startDate = "2026-10-01"
        let firstTask = draft.scheduleValidation()
        try await Task.sleep(nanoseconds: 10_000_000)

        // Second edit supersedes first while first is still in flight
        draft.startDate = "2026-10-02"
        let secondTask = draft.scheduleValidation()
        await secondTask.value
        XCTAssertFalse(draft.canApply)
        XCTAssertEqual(draft.validation?.errorCode, "inverted_or_empty_range")

        // Now deliver stale first response (ok: true) — MUST be ignored!
        gate.releaseFirst(LocalTimeValidation(ok: true, startTs: 1_790_000_000, endTs: 1_790_003_600))
        await firstTask.value
        XCTAssertFalse(draft.canApply, "Late response from superseded validation must NOT re-enable Apply")
        XCTAssertEqual(draft.validation?.errorCode, "inverted_or_empty_range")
    }

    func testCalendarLeapDayMonthEndHalfHourOffsetAndTierEstimationBoundaries() {
        // Leap day valid vs non-leap invalid, month-end checks
        XCTAssertNotNil(TimeRangeHelpers.parseLocalDate("2024-02-29"))
        XCTAssertNil(TimeRangeHelpers.parseLocalDate("2025-02-29"))
        XCTAssertNotNil(TimeRangeHelpers.parseLocalDate("2026-01-31"))
        XCTAssertNil(TimeRangeHelpers.parseLocalDate("2026-04-31"))

        // Half-hour timezone formatting (UTC+05:30 = 19800s)
        let ist = TimeZone(secondsFromGMT: 19800)!
        let formatted = TrafficFormatters.formatShortDateTime(ts: 1_700_000_000, language: "en", includeSeconds: false, includeYear: true, timeZone: ist)
        XCTAssertTrue(formatted.contains("2023"))

        // Data tier estimation boundaries with 300s tolerance
        let now: Int64 = 1_800_000_000
        // Within 7 days minute retention (including 250s tolerance) -> minute
        XCTAssertEqual(
            TimeRangeHelpers.estimateDataTier(startTs: now - 7 * 86_400 - 250, endTs: now - 86_400, nowTs: now, retentionMinuteDays: 7, retentionHourDays: 90),
            .minute
        )
        // Beyond 7 days minute retention -> hour
        XCTAssertEqual(
            TimeRangeHelpers.estimateDataTier(startTs: now - 10 * 86_400, endTs: now, nowTs: now, retentionMinuteDays: 7, retentionHourDays: 90),
            .hour
        )
        // Beyond 90 days hour retention -> day
        XCTAssertEqual(
            TimeRangeHelpers.estimateDataTier(startTs: now - 120 * 86_400, endTs: now, nowTs: now, retentionMinuteDays: 7, retentionHourDays: 90),
            .day
        )
    }

    // MARK: - TrafficFilterState Scope/Chip Deduplication & Include-Only Rules

    func testTrafficFilterStateDefaultProxyScopeDeduplicationAndPrivacyScrub() {
        var state = TrafficFilterState()
        XCTAssertEqual(state.scope, .proxy)
        XCTAssertNil(state.protocolFilter)
        let f0 = state.toDimensionFilter()
        XCTAssertEqual(f0.trafficScope, "proxy")
        XCTAssertTrue(f0.onlyProxy)

        // Include -> Exclude replaces existing chip without duplicate
        state.upsertChip(TrafficFilterChip(kind: .domain, mode: .include, value: "example.com", stableKey: "example.com", label: "example.com"))
        state.upsertChip(TrafficFilterChip(kind: .domain, mode: .exclude, value: "example.com", stableKey: "example.com", label: "example.com"))
        XCTAssertEqual(state.chips.count, 1)
        XCTAssertEqual(state.chips[0].mode, .exclude)

        // entryGroup & rule force include-only
        state.upsertChip(TrafficFilterChip(kind: .entryGroup, mode: .exclude, value: "Auto", stableKey: "Auto", label: "Auto"))
        state.upsertChip(TrafficFilterChip(kind: .rule, mode: .exclude, entityId: 9, value: "MATCH", stableKey: "MATCH", label: "MATCH"))
        XCTAssertEqual(state.chips.first(where: { $0.kind == .entryGroup })?.mode, .include)
        XCTAssertEqual(state.chips.first(where: { $0.kind == .rule })?.mode, .include)

        // Keyword scrubbed on privacy toggle
        state.upsertChip(TrafficFilterChip(kind: .keyword, mode: .include, value: "secret", stableKey: "secret", label: "secret"))
        state.scrubKeywordsForPrivacy()
        XCTAssertFalse(state.chips.contains(where: { $0.kind == .keyword }))
    }

    // MARK: - CommandPalette Debounce, Deduplication, Error Fallback & Privacy Discard

    func testFreeTextIsImmediatelySelectableWithoutAnyMatchingEntities() {
        let store = CommandPaletteStore(service: MockPicoTrafficService(), debounceMs: 200)
        store.open(privacyGeneration: 0, privacyMode: false)
        defer { store.close() }
        let text = "自定义 Path/Test.example:443"
        store.updateQuery("  " + text + " ", privacyMode: false)
        for inAudit in [true, false] {
            let first = store.entries(language: "zh", privacyMode: false, inAudit: inAudit).first
            XCTAssertEqual(first?.action, .keyword(text, exclude: false))
            XCTAssertEqual(store.submission(language: "zh", privacyMode: false, inAudit: inAudit), first?.action)
        }
        XCTAssertFalse(store.entries(language: "en", privacyMode: true).contains { $0.id == "keyword" })
        var filters = TrafficFilterState()
        filters.addKeyword(text, exclude: false)
        filters.addKeyword(text.lowercased(), exclude: true)
        XCTAssertEqual(filters.chips.count, 1)
        XCTAssertEqual(filters.chips.first?.mode, .exclude)
        store.updateQuery("  ", privacyMode: false)
        XCTAssertFalse(store.entries(language: "zh", privacyMode: false).contains { $0.id == "keyword" })
    }

    func testCommandPaletteDeduplicationFailureFallbackAndPrivacyDiscard() async throws {
        let mock = MockPicoTrafficService()
        mock.onQuickSearch = { _ in
            // Include duplicate kind+stableKey and > 30 items
            var out: [QuickSearchItemDto] = [
                QuickSearchItemDto(kind: "domain", id: 1, stableKey: "dup.example", name: "dup.example"),
                QuickSearchItemDto(kind: "domain", id: 1, stableKey: "dup.example", name: "dup.example"),
            ]
            for i in 0..<40 {
                out.append(QuickSearchItemDto(kind: "app", id: UInt32(i + 2), stableKey: "app.\(i)", name: "App \(i)"))
            }
            return out
        }

        let store = CommandPaletteStore(service: mock, debounceMs: 20)
        store.open(privacyGeneration: 0, privacyMode: false)
        store.updateQuery("app", privacyMode: false)
        try await Task.sleep(nanoseconds: 60_000_000)

        XCTAssertEqual(store.remoteEntities.count, 30, "Quick search must cap at 30 unique entries")
        XCTAssertEqual(store.remoteEntities.filter { $0.stableKey == "dup.example" }.count, 1)

        // Local 24h / 7d / 30d presets are present in command palette
        store.updateQuery("", privacyMode: false)
        let localIds = Set(store.entries(language: "en", privacyMode: false).map(\.id))
        XCTAssertTrue(localIds.contains("time.24h"))
        XCTAssertTrue(localIds.contains("time.7d"))
        XCTAssertTrue(localIds.contains("time.30d"))

        // Privacy toggle discards all remote entities immediately
        store.handlePrivacyToggle(newGeneration: 1, privacyMode: true)
        XCTAssertTrue(store.remoteEntities.isEmpty)
        XCTAssertEqual(store.query, "")

        // Remote search failure keeps local commands usable
        mock.onQuickSearch = { _ in throw PicoFFIError.runtime(code: "db_busy") }
        store.open(privacyGeneration: 1, privacyMode: false)
        store.updateQuery("overview", privacyMode: false)
        try await Task.sleep(nanoseconds: 60_000_000)
        XCTAssertTrue(store.remoteSearchFailed)
        XCTAssertTrue(store.entries(language: "en", privacyMode: false).contains(where: { $0.id == "nav.overview" }))
    }

    // MARK: - F08 ClashRuleGenerator Vectors, Injection Rejection & Privacy Gate

    func testF08ClashRuleLinesInjectionGuardsAndPrivacyGate() throws {
        let f08 = try loadJSONFixture("tests/fixtures/f08-ui-vectors.json")
        for item in f08["clashRuleLines"]?.arrayValue ?? [] {
            let kind = item["kind"]?.stringValue ?? ""
            let value = item["value"]?.stringValue ?? ""
            let target = item["target"]?.stringValue ?? "DIRECT"
            let fmt: ClashRuleFormat = (item["format"]?.stringValue == "plain") ? .plain : .yaml
            let expected = item["expected"]?.stringValue ?? ""

            let spec: ClashRuleSpec
            switch kind {
            case "domain_suffix": spec = .domainSuffix(value)
            case "domain": spec = .domain(value)
            case "ip_single": spec = .ipSingle(value)
            case "ip_cidr": spec = .ipCidr(value)
            default: XCTFail("Unexpected rule kind \(kind)"); continue
            }

            let draft = try ClashRuleGenerator.buildDraft(spec: spec, policyTarget: target, format: fmt).get()
            XCTAssertEqual(draft.previewText, expected)
        }

        // Process list deduplication
        let procDraft = try ClashRuleGenerator.buildDraft(
            spec: .processList(["Safari", "curl", "Safari", "unknown"]),
            policyTarget: "DIRECT",
            format: .yaml
        ).get()
        XCTAssertEqual(procDraft.previewText, "- PROCESS-NAME,Safari,DIRECT\n- PROCESS-NAME,curl,DIRECT")

        // Rejects empty, newline, comma injection, unreliable process attribution, and privacy mode
        XCTAssertEqual(
            ClashRuleGenerator.buildDraft(spec: .domain("bad.com\n- MATCH,DIRECT"), policyTarget: "PROXY"),
            .failure(.unsafeCharacters)
        )
        XCTAssertEqual(
            ClashRuleGenerator.buildDraft(spec: .domain("bad,com"), policyTarget: "PROXY"),
            .failure(.unsafeCharacters)
        )
        XCTAssertEqual(
            ClashRuleGenerator.buildDraft(spec: .process("Safari"), policyTarget: "DIRECT", findProcessOff: true),
            .failure(.unreliableProcessAttribution)
        )
        XCTAssertEqual(
            ClashRuleGenerator.buildDraft(spec: .domainSuffix("secret.example"), policyTarget: "PROXY", privacyMode: true),
            .failure(.blockedInPrivacyMode)
        )
        let redacted = ClashRuleGenerator.redactedPreview(spec: .domainSuffix("secret.corp.io"), policyTarget: "MyNode", format: .yaml, language: "en")
        XCTAssertFalse(redacted.contains("secret.corp.io"))
        XCTAssertFalse(redacted.contains("MyNode"))
    }
}
