import Foundation

public enum DataTierKind: String, Codable, Sendable, Equatable {
    case second
    case minute
    case hour
    case day
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = DataTierKind(rawValue: raw) ?? .unknown
    }
}

/// Wire-compatible tagged enum matching Rust `db::time_range::RangeIntent`:
/// `#[serde(tag = "kind", rename_all = "snake_case")]`
/// NOTE: Variant fields are snake_case (`start_date`, `start_ts`, etc.) matching Rust serde default on enum variants.
public enum RangeIntent: Codable, Sendable, Equatable, Hashable {
    case rolling(preset: String)
    case calendar(preset: String)
    case customLocal(
        startDate: String,
        startTime: String? = nil,
        startUtcOffsetSec: Int32? = nil,
        endDate: String,
        endTime: String? = nil,
        endUtcOffsetSec: Int32? = nil
    )
    case explicit(startTs: Int64, endTs: Int64)

    private enum CodingKeys: String, CodingKey {
        case kind
        case preset
        case startDate = "start_date"
        case startTime = "start_time"
        case startUtcOffsetSec = "start_utc_offset_sec"
        case endDate = "end_date"
        case endTime = "end_time"
        case endUtcOffsetSec = "end_utc_offset_sec"
        case startTs = "start_ts"
        case endTs = "end_ts"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "rolling":
            let preset = try c.decode(String.self, forKey: .preset)
            self = .rolling(preset: preset)
        case "calendar":
            let preset = try c.decode(String.self, forKey: .preset)
            self = .calendar(preset: preset)
        case "custom_local":
            let startDate = try c.decode(String.self, forKey: .startDate)
            let startTime = try c.decodeIfPresent(String.self, forKey: .startTime)
            let startOffset = try c.decodeIfPresent(Int32.self, forKey: .startUtcOffsetSec)
            let endDate = try c.decode(String.self, forKey: .endDate)
            let endTime = try c.decodeIfPresent(String.self, forKey: .endTime)
            let endOffset = try c.decodeIfPresent(Int32.self, forKey: .endUtcOffsetSec)
            self = .customLocal(
                startDate: startDate,
                startTime: startTime,
                startUtcOffsetSec: startOffset,
                endDate: endDate,
                endTime: endTime,
                endUtcOffsetSec: endOffset
            )
        case "explicit":
            let startTs = try c.decode(Int64.self, forKey: .startTs)
            let endTs = try c.decode(Int64.self, forKey: .endTs)
            self = .explicit(startTs: startTs, endTs: endTs)
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: c,
                debugDescription: "Unknown RangeIntent kind: \(kind)"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .rolling(let preset):
            try c.encode("rolling", forKey: .kind)
            try c.encode(preset, forKey: .preset)
        case .calendar(let preset):
            try c.encode("calendar", forKey: .kind)
            try c.encode(preset, forKey: .preset)
        case .customLocal(let startDate, let startTime, let startOffset, let endDate, let endTime, let endOffset):
            try c.encode("custom_local", forKey: .kind)
            try c.encode(startDate, forKey: .startDate)
            try c.encodeIfPresent(startTime, forKey: .startTime)
            try c.encodeIfPresent(startOffset, forKey: .startUtcOffsetSec)
            try c.encode(endDate, forKey: .endDate)
            try c.encodeIfPresent(endTime, forKey: .endTime)
            try c.encodeIfPresent(endOffset, forKey: .endUtcOffsetSec)
        case .explicit(let startTs, let endTs):
            try c.encode("explicit", forKey: .kind)
            try c.encode(startTs, forKey: .startTs)
            try c.encode(endTs, forKey: .endTs)
        }
    }

    public var isFixedDate: Bool {
        switch self {
        case .rolling:
            return false
        case .calendar(let preset):
            return preset == "yesterday" || preset == "last_week" || preset == "last_month"
        case .customLocal, .explicit:
            return true
        }
    }

    public var isLivePreset: Bool {
        if case .rolling(let preset) = self {
            return preset == "1m" || preset == "5m"
        }
        return false
    }

    public var rollingPreset: String? {
        if case .rolling(let preset) = self { return preset }
        return nil
    }
}

public struct CompareConfig: Codable, Sendable, Equatable, Hashable {
    public var mode: String
    public var customStartDate: String?
    public var customStartTime: String?
    public var customStartUtcOffsetSec: Int32?
    public var customStartTs: Int64?

    public init(
        mode: String = "off",
        customStartDate: String? = nil,
        customStartTime: String? = nil,
        customStartUtcOffsetSec: Int32? = nil,
        customStartTs: Int64? = nil
    ) {
        self.mode = mode
        self.customStartDate = customStartDate
        self.customStartTime = customStartTime
        self.customStartUtcOffsetSec = customStartUtcOffsetSec
        self.customStartTs = customStartTs
    }

    public static let off = CompareConfig(mode: "off")
}

public struct ExplicitRange: Codable, Sendable, Equatable, Hashable {
    public var startTs: Int64
    public var endTs: Int64

    public init(startTs: Int64, endTs: Int64) {
        self.startTs = startTs
        self.endTs = endTs
    }

    public var isValid: Bool {
        endTs > startTs
    }
}

public struct ResolvedRangeMeta: Codable, Sendable, Equatable {
    public let requestedStartTs: Int64
    public let requestedEndTs: Int64
    public let effectiveStartTs: Int64
    public let effectiveEndTs: Int64
    public let cutoffTs: Int64
    public let utcOffsetSec: Int32
    public let timezoneLabel: String
    public let isFixedHistory: Bool
    public let isClippedToNow: Bool
    public let isZoomed: Bool
    public let dataTier: String
    public let bucketSec: Int64
    public let coarsenedForBucketCap: Bool
    public let degradedReason: String?

    public init(
        requestedStartTs: Int64,
        requestedEndTs: Int64,
        effectiveStartTs: Int64,
        effectiveEndTs: Int64,
        cutoffTs: Int64,
        utcOffsetSec: Int32,
        timezoneLabel: String,
        isFixedHistory: Bool,
        isClippedToNow: Bool,
        isZoomed: Bool,
        dataTier: String,
        bucketSec: Int64,
        coarsenedForBucketCap: Bool,
        degradedReason: String?
    ) {
        self.requestedStartTs = requestedStartTs
        self.requestedEndTs = requestedEndTs
        self.effectiveStartTs = effectiveStartTs
        self.effectiveEndTs = effectiveEndTs
        self.cutoffTs = cutoffTs
        self.utcOffsetSec = utcOffsetSec
        self.timezoneLabel = timezoneLabel
        self.isFixedHistory = isFixedHistory
        self.isClippedToNow = isClippedToNow
        self.isZoomed = isZoomed
        self.dataTier = dataTier
        self.bucketSec = bucketSec
        self.coarsenedForBucketCap = coarsenedForBucketCap
        self.degradedReason = degradedReason
    }
}

public struct ResolvedCompareMeta: Codable, Sendable, Equatable {
    public let enabled: Bool
    public let comparable: Bool
    public let suspendReason: String?
    public let commonTier: String
    public let currentComparableStartTs: Int64
    public let currentComparableEndTs: Int64
    public let compareStartTs: Int64
    public let compareEndTs: Int64
    public let compareDisplayStartTs: Int64
    public let compareDisplayEndTs: Int64
    public let currentHasPartialTail: Bool
    public let boundaryTrimmed: Bool
    public let shortCompareMonth: Bool
    public let currentCalendarDays: UInt32?
    public let compareCalendarDays: UInt32?
    public let compareLabelKind: String

    public init(
        enabled: Bool,
        comparable: Bool,
        suspendReason: String?,
        commonTier: String,
        currentComparableStartTs: Int64,
        currentComparableEndTs: Int64,
        compareStartTs: Int64,
        compareEndTs: Int64,
        compareDisplayStartTs: Int64,
        compareDisplayEndTs: Int64,
        currentHasPartialTail: Bool,
        boundaryTrimmed: Bool,
        shortCompareMonth: Bool,
        currentCalendarDays: UInt32?,
        compareCalendarDays: UInt32?,
        compareLabelKind: String
    ) {
        self.enabled = enabled
        self.comparable = comparable
        self.suspendReason = suspendReason
        self.commonTier = commonTier
        self.currentComparableStartTs = currentComparableStartTs
        self.currentComparableEndTs = currentComparableEndTs
        self.compareStartTs = compareStartTs
        self.compareEndTs = compareEndTs
        self.compareDisplayStartTs = compareDisplayStartTs
        self.compareDisplayEndTs = compareDisplayEndTs
        self.currentHasPartialTail = currentHasPartialTail
        self.boundaryTrimmed = boundaryTrimmed
        self.shortCompareMonth = shortCompareMonth
        self.currentCalendarDays = currentCalendarDays
        self.compareCalendarDays = compareCalendarDays
        self.compareLabelKind = compareLabelKind
    }
}
