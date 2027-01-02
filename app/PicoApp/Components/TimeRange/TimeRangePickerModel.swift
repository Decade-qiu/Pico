import Foundation
import Observation

public enum EstimatedDataTier: String, Sendable, Equatable {
    case minute
    case hour
    case day
}

/// Pure local-calendar helpers mirroring Rust `db::time_range::select_data_tier` and calendar presets.
public enum TimeRangeHelpers {
    public static let toolbarRollingPresets = ["1m", "5m", "1h", "6h", "12h"]
    public static let commandPaletteRollingPresets = ["24h", "7d", "30d"]
    public static let calendarQuickPresets = [
        "today", "yesterday", "this_week", "last_week", "this_month", "last_month",
    ]

    public static func parseLocalDate(_ raw: String) -> (year: Int, month: Int, day: Int)? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3,
              parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              let y = Int(parts[0]), let m = Int(parts[1]), let d = Int(parts[2]),
              (1...12).contains(m), (1...31).contains(d)
        else { return nil }
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone(secondsFromGMT: 0)!
        var comps = DateComponents()
        comps.year = y; comps.month = m; comps.day = d
        guard let date = cal.date(from: comps) else { return nil }
        let back = cal.dateComponents([.year, .month, .day], from: date)
        guard back.year == y, back.month == m, back.day == d else { return nil }
        return (y, m, d)
    }

    public static func parseLocalTime(_ raw: String?) -> (hour: Int, minute: Int)? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let parts = trimmed.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 2 || parts.count == 3,
              parts[0].count == 2, parts[1].count == 2,
              let h = Int(parts[0]), let min = Int(parts[1]),
              (0...23).contains(h), (0...59).contains(min)
        else { return nil }
        if parts.count == 3 {
            guard parts[2].count == 2, let s = Int(parts[2]), (0...59).contains(s) else { return nil }
        }
        return (h, min)
    }

    /// Mirrors Rust `select_data_tier` using validated timestamps, retention limits, and 300s tolerance.
    public static func estimateDataTier(
        startTs: Int64,
        endTs: Int64,
        nowTs: Int64,
        retentionMinuteDays: UInt32,
        retentionHourDays: UInt32
    ) -> EstimatedDataTier? {
        guard startTs < nowTs, endTs > startTs else { return nil }
        let effectiveEnd = min(endTs, nowTs)
        guard effectiveEnd > startTs else { return nil }
        let spanSec = max(Int64(60), effectiveEnd - startTs)
        let minDays = Int64(max(1, retentionMinuteDays))
        let hrDays = Int64(max(7, retentionHourDays))
        let minCutoff = nowTs - minDays * 86_400
        let hrCutoff = nowTs - hrDays * 86_400

        if spanSec <= min(minDays, 7) * 86_400 && startTs + 300 >= minCutoff {
            return .minute
        }
        if spanSec <= min(hrDays, 90) * 86_400 && startTs + 300 >= hrCutoff {
            return .hour
        }
        return .day
    }

    public static func formatCustomSummary(
        startDate: String,
        endDate: String,
        startTime: String?,
        endTime: String?,
        nowYear: Int
    ) -> String {
        guard let sd = parseLocalDate(startDate), let ed = parseLocalDate(endDate) else {
            return "\(startDate)–\(endDate)"
        }
        let showYear = sd.year != nowYear || ed.year != nowYear
        func fmt(_ d: (year: Int, month: Int, day: Int)) -> String {
            showYear ? "\(String(format: "%02d", d.year % 100))/\(d.month)/\(d.day)" : "\(d.month)/\(d.day)"
        }
        let st = startTime?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let et = endTime?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if startDate == endDate {
            if !st.isEmpty && !et.isEmpty {
                return "\(fmt(sd)) \(st)–\(et)"
            }
            return fmt(sd)
        }
        return "\(fmt(sd))–\(fmt(ed))"
    }

    public static func label(for intent: RangeIntent, language: String, nowYear: Int = Calendar.current.component(.year, from: Date())) -> String {
        let s = PicoStrings(language: language)
        switch intent {
        case .rolling(let preset):
            return preset
        case .calendar(let preset):
            switch preset {
            case "today": return s.t("time.today")
            case "yesterday": return s.t("time.yesterday")
            case "this_week": return s.t("time.thisWeek")
            case "last_week": return s.t("time.lastWeek")
            case "this_month": return s.t("time.thisMonth")
            case "last_month": return s.t("time.lastMonth")
            default: return preset
            }
        case .customLocal(let sd, let st, _, let ed, let et, _):
            return formatCustomSummary(startDate: sd, endDate: ed, startTime: st, endTime: et, nowYear: nowYear)
        case .explicit(let startTs, let endTs):
            return TrafficFormatters.formatRangeDisplay(startTs: startTs, endTs: endTs, language: language)
        }
    }
}

/// `@Observable` draft & async validation controller for custom local date/time ranges.
/// Keeps draft isolated from applied query, handles out-of-order validation responses via monotonic `validationSeq`,
/// and clears stale UTC offsets whenever date/time text changes.
@MainActor
@Observable
public final class TimeRangeDraftModel {
    public var startDate: String
    public var startTime: String
    public var startUtcOffsetSec: Int32?
    public var endDate: String
    public var endTime: String
    public var endUtcOffsetSec: Int32?

    public private(set) var validation: LocalTimeValidation?
    public private(set) var isValidating: Bool = false
    public private(set) var validationError: String?
    public private(set) var latestValidationSeq: UInt64 = 0

    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private let clock: any PicoClock
    @ObservationIgnored private var validationTask: Task<Void, Never>?

    public init(
        service: any PicoTrafficService,
        clock: any PicoClock = SystemPicoClock(),
        initialIntent: RangeIntent? = nil
    ) {
        self.service = service
        self.clock = clock
        let today = Self.formatDate(clock.nowDate)
        if case .customLocal(let sd, let st, let so, let ed, let et, let eo) = initialIntent {
            self.startDate = sd
            self.startTime = st ?? ""
            self.startUtcOffsetSec = so
            self.endDate = ed
            self.endTime = et ?? ""
            self.endUtcOffsetSec = eo
        } else {
            self.startDate = today
            self.startTime = ""
            self.startUtcOffsetSec = nil
            self.endDate = today
            self.endTime = ""
            self.endUtcOffsetSec = nil
        }
    }

    public var canApply: Bool {
        !isValidating && (validation?.ok == true)
    }

    public func estimatedTier(retentionMinuteDays: UInt32, retentionHourDays: UInt32) -> EstimatedDataTier? {
        guard let v = validation, v.ok, let s = v.startTs, let e = v.endTs else { return nil }
        return TimeRangeHelpers.estimateDataTier(
            startTs: s,
            endTs: e,
            nowTs: clock.nowUnixSec,
            retentionMinuteDays: retentionMinuteDays,
            retentionHourDays: retentionHourDays
        )
    }

    public func updateStartDate(_ value: String) {
        guard startDate != value else { return }
        startDate = value
        startUtcOffsetSec = nil
        scheduleValidation()
    }

    public func updateStartTime(_ value: String) {
        guard startTime != value else { return }
        startTime = value
        startUtcOffsetSec = nil
        scheduleValidation()
    }

    public func updateEndDate(_ value: String) {
        guard endDate != value else { return }
        endDate = value
        endUtcOffsetSec = nil
        scheduleValidation()
    }

    public func updateEndTime(_ value: String) {
        guard endTime != value else { return }
        endTime = value
        endUtcOffsetSec = nil
        scheduleValidation()
    }

    public func selectStartOffset(_ offsetSec: Int32) {
        startUtcOffsetSec = offsetSec
        scheduleValidation()
    }

    public func selectEndOffset(_ offsetSec: Int32) {
        endUtcOffsetSec = offsetSec
        scheduleValidation()
    }

    public func acceptSuggestedStartTime() {
        guard let sugg = validation?.suggestedStartTime else { return }
        startTime = sugg
        startUtcOffsetSec = nil
        scheduleValidation()
    }

    public func acceptSuggestedEndTime() {
        guard let sugg = validation?.suggestedEndTime else { return }
        endTime = sugg
        endUtcOffsetSec = nil
        scheduleValidation()
    }

    /// Cancels any pending validation and discards stale responses.
    public func cancelPendingValidation() {
        latestValidationSeq &+= 1
        validationTask?.cancel()
        validationTask = nil
        isValidating = false
    }

    @discardableResult
    public func scheduleValidation() -> Task<Void, Never> {
        latestValidationSeq &+= 1
        let seq = latestValidationSeq
        validationTask?.cancel()
        isValidating = true
        validationError = nil

        let params = ValidateCustomRangeParams(
            startDate: startDate.trimmingCharacters(in: .whitespacesAndNewlines),
            startTime: startTime.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : startTime.trimmingCharacters(in: .whitespacesAndNewlines),
            startUtcOffsetSec: startUtcOffsetSec,
            endDate: endDate.trimmingCharacters(in: .whitespacesAndNewlines),
            endTime: endTime.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : endTime.trimmingCharacters(in: .whitespacesAndNewlines),
            endUtcOffsetSec: endUtcOffsetSec,
            anchorTs: clock.nowUnixSec
        )

        let svc = service
        let task = Task { @MainActor [weak self] in
            do {
                let res = try await svc.validateCustomRange(params)
                guard let self, !Task.isCancelled, self.latestValidationSeq == seq else { return }
                self.validation = res
                self.isValidating = false
            } catch {
                guard let self, !Task.isCancelled, self.latestValidationSeq == seq else { return }
                self.validation = nil
                self.validationError = error.localizedDescription
                self.isValidating = false
            }
        }
        validationTask = task
        return task
    }

    /// Builds a validated `.customLocal` intent ONLY when the latest validation succeeded.
    public func buildValidatedIntent() -> RangeIntent? {
        guard canApply else { return nil }
        let st = startTime.trimmingCharacters(in: .whitespacesAndNewlines)
        let et = endTime.trimmingCharacters(in: .whitespacesAndNewlines)
        return .customLocal(
            startDate: startDate.trimmingCharacters(in: .whitespacesAndNewlines),
            startTime: st.isEmpty ? nil : st,
            startUtcOffsetSec: startUtcOffsetSec,
            endDate: endDate.trimmingCharacters(in: .whitespacesAndNewlines),
            endTime: et.isEmpty ? nil : et,
            endUtcOffsetSec: endUtcOffsetSec
        )
    }

    private static func formatDate(_ date: Date) -> String {
        let c = Calendar.current.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 2026, c.month ?? 1, c.day ?? 1)
    }
}
