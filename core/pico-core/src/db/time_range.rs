#[cfg(test)]
use chrono::FixedOffset;
use chrono::{
    Datelike, Duration, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone,
    Timelike,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_CHART_BUCKETS: usize = 720;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataTier {
    Second,
    Minute,
    Hour,
    Day,
}

impl DataTier {
    pub fn as_str(self) -> &'static str {
        match self {
            DataTier::Second => "second",
            DataTier::Minute => "minute",
            DataTier::Hour => "hour",
            DataTier::Day => "day",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RangeIntent {
    Rolling {
        preset: String,
    },
    Calendar {
        preset: String,
    },
    CustomLocal {
        /// "YYYY-MM-DD"
        start_date: String,
        /// Optional "HH:MM" (defaults to 00:00)
        #[serde(default)]
        start_time: Option<String>,
        /// Explicit UTC offset in seconds when DST local time is ambiguous
        #[serde(default)]
        start_utc_offset_sec: Option<i32>,
        /// "YYYY-MM-DD"
        end_date: String,
        /// Optional "HH:MM" (when omitted, includes the entire `end_date` up to next day 00:00)
        #[serde(default)]
        end_time: Option<String>,
        /// Explicit UTC offset in seconds when DST local time is ambiguous
        #[serde(default)]
        end_utc_offset_sec: Option<i32>,
    },
    Explicit {
        start_ts: i64,
        end_ts: i64,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CompareConfig {
    /// "off" | "previous_period" | "custom"
    #[serde(default = "default_compare_mode")]
    pub mode: String,
    /// Optional custom reference start ("YYYY-MM-DD") when mode == "custom"
    #[serde(default)]
    pub custom_start_date: Option<String>,
    /// Optional custom reference start time ("HH:MM")
    #[serde(default)]
    pub custom_start_time: Option<String>,
    /// Optional explicit UTC offset for ambiguous DST custom compare start
    #[serde(default)]
    pub custom_start_utc_offset_sec: Option<i32>,
    /// Optional direct Unix timestamp for custom compare start
    #[serde(default)]
    pub custom_start_ts: Option<i64>,
}

fn default_compare_mode() -> String {
    "off".to_string()
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplicitRange {
    pub start_ts: i64,
    pub end_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OffsetCandidate {
    pub offset_sec: i32,
    pub label: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTimeValidation {
    pub ok: bool,
    pub start_ts: Option<i64>,
    pub end_ts: Option<i64>,
    pub requested_end_ts: Option<i64>,
    pub clipped_to_now: bool,
    pub error_code: Option<String>,
    pub suggested_start_time: Option<String>,
    pub suggested_end_time: Option<String>,
    pub start_offset_candidates: Vec<OffsetCandidate>,
    pub end_offset_candidates: Vec<OffsetCandidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareAlignment {
    /// Fixed duration offset (rolling / custom / zoom)
    FixedShift,
    /// Calendar day-index + local wall-clock alignment (today / yesterday / this_week / last_week / this_month / last_month)
    CalendarWallClock {
        current_start_date: NaiveDate,
        compare_start_date: NaiveDate,
    },
}

#[derive(Debug, Clone)]
pub struct ResolvedCompareWindow {
    pub enabled: bool,
    pub comparable: bool,
    pub suspend_reason: Option<String>,
    pub common_tier: DataTier,
    pub alignment: CompareAlignment,
    /// Full comparable slice of the current period `[start, end)`
    pub current_comparable_start_ts: i64,
    pub current_comparable_end_ts: i64,
    /// Full comparable slice of the reference period `[start, end)`
    pub compare_start_ts: i64,
    pub compare_end_ts: i64,
    /// Reference period nominal display bounds
    pub compare_display_start_ts: i64,
    pub compare_display_end_ts: i64,
    pub current_has_partial_tail: bool,
    pub boundary_trimmed: bool,
    pub short_compare_month: bool,
    pub current_calendar_days: Option<u32>,
    pub compare_calendar_days: Option<u32>,
    pub compare_label_kind: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedTimePlan {
    pub requested_start_ts: i64,
    pub requested_end_ts: i64,
    /// Effective display start/end of current period
    pub display_start_ts: i64,
    pub display_end_ts: i64,
    /// Exclusive upper bound used for SQLite `bucket_ts < query_end_ts`
    pub query_start_ts: i64,
    pub query_end_ts: i64,
    pub cutoff_ts: i64,
    pub utc_offset_sec: i32,
    pub timezone_label: String,
    pub is_fixed_history: bool,
    pub is_clipped_to_now: bool,
    pub is_zoomed: bool,
    pub native_data_tier: DataTier,
    pub data_tier: DataTier,
    pub step_sec: i64,
    pub coarsened_for_bucket_cap: bool,
    pub degraded_reason: Option<String>,
    pub buckets: Vec<(i64, i64)>,
    pub compare: Option<ResolvedCompareWindow>,
    pub compare_buckets: Vec<Option<(i64, i64)>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRangeMeta {
    pub requested_start_ts: i64,
    pub requested_end_ts: i64,
    pub effective_start_ts: i64,
    pub effective_end_ts: i64,
    pub cutoff_ts: i64,
    pub utc_offset_sec: i32,
    pub timezone_label: String,
    pub is_fixed_history: bool,
    pub is_clipped_to_now: bool,
    pub is_zoomed: bool,
    pub data_tier: String,
    pub bucket_sec: i64,
    pub coarsened_for_bucket_cap: bool,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCompareMeta {
    pub enabled: bool,
    pub comparable: bool,
    pub suspend_reason: Option<String>,
    pub common_tier: String,
    pub current_comparable_start_ts: i64,
    pub current_comparable_end_ts: i64,
    pub compare_start_ts: i64,
    pub compare_end_ts: i64,
    pub compare_display_start_ts: i64,
    pub compare_display_end_ts: i64,
    pub current_has_partial_tail: bool,
    pub boundary_trimmed: bool,
    pub short_compare_month: bool,
    pub current_calendar_days: Option<u32>,
    pub compare_calendar_days: Option<u32>,
    pub compare_label_kind: String,
}

impl ResolvedTimePlan {
    pub fn to_range_meta(&self) -> ResolvedRangeMeta {
        ResolvedRangeMeta {
            requested_start_ts: self.requested_start_ts,
            requested_end_ts: self.requested_end_ts,
            effective_start_ts: self.display_start_ts,
            effective_end_ts: self.display_end_ts,
            cutoff_ts: self.cutoff_ts,
            utc_offset_sec: self.utc_offset_sec,
            timezone_label: self.timezone_label.clone(),
            is_fixed_history: self.is_fixed_history,
            is_clipped_to_now: self.is_clipped_to_now,
            is_zoomed: self.is_zoomed,
            data_tier: self.data_tier.as_str().to_string(),
            bucket_sec: self.step_sec,
            coarsened_for_bucket_cap: self.coarsened_for_bucket_cap,
            degraded_reason: self.degraded_reason.clone(),
        }
    }

    pub fn to_compare_meta(&self) -> Option<ResolvedCompareMeta> {
        self.compare.as_ref().map(|c| ResolvedCompareMeta {
            enabled: c.enabled,
            comparable: c.comparable,
            suspend_reason: c.suspend_reason.clone(),
            common_tier: c.common_tier.as_str().to_string(),
            current_comparable_start_ts: c.current_comparable_start_ts,
            current_comparable_end_ts: c.current_comparable_end_ts,
            compare_start_ts: c.compare_start_ts,
            compare_end_ts: c.compare_end_ts,
            compare_display_start_ts: c.compare_display_start_ts,
            compare_display_end_ts: c.compare_display_end_ts,
            current_has_partial_tail: c.current_has_partial_tail,
            boundary_trimmed: c.boundary_trimmed,
            short_compare_month: c.short_compare_month,
            current_calendar_days: c.current_calendar_days,
            compare_calendar_days: c.compare_calendar_days,
            compare_label_kind: c.compare_label_kind.clone(),
        })
    }
}

/// Abstract timezone adapter so production uses OS `Local` and unit tests can inject
/// arbitrary DST (23h / 25h / ambiguous / nonexistent) or half-hour (`UTC+5:30`) rules.
pub trait CalendarTz {
    fn offset_at_ts(&self, ts: i64) -> i32;
    fn local_datetime_at_ts(&self, ts: i64) -> NaiveDateTime;
    fn resolve_local_datetime(&self, naive: NaiveDateTime) -> LocalResult<(i64, i32)>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLocalTz;

impl CalendarTz for SystemLocalTz {
    fn offset_at_ts(&self, ts: i64) -> i32 {
        Local
            .timestamp_opt(ts, 0)
            .single()
            .map(|dt| dt.offset().fix().local_minus_utc())
            .unwrap_or(0)
    }

    fn local_datetime_at_ts(&self, ts: i64) -> NaiveDateTime {
        Local
            .timestamp_opt(ts, 0)
            .single()
            .map(|dt| dt.naive_local())
            .unwrap_or_else(|| {
                chrono::DateTime::from_timestamp(ts, 0)
                    .map(|d| d.naive_utc())
                    .unwrap_or_default()
            })
    }

    fn resolve_local_datetime(&self, naive: NaiveDateTime) -> LocalResult<(i64, i32)> {
        match Local.from_local_datetime(&naive) {
            LocalResult::Single(dt) => {
                LocalResult::Single((dt.timestamp(), dt.offset().fix().local_minus_utc()))
            }
            LocalResult::Ambiguous(a, b) => LocalResult::Ambiguous(
                (a.timestamp(), a.offset().fix().local_minus_utc()),
                (b.timestamp(), b.offset().fix().local_minus_utc()),
            ),
            LocalResult::None => LocalResult::None,
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub struct FixedTz(pub i32);

#[cfg(test)]
impl CalendarTz for FixedTz {
    fn offset_at_ts(&self, _ts: i64) -> i32 {
        self.0
    }

    fn local_datetime_at_ts(&self, ts: i64) -> NaiveDateTime {
        let offset =
            FixedOffset::east_opt(self.0).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
        offset
            .timestamp_opt(ts, 0)
            .single()
            .map(|dt| dt.naive_local())
            .unwrap_or_default()
    }

    fn resolve_local_datetime(&self, naive: NaiveDateTime) -> LocalResult<(i64, i32)> {
        let offset =
            FixedOffset::east_opt(self.0).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
        match offset.from_local_datetime(&naive) {
            LocalResult::Single(dt) => LocalResult::Single((dt.timestamp(), self.0)),
            LocalResult::Ambiguous(a, b) => {
                LocalResult::Ambiguous((a.timestamp(), self.0), (b.timestamp(), self.0))
            }
            LocalResult::None => LocalResult::None,
        }
    }
}

pub fn format_utc_offset(offset_sec: i32) -> String {
    let sign = if offset_sec < 0 { '-' } else { '+' };
    let abs = offset_sec.abs();
    let hrs = abs / 3600;
    let mins = (abs % 3600) / 60;
    format!("UTC{sign}{hrs:02}:{mins:02}")
}

pub fn day_start_ts_with_tz<T: CalendarTz>(tz: &T, date: NaiveDate) -> Option<i64> {
    for hour in 0..=2 {
        if let Some(naive) = date.and_hms_opt(hour, 0, 0) {
            match tz.resolve_local_datetime(naive) {
                LocalResult::Single((ts, _)) => return Some(ts),
                LocalResult::Ambiguous((ts, _), _) => return Some(ts),
                LocalResult::None => continue,
            }
        }
    }
    None
}

pub fn day_bounds_with_tz<T: CalendarTz>(tz: &T, ts: i64) -> (i64, i64) {
    let date = tz.local_datetime_at_ts(ts).date();
    if let (Some(start), Some(next)) = (
        day_start_ts_with_tz(tz, date),
        date.succ_opt().and_then(|d| day_start_ts_with_tz(tz, d)),
    ) {
        if next > start {
            return (start, next);
        }
    }
    let start = ts - ts.rem_euclid(86400);
    (start, start + 86400)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let next_month_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    next_month_first
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(30)
}

fn prev_month_first(date: NaiveDate) -> NaiveDate {
    if date.month() == 1 {
        NaiveDate::from_ymd_opt(date.year() - 1, 12, 1).unwrap_or(date)
    } else {
        NaiveDate::from_ymd_opt(date.year(), date.month() - 1, 1).unwrap_or(date)
    }
}

fn parse_date(raw: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").map_err(|_| format!("invalid_date:{raw}"))
}

fn parse_time(raw: &str) -> Result<NaiveTime, String> {
    let trimmed = raw.trim();
    if trimmed.len() == 5 {
        NaiveTime::parse_from_str(trimmed, "%H:%M").map_err(|_| format!("invalid_time:{raw}"))
    } else {
        NaiveTime::parse_from_str(trimmed, "%H:%M:%S").map_err(|_| format!("invalid_time:{raw}"))
    }
}

enum ResolvedPoint {
    Ok(i64),
    Ambiguous(Vec<OffsetCandidate>),
    Nonexistent(String),
}

fn resolve_local_point<T: CalendarTz>(
    tz: &T,
    naive: NaiveDateTime,
    explicit_offset: Option<i32>,
) -> ResolvedPoint {
    match tz.resolve_local_datetime(naive) {
        LocalResult::Single((ts, _)) => ResolvedPoint::Ok(ts),
        LocalResult::Ambiguous((ts_a, off_a), (ts_b, off_b)) => {
            if let Some(wanted) = explicit_offset {
                if wanted == off_a {
                    return ResolvedPoint::Ok(ts_a);
                }
                if wanted == off_b {
                    return ResolvedPoint::Ok(ts_b);
                }
            }
            ResolvedPoint::Ambiguous(vec![
                OffsetCandidate {
                    offset_sec: off_a,
                    label: format_utc_offset(off_a),
                    ts: ts_a,
                },
                OffsetCandidate {
                    offset_sec: off_b,
                    label: format_utc_offset(off_b),
                    ts: ts_b,
                },
            ])
        }
        LocalResult::None => {
            // Find the earliest valid minute after the DST spring-forward gap
            let mut probe = naive;
            for _ in 1..=180 {
                probe += Duration::minutes(1);
                if !matches!(tz.resolve_local_datetime(probe), LocalResult::None) {
                    return ResolvedPoint::Nonexistent(format!(
                        "{:02}:{:02}",
                        probe.hour(),
                        probe.minute()
                    ));
                }
            }
            ResolvedPoint::Nonexistent("03:00".to_string())
        }
    }
}

/// Validates a custom local date/time input (including DST ambiguous/nonexistent checks).
pub fn validate_custom_local_range(
    start_date: &str,
    start_time: Option<&str>,
    start_utc_offset_sec: Option<i32>,
    end_date: &str,
    end_time: Option<&str>,
    end_utc_offset_sec: Option<i32>,
    now_ts: i64,
) -> LocalTimeValidation {
    validate_custom_local_range_with_tz(
        &SystemLocalTz,
        start_date,
        start_time,
        start_utc_offset_sec,
        end_date,
        end_time,
        end_utc_offset_sec,
        now_ts,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn validate_custom_local_range_with_tz<T: CalendarTz>(
    tz: &T,
    start_date: &str,
    start_time: Option<&str>,
    start_utc_offset_sec: Option<i32>,
    end_date: &str,
    end_time: Option<&str>,
    end_utc_offset_sec: Option<i32>,
    now_ts: i64,
) -> LocalTimeValidation {
    let mut out = LocalTimeValidation {
        ok: false,
        start_ts: None,
        end_ts: None,
        requested_end_ts: None,
        clipped_to_now: false,
        error_code: None,
        suggested_start_time: None,
        suggested_end_time: None,
        start_offset_candidates: Vec::new(),
        end_offset_candidates: Vec::new(),
    };

    let Ok(s_date) = parse_date(start_date) else {
        out.error_code = Some("invalid_start_date".to_string());
        return out;
    };
    let Ok(e_date) = parse_date(end_date) else {
        out.error_code = Some("invalid_end_date".to_string());
        return out;
    };

    let s_time_str = start_time.map(str::trim).filter(|s| !s.is_empty());
    let e_time_str = end_time.map(str::trim).filter(|s| !s.is_empty());

    let s_naive = match s_time_str {
        Some(ts_str) => match parse_time(ts_str) {
            Ok(t) => s_date.and_time(t),
            Err(_) => {
                out.error_code = Some("invalid_start_time".to_string());
                return out;
            }
        },
        None => s_date.and_hms_opt(0, 0, 0).unwrap(),
    };

    let e_naive = match e_time_str {
        Some(ts_str) => match parse_time(ts_str) {
            Ok(t) => e_date.and_time(t),
            Err(_) => {
                out.error_code = Some("invalid_end_time".to_string());
                return out;
            }
        },
        // Date-only selection includes the entire end_date -> exclusive end is next day 00:00
        None => match e_date.succ_opt() {
            Some(next_d) => next_d.and_hms_opt(0, 0, 0).unwrap(),
            None => {
                out.error_code = Some("invalid_end_date".to_string());
                return out;
            }
        },
    };

    let start_resolved = if s_time_str.is_none() {
        match day_start_ts_with_tz(tz, s_date) {
            Some(ts) => ResolvedPoint::Ok(ts),
            None => resolve_local_point(tz, s_naive, start_utc_offset_sec),
        }
    } else {
        resolve_local_point(tz, s_naive, start_utc_offset_sec)
    };

    let end_resolved = if e_time_str.is_none() {
        match e_date.succ_opt().and_then(|d| day_start_ts_with_tz(tz, d)) {
            Some(ts) => ResolvedPoint::Ok(ts),
            None => resolve_local_point(tz, e_naive, end_utc_offset_sec),
        }
    } else {
        resolve_local_point(tz, e_naive, end_utc_offset_sec)
    };

    let mut had_tz_issue = false;
    let start_ts = match start_resolved {
        ResolvedPoint::Ok(ts) => Some(ts),
        ResolvedPoint::Ambiguous(cands) => {
            out.start_offset_candidates = cands;
            out.error_code = Some("ambiguous_local_time".to_string());
            had_tz_issue = true;
            None
        }
        ResolvedPoint::Nonexistent(sugg) => {
            out.suggested_start_time = Some(sugg);
            out.error_code = Some("nonexistent_local_time".to_string());
            had_tz_issue = true;
            None
        }
    };

    let end_ts = match end_resolved {
        ResolvedPoint::Ok(ts) => Some(ts),
        ResolvedPoint::Ambiguous(cands) => {
            out.end_offset_candidates = cands;
            if out.error_code.is_none() {
                out.error_code = Some("ambiguous_local_time".to_string());
            }
            had_tz_issue = true;
            None
        }
        ResolvedPoint::Nonexistent(sugg) => {
            out.suggested_end_time = Some(sugg);
            if out.error_code.is_none() {
                out.error_code = Some("nonexistent_local_time".to_string());
            }
            had_tz_issue = true;
            None
        }
    };

    if had_tz_issue {
        return out;
    }

    let s_ts = start_ts.unwrap();
    let e_ts = end_ts.unwrap();

    if s_ts >= now_ts {
        out.error_code = Some("future_start".to_string());
        return out;
    }
    if e_ts <= s_ts {
        out.error_code = Some("inverted_or_empty_range".to_string());
        return out;
    }

    let clipped = e_ts > now_ts;
    let effective_end = if clipped { now_ts } else { e_ts };
    if effective_end <= s_ts {
        out.error_code = Some("inverted_or_empty_range".to_string());
        return out;
    }

    out.ok = true;
    out.start_ts = Some(s_ts);
    out.end_ts = Some(effective_end);
    out.requested_end_ts = Some(e_ts);
    out.clipped_to_now = clipped;
    out
}

pub fn select_data_tier(
    start_ts: i64,
    end_ts: i64,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> DataTier {
    let span_sec = (end_ts - start_ts).max(60);
    let min_days = i64::from(retention_minute_days.max(1));
    let hr_days = i64::from(retention_hour_days.max(7));
    let min_retention_cutoff = now_ts - min_days * 86400;
    let hr_retention_cutoff = now_ts - hr_days * 86400;

    if span_sec <= min_days.min(7) * 86400 && start_ts + 300 >= min_retention_cutoff {
        DataTier::Minute
    } else if span_sec <= hr_days.min(90) * 86400 && start_ts + 300 >= hr_retention_cutoff {
        DataTier::Hour
    } else {
        DataTier::Day
    }
}

/// Checks the finest retained tier covering `start_ts` regardless of display span,
/// used to align edges or pick the common comparable granularity across two periods.
pub fn finest_retained_tier(
    start_ts: i64,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> DataTier {
    let min_days = i64::from(retention_minute_days.max(1));
    let hr_days = i64::from(retention_hour_days.max(7));
    let min_cutoff = now_ts - min_days * 86400;
    let hr_cutoff = now_ts - hr_days * 86400;

    if start_ts + 300 >= min_cutoff {
        DataTier::Minute
    } else if start_ts + 300 >= hr_cutoff {
        DataTier::Hour
    } else {
        DataTier::Day
    }
}

pub fn select_chart_step(tier: DataTier, span_sec: i64) -> (i64, bool) {
    let span = span_sec.max(60);
    let natural_step = match tier {
        DataTier::Second => {
            if span > 120 {
                5
            } else {
                1
            }
        }
        DataTier::Minute => {
            if span <= 2 * 3600 {
                60
            } else if span <= 6 * 3600 {
                300
            } else if span <= 24 * 3600 {
                900
            } else {
                3600
            }
        }
        DataTier::Hour => {
            if span <= 7 * 86400 {
                3600
            } else {
                21600
            }
        }
        DataTier::Day => 86400,
    };

    // Enforce <= MAX_CHART_BUCKETS (720) per period
    const LADDER: [i64; 9] = [60, 300, 900, 1800, 3600, 7200, 21600, 86400, 604800];
    let mut chosen = natural_step;
    let mut coarsened = false;

    let est_buckets = |step: i64| -> usize { ((span + step - 1) / step).max(1) as usize };
    if est_buckets(chosen) > MAX_CHART_BUCKETS {
        coarsened = true;
        for &candidate in &LADDER {
            if candidate >= chosen && est_buckets(candidate) <= MAX_CHART_BUCKETS {
                chosen = candidate;
                break;
            }
        }
        if est_buckets(chosen) > MAX_CHART_BUCKETS {
            // Multi-year span (> 720 weeks): step by whole weeks
            let weeks = ((span / 604800) / (MAX_CHART_BUCKETS as i64 - 1)).max(1) + 1;
            chosen = weeks * 604800;
        }
    }

    (chosen, coarsened)
}

pub fn build_chart_buckets_with_tz<T: CalendarTz>(
    tz: &T,
    start_ts: i64,
    query_end_ts: i64,
    step_sec: i64,
) -> Vec<(i64, i64)> {
    let mut buckets = Vec::new();
    let end_ts = query_end_ts.max(start_ts + 1);

    if step_sec == 86400 {
        let (aligned_start, _) = day_bounds_with_tz(tz, start_ts);
        let last_sec = (end_ts - 1).max(aligned_start);
        let (aligned_end, _) = day_bounds_with_tz(tz, last_sec);
        let mut cur = aligned_start;
        while cur <= aligned_end && buckets.len() < MAX_CHART_BUCKETS + 4 {
            let (_, next) = day_bounds_with_tz(tz, cur);
            if next <= cur {
                break;
            }
            buckets.push((cur, next));
            cur = next;
        }
    } else if step_sec >= 604800 && step_sec % 86400 == 0 {
        let days_per_bucket = (step_sec / 86400).max(1);
        let (mut cur, _) = day_bounds_with_tz(tz, start_ts);
        let mut cur_date = tz.local_datetime_at_ts(cur).date();
        while cur < end_ts && buckets.len() < MAX_CHART_BUCKETS + 4 {
            let next_date = cur_date + Duration::days(days_per_bucket);
            let next = day_start_ts_with_tz(tz, next_date).unwrap_or(cur + step_sec);
            if next <= cur {
                break;
            }
            buckets.push((cur, next));
            cur = next;
            cur_date = next_date;
        }
    } else {
        let aligned_start = start_ts - start_ts.rem_euclid(step_sec);
        let last_sec = (end_ts - 1).max(aligned_start);
        let aligned_end = last_sec - last_sec.rem_euclid(step_sec);
        let mut cur = aligned_start;
        while cur <= aligned_end && buckets.len() < MAX_CHART_BUCKETS + 4 {
            buckets.push((cur, cur + step_sec));
            cur += step_sec;
        }
    }

    buckets
}

fn floor_to(ts: i64, unit: i64) -> i64 {
    ts - ts.rem_euclid(unit)
}

fn ceil_to(ts: i64, unit: i64) -> i64 {
    let rem = ts.rem_euclid(unit);
    if rem == 0 {
        ts
    } else {
        ts + (unit - rem)
    }
}

struct ParentBounds {
    requested_start_ts: i64,
    requested_end_ts: i64,
    display_start_ts: i64,
    display_end_ts: i64,
    query_start_ts: i64,
    query_end_ts: i64,
    is_fixed_history: bool,
    is_open_ended: bool,
    is_clipped_to_now: bool,
    default_compare_label: String,
    calendar_kind: Option<CalendarKind>,
}

#[derive(Debug, Clone, Copy)]
enum CalendarKind {
    Today {
        today: NaiveDate,
        yesterday: NaiveDate,
    },
    Yesterday {
        yesterday: NaiveDate,
        prev_day: NaiveDate,
    },
    ThisWeek {
        this_mon: NaiveDate,
        last_mon: NaiveDate,
    },
    LastWeek {
        last_mon: NaiveDate,
        prev_mon: NaiveDate,
    },
    ThisMonth {
        this_first: NaiveDate,
        last_first: NaiveDate,
    },
    LastMonth {
        last_first: NaiveDate,
        prev_first: NaiveDate,
    },
}

fn resolve_parent_bounds<T: CalendarTz>(
    tz: &T,
    intent: &RangeIntent,
    now_ts: i64,
) -> Result<ParentBounds, String> {
    let local_now = tz.local_datetime_at_ts(now_ts);
    let today = local_now.date();

    match intent {
        RangeIntent::Rolling { preset } => {
            let cur_min = floor_to(now_ts, 60);
            let span_sec = match preset.as_str() {
                "1m" => 60,
                "5m" => 300,
                "1h" => 3600,
                "6h" => 6 * 3600,
                "12h" => 12 * 3600,
                "24h" => 24 * 3600,
                "7d" => 7 * 86400,
                "30d" => 30 * 86400,
                other => return Err(format!("unsupported_rolling_preset:{other}")),
            };
            let start = if preset == "1m" {
                now_ts - 59
            } else if preset == "5m" {
                floor_to(now_ts, 5) - 59 * 5
            } else {
                cur_min - (span_sec - 60)
            };
            Ok(ParentBounds {
                requested_start_ts: start,
                requested_end_ts: now_ts,
                display_start_ts: start,
                display_end_ts: now_ts,
                query_start_ts: start,
                query_end_ts: now_ts + 1,
                is_fixed_history: false,
                is_open_ended: true,
                is_clipped_to_now: false,
                default_compare_label: "previous_period".to_string(),
                calendar_kind: None,
            })
        }
        RangeIntent::Calendar { preset } => match preset.as_str() {
            "today" => {
                let start = day_start_ts_with_tz(tz, today)
                    .ok_or_else(|| "failed_to_resolve_today".to_string())?;
                let yesterday = today
                    .pred_opt()
                    .ok_or_else(|| "date_underflow".to_string())?;
                Ok(ParentBounds {
                    requested_start_ts: start,
                    requested_end_ts: now_ts,
                    display_start_ts: start,
                    display_end_ts: now_ts,
                    query_start_ts: start,
                    query_end_ts: now_ts + 1,
                    is_fixed_history: false,
                    is_open_ended: true,
                    is_clipped_to_now: false,
                    default_compare_label: "yesterday_same_time".to_string(),
                    calendar_kind: Some(CalendarKind::Today { today, yesterday }),
                })
            }
            "yesterday" => {
                let yesterday = today
                    .pred_opt()
                    .ok_or_else(|| "date_underflow".to_string())?;
                let prev_day = yesterday
                    .pred_opt()
                    .ok_or_else(|| "date_underflow".to_string())?;
                let start = day_start_ts_with_tz(tz, yesterday)
                    .ok_or_else(|| "failed_to_resolve_yesterday".to_string())?;
                let end = day_start_ts_with_tz(tz, today)
                    .ok_or_else(|| "failed_to_resolve_today".to_string())?;
                Ok(ParentBounds {
                    requested_start_ts: start,
                    requested_end_ts: end,
                    display_start_ts: start,
                    display_end_ts: end,
                    query_start_ts: start,
                    query_end_ts: end,
                    is_fixed_history: true,
                    is_open_ended: false,
                    is_clipped_to_now: false,
                    default_compare_label: "day_before_yesterday".to_string(),
                    calendar_kind: Some(CalendarKind::Yesterday {
                        yesterday,
                        prev_day,
                    }),
                })
            }
            "this_week" => {
                let days_from_mon = i64::from(today.weekday().num_days_from_monday());
                let this_mon = today - Duration::days(days_from_mon);
                let last_mon = this_mon - Duration::days(7);
                let start = day_start_ts_with_tz(tz, this_mon)
                    .ok_or_else(|| "failed_to_resolve_this_week".to_string())?;
                Ok(ParentBounds {
                    requested_start_ts: start,
                    requested_end_ts: now_ts,
                    display_start_ts: start,
                    display_end_ts: now_ts,
                    query_start_ts: start,
                    query_end_ts: now_ts + 1,
                    is_fixed_history: false,
                    is_open_ended: true,
                    is_clipped_to_now: false,
                    default_compare_label: "last_week_same_time".to_string(),
                    calendar_kind: Some(CalendarKind::ThisWeek { this_mon, last_mon }),
                })
            }
            "last_week" => {
                let days_from_mon = i64::from(today.weekday().num_days_from_monday());
                let this_mon = today - Duration::days(days_from_mon);
                let last_mon = this_mon - Duration::days(7);
                let prev_mon = last_mon - Duration::days(7);
                let start = day_start_ts_with_tz(tz, last_mon)
                    .ok_or_else(|| "failed_to_resolve_last_week".to_string())?;
                let end = day_start_ts_with_tz(tz, this_mon)
                    .ok_or_else(|| "failed_to_resolve_this_week".to_string())?;
                Ok(ParentBounds {
                    requested_start_ts: start,
                    requested_end_ts: end,
                    display_start_ts: start,
                    display_end_ts: end,
                    query_start_ts: start,
                    query_end_ts: end,
                    is_fixed_history: true,
                    is_open_ended: false,
                    is_clipped_to_now: false,
                    default_compare_label: "previous_week".to_string(),
                    calendar_kind: Some(CalendarKind::LastWeek { last_mon, prev_mon }),
                })
            }
            "this_month" => {
                let this_first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                    .ok_or_else(|| "failed_to_resolve_this_month".to_string())?;
                let last_first = prev_month_first(this_first);
                let start = day_start_ts_with_tz(tz, this_first)
                    .ok_or_else(|| "failed_to_resolve_this_month".to_string())?;
                Ok(ParentBounds {
                    requested_start_ts: start,
                    requested_end_ts: now_ts,
                    display_start_ts: start,
                    display_end_ts: now_ts,
                    query_start_ts: start,
                    query_end_ts: now_ts + 1,
                    is_fixed_history: false,
                    is_open_ended: true,
                    is_clipped_to_now: false,
                    default_compare_label: "last_month_same_time".to_string(),
                    calendar_kind: Some(CalendarKind::ThisMonth {
                        this_first,
                        last_first,
                    }),
                })
            }
            "last_month" => {
                let this_first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                    .ok_or_else(|| "failed_to_resolve_this_month".to_string())?;
                let last_first = prev_month_first(this_first);
                let prev_first = prev_month_first(last_first);
                let start = day_start_ts_with_tz(tz, last_first)
                    .ok_or_else(|| "failed_to_resolve_last_month".to_string())?;
                let end = day_start_ts_with_tz(tz, this_first)
                    .ok_or_else(|| "failed_to_resolve_this_month".to_string())?;
                Ok(ParentBounds {
                    requested_start_ts: start,
                    requested_end_ts: end,
                    display_start_ts: start,
                    display_end_ts: end,
                    query_start_ts: start,
                    query_end_ts: end,
                    is_fixed_history: true,
                    is_open_ended: false,
                    is_clipped_to_now: false,
                    default_compare_label: "previous_month".to_string(),
                    calendar_kind: Some(CalendarKind::LastMonth {
                        last_first,
                        prev_first,
                    }),
                })
            }
            other => Err(format!("unsupported_calendar_preset:{other}")),
        },
        RangeIntent::CustomLocal {
            start_date,
            start_time,
            start_utc_offset_sec,
            end_date,
            end_time,
            end_utc_offset_sec,
        } => {
            let v = validate_custom_local_range_with_tz(
                tz,
                start_date,
                start_time.as_deref(),
                *start_utc_offset_sec,
                end_date,
                end_time.as_deref(),
                *end_utc_offset_sec,
                now_ts,
            );
            if !v.ok {
                return Err(v
                    .error_code
                    .unwrap_or_else(|| "invalid_custom_range".to_string()));
            }
            let start = v.start_ts.unwrap();
            let end = v.end_ts.unwrap();
            let req_end = v.requested_end_ts.unwrap_or(end);
            Ok(ParentBounds {
                requested_start_ts: start,
                requested_end_ts: req_end,
                display_start_ts: start,
                display_end_ts: end,
                query_start_ts: start,
                query_end_ts: if v.clipped_to_now { end + 1 } else { end },
                is_fixed_history: !v.clipped_to_now,
                is_open_ended: v.clipped_to_now,
                is_clipped_to_now: v.clipped_to_now,
                default_compare_label: "previous_period".to_string(),
                calendar_kind: None,
            })
        }
        RangeIntent::Explicit { start_ts, end_ts } => {
            if *start_ts >= now_ts {
                return Err("future_start".to_string());
            }
            if *end_ts <= *start_ts {
                return Err("inverted_or_empty_range".to_string());
            }
            let clipped = *end_ts > now_ts;
            let eff_end = if clipped { now_ts } else { *end_ts };
            Ok(ParentBounds {
                requested_start_ts: *start_ts,
                requested_end_ts: *end_ts,
                display_start_ts: *start_ts,
                display_end_ts: eff_end,
                query_start_ts: *start_ts,
                query_end_ts: if clipped { eff_end + 1 } else { eff_end },
                is_fixed_history: !clipped,
                is_open_ended: clipped,
                is_clipped_to_now: clipped,
                default_compare_label: "previous_period".to_string(),
                calendar_kind: None,
            })
        }
    }
}

fn map_local_wall_clock<T: CalendarTz>(
    tz: &T,
    target_date: NaiveDate,
    time: NaiveTime,
) -> Option<i64> {
    let naive = target_date.and_time(time);
    match tz.resolve_local_datetime(naive) {
        LocalResult::Single((ts, _)) => Some(ts),
        LocalResult::Ambiguous((ts, _), _) => Some(ts),
        LocalResult::None => {
            // Nonexistent DST wall-clock time on reference day -> advance past spring-forward gap
            let mut probe = naive;
            for _ in 1..=120 {
                probe += Duration::minutes(1);
                match tz.resolve_local_datetime(probe) {
                    LocalResult::Single((ts, _)) | LocalResult::Ambiguous((ts, _), _) => {
                        return Some(ts);
                    }
                    LocalResult::None => continue,
                }
            }
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_compare_window<T: CalendarTz>(
    tz: &T,
    parent: &ParentBounds,
    zoom: Option<ExplicitRange>,
    compare: &CompareConfig,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
    intent: &RangeIntent,
) -> Option<ResolvedCompareWindow> {
    if compare.mode == "off" || compare.mode.trim().is_empty() {
        return None;
    }

    // 1m / 5m live presets do not support historical comparison
    if let RangeIntent::Rolling { preset } = intent {
        if preset == "1m" || preset == "5m" {
            return Some(ResolvedCompareWindow {
                enabled: true,
                comparable: false,
                suspend_reason: Some("live_preset_unsupported".to_string()),
                common_tier: DataTier::Second,
                alignment: CompareAlignment::FixedShift,
                current_comparable_start_ts: parent.display_start_ts,
                current_comparable_end_ts: parent.display_start_ts,
                compare_start_ts: parent.display_start_ts,
                compare_end_ts: parent.display_start_ts,
                compare_display_start_ts: parent.display_start_ts,
                compare_display_end_ts: parent.display_start_ts,
                current_has_partial_tail: false,
                boundary_trimmed: false,
                short_compare_month: false,
                current_calendar_days: None,
                compare_calendar_days: None,
                compare_label_kind: parent.default_compare_label.clone(),
            });
        }
    }

    // 1. Compute nominal parent comparable bounds & reference bounds before zoom/granularity alignment
    let local_now = tz.local_datetime_at_ts(now_ts);
    let mut short_compare_month = false;
    let mut current_calendar_days: Option<u32> = None;
    let mut compare_calendar_days: Option<u32> = None;
    let mut label_kind = parent.default_compare_label.clone();

    let (
        mut cur_comp_start,
        mut cur_comp_end,
        mut ref_start,
        mut ref_end,
        mut ref_disp_start,
        mut ref_disp_end,
        alignment,
    ) = if compare.mode == "custom" {
        label_kind = "custom_period".to_string();
        let span = (parent.display_end_ts - parent.display_start_ts).max(60);
        let custom_start = if let Some(ts) = compare.custom_start_ts {
            Some(ts)
        } else if let Some(ref d_str) = compare.custom_start_date {
            if let Ok(d) = parse_date(d_str) {
                let t = compare
                    .custom_start_time
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|s| parse_time(s).ok())
                    .unwrap_or_else(|| NaiveTime::from_hms_opt(0, 0, 0).unwrap());
                match resolve_local_point(tz, d.and_time(t), compare.custom_start_utc_offset_sec) {
                    ResolvedPoint::Ok(ts) => Some(ts),
                    _ => None,
                }
            } else {
                None
            }
        } else {
            None
        };
        let Some(cs) = custom_start else {
            return Some(ResolvedCompareWindow {
                enabled: true,
                comparable: false,
                suspend_reason: Some("invalid_custom_compare_start".to_string()),
                common_tier: DataTier::Minute,
                alignment: CompareAlignment::FixedShift,
                current_comparable_start_ts: parent.display_start_ts,
                current_comparable_end_ts: parent.display_start_ts,
                compare_start_ts: parent.display_start_ts,
                compare_end_ts: parent.display_start_ts,
                compare_display_start_ts: parent.display_start_ts,
                compare_display_end_ts: parent.display_start_ts,
                current_has_partial_tail: false,
                boundary_trimmed: false,
                short_compare_month: false,
                current_calendar_days: None,
                compare_calendar_days: None,
                compare_label_kind: label_kind,
            });
        };
        let ce = cs + span;
        (
            parent.display_start_ts,
            parent.display_end_ts,
            cs,
            ce,
            cs,
            ce,
            CompareAlignment::FixedShift,
        )
    } else if let Some(cal) = parent.calendar_kind {
        match cal {
            CalendarKind::Today { today, yesterday } => {
                let y_start =
                    day_start_ts_with_tz(tz, yesterday).unwrap_or(parent.display_start_ts - 86400);
                let y_end_day = parent.display_start_ts;
                let now_time =
                    NaiveTime::from_hms_opt(local_now.hour(), local_now.minute(), 0).unwrap();
                let y_same_time = map_local_wall_clock(tz, yesterday, now_time)
                    .unwrap_or(y_end_day)
                    .min(y_end_day);
                let cur_min_end = floor_to(now_ts, 60).max(parent.display_start_ts);
                (
                    parent.display_start_ts,
                    cur_min_end,
                    y_start,
                    y_same_time,
                    y_start,
                    y_same_time,
                    CompareAlignment::CalendarWallClock {
                        current_start_date: today,
                        compare_start_date: yesterday,
                    },
                )
            }
            CalendarKind::Yesterday {
                yesterday,
                prev_day,
            } => {
                let p_start =
                    day_start_ts_with_tz(tz, prev_day).unwrap_or(parent.display_start_ts - 86400);
                let p_end = parent.display_start_ts;
                current_calendar_days = Some(1);
                compare_calendar_days = Some(1);
                (
                    parent.display_start_ts,
                    parent.display_end_ts,
                    p_start,
                    p_end,
                    p_start,
                    p_end,
                    CompareAlignment::CalendarWallClock {
                        current_start_date: yesterday,
                        compare_start_date: prev_day,
                    },
                )
            }
            CalendarKind::ThisWeek { this_mon, last_mon } => {
                let l_start = day_start_ts_with_tz(tz, last_mon)
                    .unwrap_or(parent.display_start_ts - 7 * 86400);
                let l_end_cap = parent.display_start_ts;
                let day_offset = (local_now.date() - this_mon).num_days().max(0);
                let target_ref_date = last_mon + Duration::days(day_offset);
                let now_time =
                    NaiveTime::from_hms_opt(local_now.hour(), local_now.minute(), 0).unwrap();
                let ref_same = map_local_wall_clock(tz, target_ref_date, now_time)
                    .unwrap_or(l_end_cap)
                    .min(l_end_cap);
                let cur_min_end = floor_to(now_ts, 60).max(parent.display_start_ts);
                (
                    parent.display_start_ts,
                    cur_min_end,
                    l_start,
                    ref_same,
                    l_start,
                    ref_same,
                    CompareAlignment::CalendarWallClock {
                        current_start_date: this_mon,
                        compare_start_date: last_mon,
                    },
                )
            }
            CalendarKind::LastWeek { last_mon, prev_mon } => {
                let p_start = day_start_ts_with_tz(tz, prev_mon)
                    .unwrap_or(parent.display_start_ts - 7 * 86400);
                let p_end = parent.display_start_ts;
                current_calendar_days = Some(7);
                compare_calendar_days = Some(7);
                (
                    parent.display_start_ts,
                    parent.display_end_ts,
                    p_start,
                    p_end,
                    p_start,
                    p_end,
                    CompareAlignment::CalendarWallClock {
                        current_start_date: last_mon,
                        compare_start_date: prev_mon,
                    },
                )
            }
            CalendarKind::ThisMonth {
                this_first,
                last_first,
            } => {
                let l_start = day_start_ts_with_tz(tz, last_first)
                    .unwrap_or(parent.display_start_ts - 30 * 86400);
                let l_end_cap = parent.display_start_ts;
                let last_month_days = days_in_month(last_first.year(), last_first.month());
                let cur_day_of_month = local_now.day();

                if cur_day_of_month > last_month_days {
                    // Last month does not have this day (e.g. Mar 30/31 vs Feb 28):
                    // compare common complete calendar days (Day 1..=last_month_days)!
                    short_compare_month = true;
                    current_calendar_days = Some(last_month_days);
                    compare_calendar_days = Some(last_month_days);
                    let cur_cap_date = this_first + Duration::days(i64::from(last_month_days));
                    let cur_cap_ts =
                        day_start_ts_with_tz(tz, cur_cap_date).unwrap_or(parent.display_end_ts);
                    (
                        parent.display_start_ts,
                        cur_cap_ts,
                        l_start,
                        l_end_cap,
                        l_start,
                        l_end_cap,
                        CompareAlignment::CalendarWallClock {
                            current_start_date: this_first,
                            compare_start_date: last_first,
                        },
                    )
                } else {
                    let target_ref_date = NaiveDate::from_ymd_opt(
                        last_first.year(),
                        last_first.month(),
                        cur_day_of_month,
                    )
                    .unwrap_or(last_first);
                    let now_time =
                        NaiveTime::from_hms_opt(local_now.hour(), local_now.minute(), 0).unwrap();
                    let ref_same = map_local_wall_clock(tz, target_ref_date, now_time)
                        .unwrap_or(l_end_cap)
                        .min(l_end_cap);
                    let cur_min_end = floor_to(now_ts, 60).max(parent.display_start_ts);
                    (
                        parent.display_start_ts,
                        cur_min_end,
                        l_start,
                        ref_same,
                        l_start,
                        ref_same,
                        CompareAlignment::CalendarWallClock {
                            current_start_date: this_first,
                            compare_start_date: last_first,
                        },
                    )
                }
            }
            CalendarKind::LastMonth {
                last_first,
                prev_first,
            } => {
                let p_start = day_start_ts_with_tz(tz, prev_first)
                    .unwrap_or(parent.display_start_ts - 30 * 86400);
                let p_end = parent.display_start_ts;
                let cur_days = days_in_month(last_first.year(), last_first.month());
                let prev_days = days_in_month(prev_first.year(), prev_first.month());
                current_calendar_days = Some(cur_days);
                compare_calendar_days = Some(prev_days);
                (
                    parent.display_start_ts,
                    parent.display_end_ts,
                    p_start,
                    p_end,
                    p_start,
                    p_end,
                    CompareAlignment::CalendarWallClock {
                        current_start_date: last_first,
                        compare_start_date: prev_first,
                    },
                )
            }
        }
    } else {
        // Rolling or CustomLocal/Explicit default: immediately preceding equal-length interval
        let cur_end_aligned = if parent.is_open_ended {
            floor_to(now_ts, 60).max(parent.display_start_ts)
        } else {
            parent.display_end_ts
        };
        let span = (cur_end_aligned - parent.display_start_ts).max(0);
        let rs = parent.display_start_ts - span;
        let re = parent.display_start_ts;
        (
            parent.display_start_ts,
            cur_end_aligned,
            rs,
            re,
            rs,
            re,
            CompareAlignment::FixedShift,
        )
    };

    // 2. If zoomed inside parent, clip reference period to the exact same relative position
    if let Some(z) = zoom {
        let z_start = z.start_ts.max(parent.display_start_ts);
        let z_end = z.end_ts.min(parent.display_end_ts);
        let rel_start = z_start - parent.display_start_ts;
        let rel_end = z_end - parent.display_start_ts;
        let ref_span = ref_disp_end - ref_disp_start;
        if rel_start >= ref_span || rel_end <= 0 {
            return Some(ResolvedCompareWindow {
                enabled: true,
                comparable: false,
                suspend_reason: Some("zoom_outside_compare_period".to_string()),
                common_tier: DataTier::Minute,
                alignment,
                current_comparable_start_ts: z_start,
                current_comparable_end_ts: z_start,
                compare_start_ts: ref_disp_start,
                compare_end_ts: ref_disp_start,
                compare_display_start_ts: ref_disp_start,
                compare_display_end_ts: ref_disp_end,
                current_has_partial_tail: false,
                boundary_trimmed: false,
                short_compare_month,
                current_calendar_days,
                compare_calendar_days,
                compare_label_kind: label_kind,
            });
        }
        let clipped_rel_end = rel_end.min(ref_span);
        cur_comp_start = z_start;
        cur_comp_end = (parent.display_start_ts + clipped_rel_end).min(cur_comp_end);
        ref_start = ref_disp_start + rel_start;
        ref_end = (ref_disp_start + clipped_rel_end).min(ref_end);
        ref_disp_start = ref_start;
        ref_disp_end = ref_end;
    }

    if cur_comp_end <= cur_comp_start || ref_end <= ref_start {
        return Some(ResolvedCompareWindow {
            enabled: true,
            comparable: false,
            suspend_reason: Some("empty_comparable_window".to_string()),
            common_tier: DataTier::Minute,
            alignment,
            current_comparable_start_ts: cur_comp_start,
            current_comparable_end_ts: cur_comp_start,
            compare_start_ts: ref_start,
            compare_end_ts: ref_start,
            compare_display_start_ts: ref_disp_start,
            compare_display_end_ts: ref_disp_end,
            current_has_partial_tail: false,
            boundary_trimmed: false,
            short_compare_month,
            current_calendar_days,
            compare_calendar_days,
            compare_label_kind: label_kind,
        });
    }

    // 3. Align both periods to the finest common retained granularity (never prorate coarse buckets!)
    let cur_finest = finest_retained_tier(
        cur_comp_start,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    let ref_finest = finest_retained_tier(
        ref_start,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    let common_tier = cur_finest.max(ref_finest);

    let mut boundary_trimmed = false;
    match common_tier {
        DataTier::Second | DataTier::Minute => {
            let cs = ceil_to(cur_comp_start, 60);
            let ce = floor_to(cur_comp_end, 60);
            let rs = ceil_to(ref_start, 60);
            let re = floor_to(ref_end, 60);
            if cs != cur_comp_start || ce != cur_comp_end || rs != ref_start || re != ref_end {
                boundary_trimmed = true;
            }
            cur_comp_start = cs;
            cur_comp_end = ce;
            ref_start = rs;
            ref_end = re;
        }
        DataTier::Hour => {
            let cs = ceil_to(cur_comp_start, 3600);
            let ce = floor_to(cur_comp_end, 3600);
            let rs = ceil_to(ref_start, 3600);
            let re = floor_to(ref_end, 3600);
            if cs != cur_comp_start || ce != cur_comp_end || rs != ref_start || re != ref_end {
                boundary_trimmed = true;
            }
            cur_comp_start = cs;
            cur_comp_end = ce;
            ref_start = rs;
            ref_end = re;
        }
        DataTier::Day => {
            // Complete local calendar days only (never prorate partial days)
            let (cur_s0, cur_s1) = day_bounds_with_tz(tz, cur_comp_start);
            let cs = if cur_comp_start == cur_s0 {
                cur_s0
            } else {
                cur_s1
            };
            let (cur_e0, _) = day_bounds_with_tz(tz, cur_comp_end);
            let ce = cur_e0;

            let (ref_s0, ref_s1) = day_bounds_with_tz(tz, ref_start);
            let rs = if ref_start == ref_s0 { ref_s0 } else { ref_s1 };
            let (ref_e0, _) = day_bounds_with_tz(tz, ref_end);
            let re = ref_e0;

            if cs != cur_comp_start || ce != cur_comp_end || rs != ref_start || re != ref_end {
                boundary_trimmed = true;
            }
            cur_comp_start = cs;
            cur_comp_end = ce;
            ref_start = rs;
            ref_end = re;
        }
    }

    let effective_cur_display_end = zoom
        .map(|z| z.end_ts.min(parent.display_end_ts))
        .unwrap_or(parent.display_end_ts);
    let current_has_partial_tail = cur_comp_end < effective_cur_display_end;

    if cur_comp_end <= cur_comp_start || ref_end <= ref_start {
        return Some(ResolvedCompareWindow {
            enabled: true,
            comparable: false,
            suspend_reason: Some("empty_comparable_window".to_string()),
            common_tier,
            alignment,
            current_comparable_start_ts: cur_comp_start,
            current_comparable_end_ts: cur_comp_start,
            compare_start_ts: ref_start,
            compare_end_ts: ref_start,
            compare_display_start_ts: ref_disp_start,
            compare_display_end_ts: ref_disp_end,
            current_has_partial_tail,
            boundary_trimmed,
            short_compare_month,
            current_calendar_days,
            compare_calendar_days,
            compare_label_kind: label_kind,
        });
    }

    Some(ResolvedCompareWindow {
        enabled: true,
        comparable: true,
        suspend_reason: None,
        common_tier,
        alignment,
        current_comparable_start_ts: cur_comp_start,
        current_comparable_end_ts: cur_comp_end,
        compare_start_ts: ref_start,
        compare_end_ts: ref_end,
        compare_display_start_ts: ref_disp_start,
        compare_display_end_ts: ref_disp_end,
        current_has_partial_tail,
        boundary_trimmed,
        short_compare_month,
        current_calendar_days,
        compare_calendar_days,
        compare_label_kind: label_kind,
    })
}

fn align_compare_buckets<T: CalendarTz>(
    tz: &T,
    cur_buckets: &[(i64, i64)],
    compare: &ResolvedCompareWindow,
    step_sec: i64,
    is_zoomed: bool,
) -> Vec<Option<(i64, i64)>> {
    if !compare.comparable {
        return vec![None; cur_buckets.len()];
    }

    let mut out = Vec::with_capacity(cur_buckets.len());

    match compare.alignment {
        CompareAlignment::CalendarWallClock {
            current_start_date,
            compare_start_date,
        } if !is_zoomed => {
            let mut seen_ref_starts: HashSet<i64> = HashSet::with_capacity(cur_buckets.len());
            for &(b_start, b_end) in cur_buckets {
                let eff_b_start = b_start.max(compare.current_comparable_start_ts);
                let eff_b_end = b_end.min(compare.current_comparable_end_ts);
                if eff_b_end <= eff_b_start {
                    out.push(None);
                    continue;
                }
                let local_dt = tz.local_datetime_at_ts(eff_b_start);
                let day_idx = (local_dt.date() - current_start_date).num_days();
                if day_idx < 0 {
                    out.push(None);
                    continue;
                }
                let target_date = compare_start_date + Duration::days(day_idx);
                if step_sec == 86400 {
                    let Some(rs) = day_start_ts_with_tz(tz, target_date) else {
                        out.push(None);
                        continue;
                    };
                    let re = target_date
                        .succ_opt()
                        .and_then(|d| day_start_ts_with_tz(tz, d))
                        .unwrap_or(rs + 86400)
                        .min(compare.compare_end_ts);
                    if rs >= compare.compare_start_ts && re > rs && seen_ref_starts.insert(rs) {
                        out.push(Some((rs, re)));
                    } else {
                        out.push(None);
                    }
                } else {
                    let eff_span = eff_b_end - eff_b_start;
                    let target_naive = target_date.and_time(local_dt.time());
                    let resolved = match tz.resolve_local_datetime(target_naive) {
                        LocalResult::Single((ts, _)) | LocalResult::Ambiguous((ts, _), _) => {
                            Some(ts)
                        }
                        // Nonexistent DST hour on compare day -> no interpolation!
                        LocalResult::None => None,
                    };
                    if let Some(rs) = resolved {
                        let re = (rs + eff_span).min(compare.compare_end_ts);
                        if rs >= compare.compare_start_ts && re > rs && seen_ref_starts.insert(rs) {
                            out.push(Some((rs, re)));
                        } else {
                            out.push(None);
                        }
                    } else {
                        out.push(None);
                    }
                }
            }
        }
        _ => {
            // Fixed-shift alignment (rolling / custom / zoom)
            let shift = compare.current_comparable_start_ts - compare.compare_start_ts;
            for &(b_start, b_end) in cur_buckets {
                let eff_b_start = b_start.max(compare.current_comparable_start_ts);
                let eff_b_end = b_end.min(compare.current_comparable_end_ts);
                if eff_b_end <= eff_b_start {
                    out.push(None);
                    continue;
                }
                let rs = (eff_b_start - shift).max(compare.compare_start_ts);
                let re = (eff_b_end - shift).min(compare.compare_end_ts);
                if re > rs {
                    out.push(Some((rs, re)));
                } else {
                    out.push(None);
                }
            }
        }
    }

    out
}

pub fn resolve_time_plan(
    intent: &RangeIntent,
    zoom: Option<ExplicitRange>,
    compare: &CompareConfig,
    anchor_ts: Option<i64>,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<ResolvedTimePlan, String> {
    let now_ts = anchor_ts.unwrap_or_else(|| chrono::Utc::now().timestamp());
    resolve_time_plan_with_tz(
        &SystemLocalTz,
        intent,
        zoom,
        compare,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    )
}

pub fn resolve_time_plan_with_tz<T: CalendarTz>(
    tz: &T,
    intent: &RangeIntent,
    zoom: Option<ExplicitRange>,
    compare: &CompareConfig,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<ResolvedTimePlan, String> {
    let parent = resolve_parent_bounds(tz, intent, now_ts)?;

    let (
        display_start_ts,
        display_end_ts,
        query_start_ts,
        query_end_ts,
        is_zoomed,
        is_fixed_history,
    ) = if let Some(z) = zoom {
        if z.end_ts <= z.start_ts {
            return Err("inverted_or_empty_zoom".to_string());
        }
        let zs = z.start_ts.max(parent.display_start_ts);
        let ze = z.end_ts.min(parent.display_end_ts);
        if ze <= zs {
            return Err("inverted_or_empty_zoom".to_string());
        }
        let touches_now = parent.is_open_ended && ze >= parent.display_end_ts;
        (
            zs,
            ze,
            zs,
            if touches_now { ze + 1 } else { ze },
            true,
            true,
        )
    } else {
        (
            parent.display_start_ts,
            parent.display_end_ts,
            parent.query_start_ts,
            parent.query_end_ts,
            false,
            parent.is_fixed_history,
        )
    };

    let native_data_tier = select_data_tier(
        query_start_ts,
        query_end_ts,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    let mut data_tier = native_data_tier;

    let resolved_compare = resolve_compare_window(
        tz,
        &parent,
        zoom,
        compare,
        now_ts,
        retention_minute_days,
        retention_hour_days,
        intent,
    );

    // When comparison is active & comparable, align chart step to be at least common_tier's minimum step
    // so both series live on the exact same granularity.
    let mut degraded_reason: Option<String> = None;
    if let Some(ref cmp) = resolved_compare {
        if cmp.comparable && cmp.common_tier > data_tier {
            data_tier = cmp.common_tier;
            degraded_reason = Some(format!(
                "aligned_to_compare_tier:{}",
                cmp.common_tier.as_str()
            ));
        }
    }

    let (step_sec, coarsened_for_bucket_cap) =
        select_chart_step(data_tier, display_end_ts - display_start_ts);
    if coarsened_for_bucket_cap && degraded_reason.is_none() {
        degraded_reason = Some("coarsened_for_bucket_cap".to_string());
    }

    let buckets = build_chart_buckets_with_tz(tz, query_start_ts, query_end_ts, step_sec);
    let compare_buckets = match resolved_compare {
        Some(ref cmp) => align_compare_buckets(tz, &buckets, cmp, step_sec, is_zoomed),
        None => Vec::new(),
    };

    let utc_offset_sec = tz.offset_at_ts(now_ts);
    let timezone_label = format_utc_offset(utc_offset_sec);

    Ok(ResolvedTimePlan {
        requested_start_ts: parent.requested_start_ts,
        requested_end_ts: parent.requested_end_ts,
        display_start_ts,
        display_end_ts,
        query_start_ts,
        query_end_ts,
        cutoff_ts: now_ts,
        utc_offset_sec,
        timezone_label,
        is_fixed_history,
        is_clipped_to_now: parent.is_clipped_to_now,
        is_zoomed,
        native_data_tier,
        data_tier,
        step_sec,
        coarsened_for_bucket_cap,
        degraded_reason,
        buckets,
        compare: resolved_compare,
        compare_buckets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic DST timezone mimicking America/New_York around spring-forward & fall-back:
    /// - Spring forward on 2025-03-09: 02:00..03:00 does not exist (-05:00 -> -04:00 at 07:00 UTC)
    /// - Fall back on 2025-11-02: 01:00..02:00 occurs twice (-04:00 -> -05:00 at 06:00 UTC)
    struct MockDstTz;

    const SPRING_UTC: i64 = 1_741_503_600; // 2025-03-09 07:00:00 UTC (02:00 EST -> 03:00 EDT)
    const FALL_UTC: i64 = 1_762_063_200; // 2025-11-02 06:00:00 UTC (02:00 EDT -> 01:00 EST)
    const EST: i32 = -5 * 3600;
    const EDT: i32 = -4 * 3600;

    impl CalendarTz for MockDstTz {
        fn offset_at_ts(&self, ts: i64) -> i32 {
            if (SPRING_UTC..FALL_UTC).contains(&ts) {
                EDT
            } else {
                EST
            }
        }

        fn local_datetime_at_ts(&self, ts: i64) -> NaiveDateTime {
            let off = self.offset_at_ts(ts);
            FixedTz(off).local_datetime_at_ts(ts)
        }

        fn resolve_local_datetime(&self, naive: NaiveDateTime) -> LocalResult<(i64, i32)> {
            let as_est = naive.and_utc().timestamp() - i64::from(EST);
            let as_edt = naive.and_utc().timestamp() - i64::from(EDT);
            let est_valid = self.offset_at_ts(as_est) == EST;
            let edt_valid = self.offset_at_ts(as_edt) == EDT;
            match (edt_valid, est_valid) {
                (true, true) => LocalResult::Ambiguous((as_edt, EDT), (as_est, EST)),
                (true, false) => LocalResult::Single((as_edt, EDT)),
                (false, true) => LocalResult::Single((as_est, EST)),
                (false, false) => LocalResult::None,
            }
        }
    }

    #[test]
    fn month_end_31st_and_leap_day_comparison_caps_to_common_days() {
        let tz = FixedTz(8 * 3600); // UTC+8
                                    // 2025-03-31 14:05:32 UTC+8 (non-leap year: Feb has 28 days)
        let now_naive = NaiveDate::from_ymd_opt(2025, 3, 31)
            .unwrap()
            .and_hms_opt(14, 5, 32)
            .unwrap();
        let LocalResult::Single((now_ts, _)) = tz.resolve_local_datetime(now_naive) else {
            panic!("expected single");
        };

        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Calendar {
                preset: "this_month".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            now_ts,
            7,
            90,
        )
        .unwrap();

        let cmp = plan.compare.as_ref().unwrap();
        assert!(cmp.comparable);
        assert!(cmp.short_compare_month);
        assert_eq!(cmp.current_calendar_days, Some(28));
        assert_eq!(cmp.compare_calendar_days, Some(28));
        assert!(cmp.current_has_partial_tail);
        // Comparable current ends at Mar 29 00:00 (28 full days)
        let mar_29 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 3, 29).unwrap()).unwrap();
        let feb_1 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 2, 1).unwrap()).unwrap();
        let mar_1 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 3, 1).unwrap()).unwrap();
        assert_eq!(cmp.current_comparable_end_ts, mar_29);
        assert_eq!(cmp.compare_start_ts, feb_1);
        assert_eq!(cmp.compare_end_ts, mar_1);

        // Leap year: 2024-03-31 vs Feb 2024 (29 days)
        let leap_now = NaiveDate::from_ymd_opt(2024, 3, 31)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let LocalResult::Single((leap_ts, _)) = tz.resolve_local_datetime(leap_now) else {
            panic!("expected single");
        };
        let leap_plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Calendar {
                preset: "this_month".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            leap_ts,
            7,
            90,
        )
        .unwrap();
        let leap_cmp = leap_plan.compare.as_ref().unwrap();
        assert!(leap_cmp.short_compare_month);
        assert_eq!(leap_cmp.current_calendar_days, Some(29));
        assert_eq!(leap_cmp.compare_calendar_days, Some(29));
    }

    #[test]
    fn dst_23h_and_25h_days_and_ambiguous_nonexistent_local_times() {
        // 1. 23h spring-forward day (2025-03-09)
        let d_spring = NaiveDate::from_ymd_opt(2025, 3, 9).unwrap();
        let d_after_spring = NaiveDate::from_ymd_opt(2025, 3, 10).unwrap();
        let s0 = day_start_ts_with_tz(&MockDstTz, d_spring).unwrap();
        let s1 = day_start_ts_with_tz(&MockDstTz, d_after_spring).unwrap();
        assert_eq!(s1 - s0, 23 * 3600);

        // Nonexistent 02:30 on spring-forward day
        let bad = validate_custom_local_range_with_tz(
            &MockDstTz,
            "2025-03-09",
            Some("02:30"),
            None,
            "2025-03-09",
            Some("05:00"),
            None,
            s1 + 3600,
        );
        assert!(!bad.ok);
        assert_eq!(bad.error_code.as_deref(), Some("nonexistent_local_time"));
        assert_eq!(bad.suggested_start_time.as_deref(), Some("03:00"));

        // 2. 25h fall-back day (2025-11-02)
        let d_fall = NaiveDate::from_ymd_opt(2025, 11, 2).unwrap();
        let d_after_fall = NaiveDate::from_ymd_opt(2025, 11, 3).unwrap();
        let f0 = day_start_ts_with_tz(&MockDstTz, d_fall).unwrap();
        let f1 = day_start_ts_with_tz(&MockDstTz, d_after_fall).unwrap();
        assert_eq!(f1 - f0, 25 * 3600);

        // Ambiguous 01:30 on fall-back day without offset returns two candidates
        let ambig = validate_custom_local_range_with_tz(
            &MockDstTz,
            "2025-11-02",
            Some("01:30"),
            None,
            "2025-11-02",
            Some("04:00"),
            None,
            f1 + 3600,
        );
        assert!(!ambig.ok);
        assert_eq!(ambig.error_code.as_deref(), Some("ambiguous_local_time"));
        assert_eq!(ambig.start_offset_candidates.len(), 2);

        // Picking explicit EDT (-4h) resolves cleanly
        let resolved = validate_custom_local_range_with_tz(
            &MockDstTz,
            "2025-11-02",
            Some("01:30"),
            Some(EDT),
            "2025-11-02",
            Some("04:00"),
            None,
            f1 + 3600,
        );
        assert!(resolved.ok);
        assert_eq!(
            resolved.end_ts.unwrap() - resolved.start_ts.unwrap(),
            3 * 3600 + 1800 // 01:30 EDT -> 04:00 EST is 3.5 real hours!
        );

        // 3. Calendar alignment: 2025-03-10 comparing with spring-forward 2025-03-09
        // Bucket 02:00 on Mar 10 has no 02:00 on Mar 09 -> must map to None (no interpolation!)
        let mar10_noon = s1 + 12 * 3600;
        let plan = resolve_time_plan_with_tz(
            &MockDstTz,
            &RangeIntent::Calendar {
                preset: "today".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            mar10_noon,
            7,
            90,
        )
        .unwrap();
        let mar10_2am = s1 + 2 * 3600;
        let idx = plan
            .buckets
            .iter()
            .position(|&(bs, _)| bs == mar10_2am)
            .expect("02:00 bucket on Mar 10");
        assert_eq!(
            plan.compare_buckets[idx], None,
            "missing DST hour on compare day must not interpolate"
        );
    }

    #[test]
    fn half_hour_timezone_and_zoom_outside_compare_period() {
        let ist = FixedTz(5 * 3600 + 1800); // UTC+5:30
        let now_naive = NaiveDate::from_ymd_opt(2025, 3, 30)
            .unwrap()
            .and_hms_opt(14, 15, 0)
            .unwrap();
        let LocalResult::Single((now_ts, _)) = ist.resolve_local_datetime(now_naive) else {
            panic!();
        };

        // Zoom into Mar 29..Mar 30 inside ThisMonth comparing against Feb (only 28 days)
        let mar_29 =
            day_start_ts_with_tz(&ist, NaiveDate::from_ymd_opt(2025, 3, 29).unwrap()).unwrap();
        let mar_30 =
            day_start_ts_with_tz(&ist, NaiveDate::from_ymd_opt(2025, 3, 30).unwrap()).unwrap();
        let plan = resolve_time_plan_with_tz(
            &ist,
            &RangeIntent::Calendar {
                preset: "this_month".to_string(),
            },
            Some(ExplicitRange {
                start_ts: mar_29,
                end_ts: mar_30,
            }),
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            now_ts,
            7,
            90,
        )
        .unwrap();

        let cmp = plan.compare.as_ref().unwrap();
        assert!(!cmp.comparable);
        assert_eq!(
            cmp.suspend_reason.as_deref(),
            Some("zoom_outside_compare_period")
        );
        assert_eq!(plan.timezone_label, "UTC+05:30");
    }

    #[test]
    fn bucket_cap_never_exceeds_720_and_validation_rejects_future_or_inverted() {
        let tz = FixedTz(0);
        let now_ts = 1_750_000_000i64;
        // 3-year span -> coarsened to weekly buckets <= 720
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Explicit {
                start_ts: now_ts - 3 * 365 * 86400,
                end_ts: now_ts,
            },
            None,
            &CompareConfig::default(),
            now_ts,
            7,
            90,
        )
        .unwrap();
        assert!(plan.buckets.len() <= MAX_CHART_BUCKETS + 4);
        assert!(plan.coarsened_for_bucket_cap);

        // Future start rejected
        let future = validate_custom_local_range_with_tz(
            &tz,
            "2099-01-01",
            None,
            None,
            "2099-01-02",
            None,
            None,
            now_ts,
        );
        assert!(!future.ok);
        assert_eq!(future.error_code.as_deref(), Some("future_start"));

        // Inverted rejected
        let inv = validate_custom_local_range_with_tz(
            &tz,
            "2025-05-10",
            Some("12:00"),
            None,
            "2025-05-10",
            Some("11:00"),
            None,
            now_ts,
        );
        assert!(!inv.ok);
        assert_eq!(inv.error_code.as_deref(), Some("inverted_or_empty_range"));
    }

    #[test]
    fn utc8_6h_and_ist_1h_calendar_alignment_preserves_first_bucket_without_shift() {
        // 1. UTC+8 this_month (2025-03-31 14:00) -> step_sec = 21600 (6h), bucket 0 starts at Feb 28 20:00 UTC+8
        let utc8 = FixedTz(8 * 3600);
        let LocalResult::Single((now_ts, _)) = utc8.resolve_local_datetime(
            NaiveDate::from_ymd_opt(2025, 3, 31)
                .unwrap()
                .and_hms_opt(14, 0, 0)
                .unwrap(),
        ) else {
            panic!();
        };
        let plan = resolve_time_plan_with_tz(
            &utc8,
            &RangeIntent::Calendar {
                preset: "this_month".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            now_ts,
            7,
            90,
        )
        .unwrap();
        assert_eq!(plan.step_sec, 21600);
        let feb_1 =
            day_start_ts_with_tz(&utc8, NaiveDate::from_ymd_opt(2025, 2, 1).unwrap()).unwrap();
        assert_eq!(
            plan.compare_buckets[0],
            Some((feb_1, feb_1 + 2 * 3600)),
            "first 6h bucket in UTC+8 must not be dropped"
        );
        assert_eq!(
            plan.compare_buckets[1],
            Some((feb_1 + 2 * 3600, feb_1 + 8 * 3600)),
            "second 6h bucket must remain contiguous with first"
        );

        // 2. UTC+5:30 this_week (2025-03-12 12:00 IST) -> step_sec = 3600 (1h), bucket 0 starts at Sun 23:30 IST
        let ist = FixedTz(5 * 3600 + 1800);
        let LocalResult::Single((ist_now, _)) = ist.resolve_local_datetime(
            NaiveDate::from_ymd_opt(2025, 3, 12)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        ) else {
            panic!();
        };
        let prev_mon =
            day_start_ts_with_tz(&ist, NaiveDate::from_ymd_opt(2025, 3, 3).unwrap()).unwrap();

        // 2a. Minute retention covers last week (14d) -> common_tier = Minute, bucket 0 maps to 00:00..00:30 IST
        let ist_plan_min = resolve_time_plan_with_tz(
            &ist,
            &RangeIntent::Calendar {
                preset: "this_week".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            ist_now,
            14,
            90,
        )
        .unwrap();
        assert_eq!(ist_plan_min.step_sec, 3600);
        assert_eq!(
            ist_plan_min.compare_buckets[0],
            Some((prev_mon, prev_mon + 1800)),
            "first 1h bucket in UTC+5:30 must map to 00:00..00:30 IST"
        );
        assert_eq!(
            ist_plan_min.compare_buckets[1],
            Some((prev_mon + 1800, prev_mon + 5400)),
            "second 1h bucket in UTC+5:30 must not shift by 30m"
        );

        // 2b. 7d minute retention -> common_tier = Hour trims partial 00:00..00:30 edge, bucket 1 maps cleanly to 00:30..01:30 IST
        let ist_plan_hr = resolve_time_plan_with_tz(
            &ist,
            &RangeIntent::Calendar {
                preset: "this_week".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            ist_now,
            7,
            90,
        )
        .unwrap();
        assert_eq!(ist_plan_hr.step_sec, 3600);
        assert!(ist_plan_hr.compare.as_ref().unwrap().boundary_trimmed);
        assert_eq!(ist_plan_hr.compare_buckets[0], None);
        assert_eq!(
            ist_plan_hr.compare_buckets[1],
            Some((prev_mon + 1800, prev_mon + 5400)),
        );
    }

    #[test]
    fn dst_fallback_25h_day_does_not_duplicate_repeated_hour() {
        let d_fall = NaiveDate::from_ymd_opt(2025, 11, 2).unwrap();
        let d_prev = NaiveDate::from_ymd_opt(2025, 11, 1).unwrap();
        let f0 = day_start_ts_with_tz(&MockDstTz, d_fall).unwrap();
        let p0 = day_start_ts_with_tz(&MockDstTz, d_prev).unwrap();

        // Compare full 25h fall-back day (yesterday = 2025-11-02) against 24h normal day (2025-11-01)
        let nov3_noon =
            day_start_ts_with_tz(&MockDstTz, NaiveDate::from_ymd_opt(2025, 11, 3).unwrap())
                .unwrap()
                + 12 * 3600;
        let plan = resolve_time_plan_with_tz(
            &MockDstTz,
            &RangeIntent::Calendar {
                preset: "yesterday".to_string(),
            },
            None,
            &CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            nov3_noon,
            7,
            90,
        )
        .unwrap();
        // 25h span > 24h -> step_sec = 3600 (1h)
        assert_eq!(plan.step_sec, 3600);
        let first_1am = f0 + 3600; // 01:00 EDT
        let second_1am = f0 + 2 * 3600; // 01:00 EST (repeated wall-clock hour)
        let idx1 = plan
            .buckets
            .iter()
            .position(|&(bs, _)| bs == first_1am)
            .unwrap();
        let idx2 = plan
            .buckets
            .iter()
            .position(|&(bs, _)| bs == second_1am)
            .unwrap();
        assert_eq!(plan.compare_buckets[idx1], Some((p0 + 3600, p0 + 7200)));
        assert_eq!(
            plan.compare_buckets[idx2], None,
            "second 01:00 on 25h fall-back day must not duplicate compare day's 01:00"
        );
    }

    #[test]
    fn custom_local_clipped_to_now_preserves_unclipped_requested_end_ts() {
        let tz = FixedTz(8 * 3600);
        let LocalResult::Single((now_ts, _)) = tz.resolve_local_datetime(
            NaiveDate::from_ymd_opt(2025, 6, 15)
                .unwrap()
                .and_hms_opt(10, 30, 0)
                .unwrap(),
        ) else {
            panic!();
        };
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::CustomLocal {
                start_date: "2025-06-15".to_string(),
                start_time: Some("00:00".to_string()),
                start_utc_offset_sec: None,
                end_date: "2025-06-15".to_string(),
                end_time: None, // whole day -> exclusive end is 2025-06-16 00:00 (> now)
                end_utc_offset_sec: None,
            },
            None,
            &CompareConfig::default(),
            now_ts,
            7,
            90,
        )
        .unwrap();
        let jun_16 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 6, 16).unwrap()).unwrap();
        assert!(plan.is_clipped_to_now);
        assert_eq!(plan.display_end_ts, now_ts);
        assert_eq!(plan.requested_end_ts, jun_16);
    }

    #[test]
    fn rolling_6h_and_12h_presets_resolve_buckets_and_compare_windows() {
        let tz = FixedTz(8 * 3600);
        let LocalResult::Single((now_ts, _)) = tz.resolve_local_datetime(
            NaiveDate::from_ymd_opt(2025, 6, 15)
                .unwrap()
                .and_hms_opt(18, 25, 30)
                .unwrap(),
        ) else {
            panic!();
        };
        let cur_min = floor_to(now_ts, 60);

        for (preset, span_sec, expected_step) in [("6h", 6 * 3600, 300), ("12h", 12 * 3600, 900)] {
            let plan = resolve_time_plan_with_tz(
                &tz,
                &RangeIntent::Rolling {
                    preset: preset.to_string(),
                },
                None,
                &CompareConfig {
                    mode: "previous_period".to_string(),
                    ..Default::default()
                },
                now_ts,
                7,
                90,
            )
            .unwrap();
            assert_eq!(plan.display_start_ts, cur_min - (span_sec - 60));
            assert_eq!(plan.display_end_ts, now_ts);
            assert_eq!(plan.step_sec, expected_step);
            let cmp = plan.compare.expect("compare enabled");
            assert!(cmp.comparable);
            assert_eq!(cmp.compare_end_ts, plan.display_start_ts);
            assert_eq!(cmp.compare_end_ts - cmp.compare_start_ts, span_sec - 60);
        }
    }
}
