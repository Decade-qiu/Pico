import Foundation

/// Pure-integer 64-bit byte/rate/percentage formatters and F08-verified helpers.
/// Raw `UInt64` byte totals and rates are NEVER routed through `Double`.
public enum TrafficFormatters {
    private static let units = ["B", "KB", "MB", "GB", "TB", "PB", "EB"]
    private static let compactUnits = ["B", "K", "M", "G", "T", "P", "E"]
    public static let minusSign = "\u{2212}" // Typographic minus (−)

    /// Quantize a fraction before converting it to a drawing coordinate.
    static func barFraction(_ part: UInt64, of total: UInt64) -> CGFloat {
        guard total > 0 else { return 0 }
        guard part < total else { return 1 }
        let millionths = total.dividingFullWidth(part.multipliedFullWidth(by: 1_000_000)).quotient
        return CGFloat(millionths) / 1_000_000
    }

    /// Exact unsigned difference without signed overflow.
    public static func unsignedDelta(_ current: UInt64, _ reference: UInt64) -> (isNegative: Bool, magnitude: UInt64) {
        if current >= reference {
            return (false, current - reference)
        } else {
            return (true, reference - current)
        }
    }

    /// Formats `UInt64` bytes using base-1024 integer quotient/remainder arithmetic.
    public static func formatBytes(_ bytes: UInt64) -> String {
        if bytes == 0 { return "0 B" }
        var unitIdx = 0
        var divisor: UInt64 = 1
        while unitIdx < units.count - 1 {
            let nextDiv = divisor &* 1024
            if bytes < nextDiv { break }
            divisor = nextDiv
            unitIdx += 1
        }
        if unitIdx == 0 {
            return "\(bytes) B"
        }

        let whole = bytes / divisor
        let rem = bytes % divisor
        let precision = whole >= 10 ? 1 : 2
        let scale: UInt64 = precision == 1 ? 10 : 100
        // Half-up integer rounding using full-width multiplication (no overflow even near UInt64.max)
        let scaledNum = rem.multipliedFullWidth(by: scale)
        let halfDiv = divisor / 2
        let (lowSum, carry) = scaledNum.low.addingReportingOverflow(halfDiv)
        let highSum = scaledNum.high &+ (carry ? 1 : 0)
        var frac = divisor.dividingFullWidth((high: highSum, low: lowSum)).quotient
        var adjWhole = whole
        if frac >= scale {
            frac -= scale
            adjWhole += 1
            if adjWhole >= 1024 && unitIdx < units.count - 1 {
                return formatBytesScaled(whole: 1, frac: 0, precision: 2, unit: units[unitIdx + 1])
            }
            if precision == 2 && adjWhole >= 10 {
                // Re-round to 1 decimal when rounding crosses 9.995 -> 10.0
                return formatBytesScaled(whole: adjWhole, frac: frac / 10, precision: 1, unit: units[unitIdx])
            }
        }
        return formatBytesScaled(whole: adjWhole, frac: frac, precision: precision, unit: units[unitIdx])
    }

    private static func formatBytesScaled(whole: UInt64, frac: UInt64, precision: Int, unit: String) -> String {
        if precision == 1 {
            return "\(whole).\(frac) \(unit)"
        }
        let fracStr = frac < 10 ? "0\(frac)" : "\(frac)"
        return "\(whole).\(fracStr) \(unit)"
    }

    public static func formatCompactBytes(_ bytes: UInt64) -> String {
        if bytes == 0 { return "0B" }
        var unitIdx = 0
        var divisor: UInt64 = 1
        while unitIdx < compactUnits.count - 1 {
            let nextDiv = divisor &* 1024
            if bytes < nextDiv { break }
            divisor = nextDiv
            unitIdx += 1
        }
        if unitIdx == 0 { return "\(bytes)B" }

        let whole = bytes / divisor
        let rem = bytes % divisor
        if whole >= 100 {
            let half = divisor / 2
            let rounded = whole + (rem >= half ? 1 : 0)
            return "\(rounded)\(compactUnits[unitIdx])"
        }
        let scaled = rem.multipliedFullWidth(by: 10)
        let (lowSum, carry) = scaled.low.addingReportingOverflow(divisor / 2)
        let frac = divisor.dividingFullWidth((high: scaled.high &+ (carry ? 1 : 0), low: lowSum)).quotient
        if frac >= 10 {
            return "\(whole + 1).0\(compactUnits[unitIdx])"
        }
        return "\(whole).\(frac)\(compactUnits[unitIdx])"
    }

    public static func formatRate(_ bytesPerSec: UInt64) -> String {
        "\(formatBytes(bytesPerSec))/s"
    }

    public static func formatAxisBytes(_ bytes: UInt64) -> String {
        if bytes == 0 { return "0 B" }
        var unitIdx = 0
        var divisor: UInt64 = 1
        while unitIdx < units.count - 1 {
            let nextDiv = divisor &* 1024
            if bytes < nextDiv { break }
            divisor = nextDiv
            unitIdx += 1
        }
        if unitIdx == 0 { return "\(bytes) B" }
        let whole = bytes / divisor
        let rem = bytes % divisor
        let scaled = rem.multipliedFullWidth(by: 10)
        let (lowSum, carry) = scaled.low.addingReportingOverflow(divisor / 2)
        let frac = divisor.dividingFullWidth((high: scaled.high &+ (carry ? 1 : 0), low: lowSum)).quotient
        if frac == 0 {
            return "\(whole) \(units[unitIdx])"
        }
        if frac >= 10 {
            return "\(whole + 1) \(units[unitIdx])"
        }
        return "\(whole).\(frac) \(units[unitIdx])"
    }

    public static func formatSignedBytes(_ deltaBytes: Int64) -> String {
        if deltaBytes == 0 { return "0 B" }
        let mag = deltaBytes.magnitude
        return deltaBytes > 0 ? "+\(formatBytes(mag))" : "\(minusSign)\(formatBytes(mag))"
    }

    public static func formatSignedCompactBytes(_ deltaBytes: Int64) -> String {
        if deltaBytes == 0 { return "0B" }
        let mag = deltaBytes.magnitude
        return deltaBytes > 0 ? "+\(formatCompactBytes(mag))" : "\(minusSign)\(formatCompactBytes(mag))"
    }

    /// Exact integer ratio formatting matching F08 `trafficShare` vectors (`0%`, `<0.1%`, `>99.9%`, `98.5%`, `100%`).
    public static func formatTrafficShare(part: UInt64, total: UInt64) -> String {
        if total == 0 || part == 0 { return "0%" }
        if part >= total { return "100%" }

        // Check part * 1000 < total using full-width multiplication (zero overflow)
        let p1000 = part.multipliedFullWidth(by: 1000)
        if p1000.high == 0 && p1000.low < total {
            return "<0.1%"
        }
        let rem = total - part
        let r1000 = rem.multipliedFullWidth(by: 1000)
        if r1000.high == 0 && r1000.low < total {
            return ">99.9%"
        }

        // Round (part * 1000) / total to nearest tenth of a percent
        let half = total / 2
        let (lowSum, carry) = p1000.low.addingReportingOverflow(half)
        let tenths = total.dividingFullWidth((high: p1000.high &+ (carry ? 1 : 0), low: lowSum)).quotient
        let whole = tenths / 10
        let frac = tenths % 10
        return frac == 0 ? "\(whole)%" : "\(whole).\(frac)%"
    }

    /// Exact integer coverage percentage matching F08 `coveragePercent` vectors (`0.0%`, `<0.1%`, `>99.9%`, `100.0%`).
    public static func formatCoveragePercent(covered: UInt64, total: UInt64) -> String {
        if total == 0 || covered == 0 { return "0.0%" }
        if covered >= total { return "100.0%" }

        let c1000 = covered.multipliedFullWidth(by: 1000)
        if c1000.high == 0 && c1000.low < total {
            return "<0.1%"
        }
        let rem = total - covered
        let r1000 = rem.multipliedFullWidth(by: 1000)
        if r1000.high == 0 && r1000.low < total {
            return ">99.9%"
        }

        let half = total / 2
        let (lowSum, carry) = c1000.low.addingReportingOverflow(half)
        let tenths = total.dividingFullWidth((high: c1000.high &+ (carry ? 1 : 0), low: lowSum)).quotient
        let whole = tenths / 10
        let frac = tenths % 10
        return "\(whole).\(frac)%"
    }

    public static func formatSignedPct(_ pct: Double) -> String {
        guard pct.isFinite else { return "—" }
        if abs(pct) < 0.05 { return "0.0%" }
        let absVal = abs(pct)
        let text = absVal >= 100 ? String(format: "%.0f", absVal) : String(format: "%.1f", absVal)
        return pct > 0 ? "+\(text)%" : "\(minusSign)\(text)%"
    }

    public static func formatSignedPp(_ pp: Double, language: String) -> String {
        guard pp.isFinite else { return "—" }
        let unit = language == "en" ? " pp" : " 个百分点"
        if abs(pp) < 0.05 { return "0.0\(unit)" }
        let text = String(format: "%.1f", abs(pp))
        return pp > 0 ? "+\(text)\(unit)" : "\(minusSign)\(text)\(unit)"
    }

    public static func formatSignedCount(_ delta: Int64) -> String {
        if delta == 0 { return "0" }
        let absStr = formatCount(delta.magnitude)
        return delta > 0 ? "+\(absStr)" : "\(minusSign)\(absStr)"
    }

    public static func formatCount(_ value: UInt64) -> String {
        let nf = NumberFormatter()
        nf.numberStyle = .decimal
        return nf.string(from: NSNumber(value: value)) ?? "\(value)"
    }

    public static func formatDuration(_ seconds: UInt64) -> String {
        if seconds < 60 { return "\(seconds)s" }
        let mins = seconds / 60
        let secs = seconds % 60
        if mins < 60 { return "\(mins)m \(secs)s" }
        let hrs = mins / 60
        return "\(hrs)h \(mins % 60)m"
    }

    public static func formatCoverageDuration(_ seconds: UInt64, language: String) -> String {
        let isEn = language == "en"
        if seconds < 60 {
            return isEn ? "\(seconds)s" : "\(seconds) 秒"
        }
        let totalMins = (seconds + 30) / 60
        if totalMins < 60 {
            return isEn ? "\(totalMins)m" : "\(totalMins) 分钟"
        }
        let totalHours = totalMins / 60
        let remMins = totalMins % 60
        if totalHours < 48 {
            if remMins == 0 {
                return isEn ? "\(totalHours)h" : "\(totalHours) 时"
            }
            return isEn ? "\(totalHours)h \(remMins)m" : "\(totalHours) 时 \(remMins) 分"
        }
        let days = totalHours / 24
        let remHours = totalHours % 24
        if remHours == 0 {
            return isEn ? "\(days)d" : "\(days) 天"
        }
        return isEn ? "\(days)d \(remHours)h" : "\(days) 天 \(remHours) 时"
    }

    // MARK: - Local Date & Time Formatting

    public static func formatShortDateTime(
        ts: Int64,
        language: String,
        includeSeconds: Bool = false,
        includeYear: Bool = false,
        timeZone: TimeZone = .current
    ) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = timeZone
        let date = Date(timeIntervalSince1970: TimeInterval(ts))
        let comps = cal.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        let y = comps.year ?? 1970
        let m = comps.month ?? 1
        let d = comps.day ?? 1
        let hh = String(format: "%02d", comps.hour ?? 0)
        let mm = String(format: "%02d", comps.minute ?? 0)
        let ss = String(format: "%02d", comps.second ?? 0)
        let time = includeSeconds ? "\(hh):\(mm):\(ss)" : "\(hh):\(mm)"
        if language == "en" {
            let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
            let monName = months[max(0, min(11, m - 1))]
            let yearSuffix = includeYear ? ", \(y)" : ""
            return "\(monName) \(d)\(yearSuffix) \(time)"
        } else {
            let yearPrefix = includeYear ? "\(y)年" : ""
            return "\(yearPrefix)\(m)月\(d)日 \(time)"
        }
    }

    public static func formatRangeDisplay(
        startTs: Int64,
        endTs: Int64,
        language: String,
        includeSeconds: Bool = false,
        nowYear: Int? = nil,
        timeZone: TimeZone = .current
    ) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = timeZone
        let ds = Date(timeIntervalSince1970: TimeInterval(startTs))
        let de = Date(timeIntervalSince1970: TimeInterval(endTs))
        let cs = cal.dateComponents([.year, .month, .day, .hour, .minute, .second], from: ds)
        let ce = cal.dateComponents([.year, .month, .day, .hour, .minute, .second], from: de)
        let curYear = nowYear ?? cal.component(.year, from: Date())
        let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]

        func fmtTime(_ c: DateComponents) -> String {
            let hh = String(format: "%02d", c.hour ?? 0)
            let mm = String(format: "%02d", c.minute ?? 0)
            let ss = String(format: "%02d", c.second ?? 0)
            return includeSeconds ? "\(hh):\(mm):\(ss)" : "\(hh):\(mm)"
        }

        func fmtDay(_ c: DateComponents, withYear: Bool) -> String {
            let y = c.year ?? 1970
            let m = c.month ?? 1
            let d = c.day ?? 1
            if language == "en" {
                let mon = months[max(0, min(11, m - 1))]
                return withYear ? "\(mon) \(d), \(y)" : "\(mon) \(d)"
            }
            return withYear ? "\(y)年\(m)月\(d)日" : "\(m)月\(d)日"
        }

        let sameDay = cs.year == ce.year && cs.month == ce.month && cs.day == ce.day
        if sameDay {
            let showYear = (cs.year ?? curYear) != curYear
            return "\(fmtDay(cs, withYear: showYear)) \(fmtTime(cs))–\(fmtTime(ce))"
        }

        let bothMidnight = cs.hour == 0 && cs.minute == 0 && ce.hour == 0 && ce.minute == 0
        if bothMidnight && endTs > startTs {
            let endInc = Date(timeIntervalSince1970: TimeInterval(endTs - 1))
            let ci = cal.dateComponents([.year, .month, .day], from: endInc)
            if cs.year == ci.year && cs.month == ci.month && cs.day == ci.day {
                let showYear = (cs.year ?? curYear) != curYear
                return language == "en"
                    ? "\(fmtDay(cs, withYear: showYear)) (Full day)"
                    : "\(fmtDay(cs, withYear: showYear)) 全天"
            }
            let crossYear = cs.year != ci.year
            let showSY = crossYear || (cs.year ?? curYear) != curYear
            let showEY = crossYear || (language == "en" && (ci.year ?? curYear) != curYear)
            return "\(fmtDay(cs, withYear: showSY)) – \(fmtDay(ci, withYear: showEY))"
        }

        let crossYear = cs.year != ce.year
        let showYear = crossYear || (cs.year ?? curYear) != curYear || (ce.year ?? curYear) != curYear
        let left = formatShortDateTime(ts: startTs, language: language, includeSeconds: includeSeconds, includeYear: showYear, timeZone: timeZone)
        let right = formatShortDateTime(ts: endTs, language: language, includeSeconds: includeSeconds, includeYear: showYear, timeZone: timeZone)
        return "\(left) – \(right)"
    }

    public static func formatLogTimestampMs(_ ms: Int64, timeZone: TimeZone = .current) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = timeZone
        let secs = ms / 1000
        let remMs = Int(abs(ms % 1000))
        let d = Date(timeIntervalSince1970: TimeInterval(secs))
        let c = cal.dateComponents([.hour, .minute, .second], from: d)
        return String(format: "%02d:%02d:%02d.%03d", c.hour ?? 0, c.minute ?? 0, c.second ?? 0, remMs)
    }

    // MARK: - F08 Routing Mode & CSV Protection

    public struct RoutingModeInfo: Sendable, Equatable {
        public let normalized: String
        public let display: String
        public let nextQuickToggle: String
    }

    public static func normalizeRoutingMode(_ raw: String) -> RoutingModeInfo {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "direct":
            return RoutingModeInfo(normalized: "direct", display: "Direct", nextQuickToggle: "rule")
        case "global":
            return RoutingModeInfo(normalized: "global", display: "Global", nextQuickToggle: "rule")
        default:
            return RoutingModeInfo(normalized: "rule", display: "Rule", nextQuickToggle: "direct")
        }
    }

    /// Neutralizes spreadsheet formula injection prefixes and leading control/whitespace triggers
    /// before applying standard RFC-4180 CSV quoting. Matches F08 `csvProtection` byte-for-byte.
    public static func csvCell(_ value: String) -> String {
        var needsPrefix = false
        if let first = value.first {
            if first == "\t" || first == "\r" || first == "\n" {
                needsPrefix = true
            } else {
                let trimmedLeading = value.drop(while: { $0 == " " || $0 == "\t" || $0 == "\r" || $0 == "\n" })
                if let lead = trimmedLeading.first,
                   lead == "=" || lead == "+" || lead == "@" || lead == "-" {
                    needsPrefix = true
                }
            }
        }
        let s = needsPrefix ? "'" + value : value
        if s.contains("\"") || s.contains(",") || s.contains("\n") || s.contains("\r") {
            return "\"" + s.replacingOccurrences(of: "\"", with: "\"\"") + "\""
        }
        return s
    }
}
