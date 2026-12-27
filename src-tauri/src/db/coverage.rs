use crate::db::rollup::local_day_bounds;
use crate::db::time_range::DataTier;
use rusqlite::{params, Connection, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

pub const MAX_PENDING_COVERAGE_SEGMENTS: usize = 256;
pub const COVERAGE_DETAIL_RETENTION_DAYS: i64 = 90;
pub const MAX_DETAIL_SEGMENTS_RETURNED: usize = 64;
const MAX_GAPS_RETURNED: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    Active,
    Paused,
    Disconnected,
    Partial,
    Unknown,
    Estimated,
}

impl CoverageState {
    pub fn to_code(self) -> i32 {
        match self {
            CoverageState::Active => 1,
            CoverageState::Paused => 2,
            CoverageState::Disconnected => 3,
            CoverageState::Partial => 4,
            CoverageState::Unknown => 5,
            CoverageState::Estimated => 6,
        }
    }

    pub fn from_code(code: i32) -> Self {
        match code {
            1 => CoverageState::Active,
            2 => CoverageState::Paused,
            3 => CoverageState::Disconnected,
            4 => CoverageState::Partial,
            6 => CoverageState::Estimated,
            _ => CoverageState::Unknown,
        }
    }

    /// Higher priority wins when overlapping segments occur (e.g. verified > legacy estimated).
    fn priority(self) -> u8 {
        match self {
            CoverageState::Active => 6,
            CoverageState::Partial => 5,
            CoverageState::Paused => 4,
            CoverageState::Disconnected => 3,
            CoverageState::Estimated => 2,
            CoverageState::Unknown => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketCoverageState {
    Collected,
    Estimated,
    Partial,
    Uncollected,
    Unknown,
    Future,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageSegmentRecord {
    pub start_ts: i64,
    pub end_ts: i64,
    pub state: CoverageState,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct OpenCoverageSegment {
    pub start_ts: i64,
    pub end_ts: i64,
    pub state: CoverageState,
    pub reason: String,
    pub persisted_row_id: Option<i64>,
    pub persisted_end_ts: i64,
}

/// Lightweight read-only snapshot shared with foreground query threads.
/// Updated only on state transitions or flushes; live frame progression updates an AtomicI64.
#[derive(Debug, Clone, Default)]
pub struct LiveCoverageSnapshot {
    pub pending: Vec<CoverageSegmentRecord>,
    pub open: Option<CoverageSegmentRecord>,
}

/// Collector-owned coverage state tracker. Zero allocations and zero locks on steady 1 Hz frames.
#[derive(Debug, Default)]
pub struct CoverageRecorder {
    open: Option<OpenCoverageSegment>,
    pending_closed: VecDeque<CoverageSegmentRecord>,
    last_jitter_ts: Option<i64>,
}

impl CoverageRecorder {
    pub fn has_unflushed_transitions(&self) -> bool {
        !self.pending_closed.is_empty()
    }

    pub fn open_is_active(&self) -> bool {
        matches!(
            self.open.as_ref().map(|s| s.state),
            Some(CoverageState::Active | CoverageState::Partial)
        )
    }

    /// Records a healthy collector frame at `tick_ts`.
    /// Returns `true` if a state transition occurred (caller should publish `LiveCoverageSnapshot`).
    pub fn on_valid_frame(&mut self, tick_ts: i64) -> bool {
        let Some(ref mut cur) = self.open else {
            self.open = Some(OpenCoverageSegment {
                start_ts: tick_ts,
                end_ts: tick_ts,
                state: CoverageState::Active,
                reason: String::new(),
                persisted_row_id: None,
                persisted_end_ts: 0,
            });
            return true;
        };

        if !matches!(cur.state, CoverageState::Active | CoverageState::Partial) {
            self.close_open_at(tick_ts);
            self.open = Some(OpenCoverageSegment {
                start_ts: tick_ts,
                end_ts: tick_ts,
                state: CoverageState::Active,
                reason: String::new(),
                persisted_row_id: None,
                persisted_end_ts: 0,
            });
            return true;
        }

        let gap = tick_ts - cur.end_ts;
        if gap < -2 {
            // Backward wall-clock jump: seal current segment at its last verified ts and restart
            let prev_end = cur.end_ts;
            self.close_open_at(prev_end);
            self.push_closed(CoverageSegmentRecord {
                start_ts: tick_ts.min(prev_end),
                end_ts: tick_ts.max(prev_end),
                state: CoverageState::Unknown,
                reason: "clock_jump".to_string(),
            });
            self.open = Some(OpenCoverageSegment {
                start_ts: tick_ts,
                end_ts: tick_ts,
                state: CoverageState::Active,
                reason: String::new(),
                persisted_row_id: None,
                persisted_end_ts: 0,
            });
            return true;
        }

        if gap > 15 {
            // Substantial sampling gap (e.g. macOS sleep/wake or stalled controller)
            let prev_end = cur.end_ts;
            self.close_open_at(prev_end);
            self.push_closed(CoverageSegmentRecord {
                start_ts: prev_end,
                end_ts: tick_ts,
                state: CoverageState::Unknown,
                reason: "sampling_gap".to_string(),
            });
            self.open = Some(OpenCoverageSegment {
                start_ts: tick_ts,
                end_ts: tick_ts,
                state: CoverageState::Active,
                reason: String::new(),
                persisted_row_id: None,
                persisted_end_ts: 0,
            });
            return true;
        }

        if gap > 5 {
            // Moderate jitter (6..=15s): coalesce continuous flapping into Partial
            let repeated_jitter = self.last_jitter_ts.is_some_and(|prev| tick_ts - prev <= 60);
            self.last_jitter_ts = Some(tick_ts);
            if repeated_jitter && cur.state == CoverageState::Partial {
                cur.end_ts = tick_ts;
                return false;
            }
            let prev_end = cur.end_ts;
            self.close_open_at(prev_end);
            if repeated_jitter {
                self.open = Some(OpenCoverageSegment {
                    start_ts: prev_end,
                    end_ts: tick_ts,
                    state: CoverageState::Partial,
                    reason: "jitter".to_string(),
                    persisted_row_id: None,
                    persisted_end_ts: 0,
                });
            } else {
                self.push_closed(CoverageSegmentRecord {
                    start_ts: prev_end,
                    end_ts: tick_ts,
                    state: CoverageState::Partial,
                    reason: "jitter".to_string(),
                });
                self.open = Some(OpenCoverageSegment {
                    start_ts: tick_ts,
                    end_ts: tick_ts,
                    state: CoverageState::Active,
                    reason: String::new(),
                    persisted_row_id: None,
                    persisted_end_ts: 0,
                });
            }
            return true;
        }

        // Healthy 1 Hz continuation
        if cur.state == CoverageState::Partial
            && self.last_jitter_ts.is_some_and(|prev| tick_ts - prev > 60)
        {
            // Jitter subsided -> transition cleanly back to Active
            let prev_end = cur.end_ts;
            self.close_open_at(prev_end);
            self.open = Some(OpenCoverageSegment {
                start_ts: prev_end,
                end_ts: tick_ts,
                state: CoverageState::Active,
                reason: String::new(),
                persisted_row_id: None,
                persisted_end_ts: 0,
            });
            return true;
        }

        if tick_ts > cur.end_ts {
            cur.end_ts = tick_ts;
        }
        false
    }

    pub fn on_paused(&mut self, now_ts: i64) {
        if let Some(ref cur) = self.open {
            if cur.state == CoverageState::Paused {
                return;
            }
            let close_ts = if matches!(cur.state, CoverageState::Active | CoverageState::Partial) {
                cur.end_ts.min(now_ts)
            } else {
                now_ts
            };
            self.close_open_at(close_ts);
        }
        self.open = Some(OpenCoverageSegment {
            start_ts: now_ts,
            end_ts: now_ts,
            state: CoverageState::Paused,
            reason: "paused".to_string(),
            persisted_row_id: None,
            persisted_end_ts: 0,
        });
    }

    pub fn on_resumed(&mut self, now_ts: i64) {
        if let Some(ref cur) = self.open {
            if cur.state == CoverageState::Paused {
                self.close_open_at(now_ts);
            }
        }
    }

    pub fn on_disconnected(&mut self, now_ts: i64, reason: &str) {
        if let Some(ref cur) = self.open {
            if cur.state == CoverageState::Disconnected {
                return;
            }
            let close_ts = if matches!(cur.state, CoverageState::Active | CoverageState::Partial) {
                cur.end_ts.min(now_ts)
            } else {
                now_ts
            };
            self.close_open_at(close_ts);
        }
        self.open = Some(OpenCoverageSegment {
            start_ts: now_ts,
            end_ts: now_ts,
            state: CoverageState::Disconnected,
            reason: reason.to_string(),
            persisted_row_id: None,
            persisted_end_ts: 0,
        });
    }

    pub fn on_shutdown(&mut self, now_ts: i64) {
        if let Some(ref cur) = self.open {
            let close_ts = if matches!(cur.state, CoverageState::Active | CoverageState::Partial) {
                // Never claim unverified seconds after the last observed frame
                cur.end_ts
            } else {
                now_ts.max(cur.end_ts)
            };
            self.close_open_at(close_ts);
        }
    }

    fn close_open_at(&mut self, close_ts: i64) {
        if let Some(mut open) = self.open.take() {
            let end_ts = close_ts.max(open.end_ts);
            // If this segment was already inserted in-place, push a tiny finalization record
            // only if end_ts advanced beyond what was persisted (or if never persisted).
            if open.persisted_row_id.is_some() {
                if end_ts > open.persisted_end_ts {
                    open.start_ts = open.persisted_end_ts;
                    open.end_ts = end_ts;
                    self.push_closed(CoverageSegmentRecord {
                        start_ts: open.start_ts,
                        end_ts: open.end_ts,
                        state: open.state,
                        reason: open.reason,
                    });
                }
            } else if end_ts > open.start_ts
                || matches!(open.state, CoverageState::Active | CoverageState::Partial)
            {
                let eff_end = if end_ts == open.start_ts {
                    open.start_ts + 1
                } else {
                    end_ts
                };
                self.push_closed(CoverageSegmentRecord {
                    start_ts: open.start_ts,
                    end_ts: eff_end,
                    state: open.state,
                    reason: open.reason,
                });
            }
        }
    }

    fn push_closed(&mut self, seg: CoverageSegmentRecord) {
        if seg.end_ts <= seg.start_ts {
            return;
        }
        if let Some(last) = self.pending_closed.back_mut() {
            if last.state == seg.state
                && last.reason == seg.reason
                && seg.start_ts <= last.end_ts + 1
            {
                last.end_ts = last.end_ts.max(seg.end_ts);
                return;
            }
        }
        if self.pending_closed.len() >= MAX_PENDING_COVERAGE_SEGMENTS {
            // Bounded queue overflow protection: collapse oldest half into a single Unknown segment
            let collapse_count = MAX_PENDING_COVERAGE_SEGMENTS / 2;
            let mut min_s = i64::MAX;
            let mut max_e = i64::MIN;
            for _ in 0..collapse_count {
                if let Some(old) = self.pending_closed.pop_front() {
                    min_s = min_s.min(old.start_ts);
                    max_e = max_e.max(old.end_ts);
                }
            }
            if min_s < max_e {
                self.pending_closed.push_front(CoverageSegmentRecord {
                    start_ts: min_s,
                    end_ts: max_e,
                    state: CoverageState::Unknown,
                    reason: "overflow".to_string(),
                });
            }
        }
        self.pending_closed.push_back(seg);
    }

    pub fn export_snapshot(&self) -> LiveCoverageSnapshot {
        LiveCoverageSnapshot {
            pending: self.pending_closed.iter().cloned().collect(),
            open: self.open.as_ref().map(|o| CoverageSegmentRecord {
                start_ts: o.start_ts,
                end_ts: o.end_ts.max(o.start_ts + 1),
                state: o.state,
                reason: o.reason.clone(),
            }),
        }
    }

    /// Writes pending closed segments and upserts the currently open segment inside an existing
    /// SQLite transaction. Call `commit_flushed` ONLY after `tx.commit()` succeeds!
    pub fn stage_flush_in_tx(
        &self,
        tx: &Transaction<'_>,
        now_ts: i64,
    ) -> Result<CoverageFlushReceipt, String> {
        let mut insert_stmt = tx
            .prepare_cached(
                "INSERT INTO coverage_segments (start_ts, end_ts, state, reason)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(|e| e.to_string())?;

        for seg in &self.pending_closed {
            insert_stmt
                .execute(params![
                    seg.start_ts,
                    seg.end_ts,
                    seg.state.to_code(),
                    seg.reason
                ])
                .map_err(|e| e.to_string())?;
        }

        let mut open_row_id = None;
        let mut open_persisted_end = 0i64;

        if let Some(ref open) = self.open {
            let write_end = if matches!(open.state, CoverageState::Active | CoverageState::Partial)
            {
                open.end_ts.max(open.start_ts + 1)
            } else {
                now_ts.max(open.end_ts).max(open.start_ts + 1)
            };

            if let Some(row_id) = open.persisted_row_id {
                if write_end > open.persisted_end_ts {
                    tx.execute(
                        "UPDATE coverage_segments SET end_ts = ?1 WHERE id = ?2 AND end_ts < ?1",
                        params![write_end, row_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
                open_row_id = Some(row_id);
                open_persisted_end = write_end.max(open.persisted_end_ts);
            } else {
                insert_stmt
                    .execute(params![
                        open.start_ts,
                        write_end,
                        open.state.to_code(),
                        open.reason
                    ])
                    .map_err(|e| e.to_string())?;
                open_row_id = Some(tx.last_insert_rowid());
                open_persisted_end = write_end;
            }
        }

        Ok(CoverageFlushReceipt {
            flushed_pending_count: self.pending_closed.len(),
            open_row_id,
            open_persisted_end,
        })
    }

    pub fn commit_flushed(&mut self, receipt: CoverageFlushReceipt) {
        for _ in 0..receipt.flushed_pending_count {
            self.pending_closed.pop_front();
        }
        if let Some(ref mut open) = self.open {
            if let Some(row_id) = receipt.open_row_id {
                open.persisted_row_id = Some(row_id);
                open.persisted_end_ts = receipt.open_persisted_end;
            }
        }
    }
}

pub struct CoverageFlushReceipt {
    flushed_pending_count: usize,
    open_row_id: Option<i64>,
    open_persisted_end: i64,
}

/// Rolls up detailed `coverage_segments` older than 90 days into `coverage_daily` and prunes them.
/// Invoked inside the existing `run_periodic_rollup_and_gc` transaction (zero extra timers).
pub fn rollup_and_prune_coverage_in_tx<F>(
    tx: &Transaction<'_>,
    now_ts: i64,
    day_bounds: F,
) -> Result<(), String>
where
    F: Fn(i64) -> (i64, i64),
{
    let raw_cutoff = now_ts - COVERAGE_DETAIL_RETENTION_DAYS * 86400;
    let (cutoff_day_ts, _) = day_bounds(raw_cutoff);

    let old_segments: Vec<CoverageSegmentRecord> = {
        let mut stmt = tx
            .prepare_cached(
                "SELECT start_ts, end_ts, state, reason
                 FROM coverage_segments
                 WHERE start_ts < ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![cutoff_day_ts], |r| {
                Ok(CoverageSegmentRecord {
                    start_ts: r.get(0)?,
                    end_ts: r.get(1)?,
                    state: CoverageState::from_code(r.get(2)?),
                    reason: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };

    if old_segments.is_empty() {
        return Ok(());
    }

    // Group clipped segments by local calendar day
    let mut days_map: BTreeMap<i64, (i64, Vec<CoverageSegmentRecord>)> = BTreeMap::new();
    for seg in old_segments {
        let s = seg.start_ts;
        let e = seg.end_ts.min(cutoff_day_ts);
        if e <= s {
            continue;
        }
        let mut cur = s;
        while cur < e {
            let (d_start, d_end) = day_bounds(cur);
            if d_end <= d_start {
                break;
            }
            let slice_end = e.min(d_end);
            days_map
                .entry(d_start)
                .or_insert_with(|| (d_end, Vec::new()))
                .1
                .push(CoverageSegmentRecord {
                    start_ts: cur,
                    end_ts: slice_end,
                    state: seg.state,
                    reason: seg.reason.clone(),
                });
            cur = slice_end;
        }
    }

    let mut upsert_stmt = tx
        .prepare_cached(
            "INSERT INTO coverage_daily
             (day_ts, active_sec, estimated_sec, paused_sec, disconnected_sec, partial_sec, unknown_sec, quality_flag)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(day_ts) DO UPDATE SET
               active_sec = MAX(active_sec, excluded.active_sec),
               estimated_sec = MAX(estimated_sec, excluded.estimated_sec),
               paused_sec = MAX(paused_sec, excluded.paused_sec),
               disconnected_sec = MAX(disconnected_sec, excluded.disconnected_sec),
               partial_sec = MAX(partial_sec, excluded.partial_sec),
               unknown_sec = excluded.unknown_sec,
               quality_flag = excluded.quality_flag",
        )
        .map_err(|e| e.to_string())?;

    for (day_ts, (day_end, segs)) in days_map {
        let resolved = resolve_intervals(&segs, day_ts, day_end);
        let totals = summarize_resolved_intervals(&resolved, day_ts, day_end);
        let flag = classify_quality(&totals);
        upsert_stmt
            .execute(params![
                day_ts,
                totals.active_sec as i64,
                totals.estimated_sec as i64,
                totals.paused_sec as i64,
                totals.disconnected_sec as i64,
                totals.partial_sec as i64,
                totals.unknown_sec as i64,
                flag,
            ])
            .map_err(|e| e.to_string())?;
    }

    tx.execute(
        "DELETE FROM coverage_segments WHERE end_ts <= ?1",
        params![cutoff_day_ts],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE coverage_segments SET start_ts = ?1 WHERE start_ts < ?1 AND end_ts > ?1",
        params![cutoff_day_ts],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageDetailSegment {
    pub start_ts: i64,
    pub end_ts: i64,
    pub state: CoverageState,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageGap {
    start_ts: i64,
    end_ts: i64,
    reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageGapDetails {
    total_count: usize,
    items: Vec<CoverageGap>,
}

// Chart segments include collected time. Count and bound the gap list separately
// when those segments are truncated, including a gap that crosses the cutoff.
fn gap_details(resolved: &[CoverageSegmentRecord]) -> CoverageGapDetails {
    let mut items = Vec::<CoverageGap>::new();
    let mut total_count = 0;
    let mut last_end = None;
    for seg in resolved {
        if seg.end_ts <= seg.start_ts
            || matches!(
                seg.state,
                CoverageState::Active | CoverageState::Partial | CoverageState::Estimated
            )
        {
            continue;
        }
        if last_end != Some(seg.start_ts) {
            total_count += 1;
            if total_count <= MAX_GAPS_RETURNED {
                items.push(CoverageGap {
                    start_ts: seg.start_ts,
                    end_ts: seg.end_ts,
                    reasons: Vec::new(),
                });
            }
        }
        last_end = Some(seg.end_ts);
        if total_count > MAX_GAPS_RETURNED {
            continue;
        }
        let gap = &mut items[total_count - 1];
        gap.end_ts = seg.end_ts;
        let reason = match seg.reason.trim() {
            "" | "unknown" => match seg.state {
                CoverageState::Paused => "paused",
                CoverageState::Disconnected => "disconnected",
                _ => continue,
            },
            reason => reason,
        };
        if !gap.reasons.iter().any(|s| s == reason) {
            gap.reasons.push(reason.to_owned());
        }
    }
    CoverageGapDetails { total_count, items }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageSummaryDto {
    pub total_sec: u64,
    pub active_sec: u64,
    pub estimated_sec: u64,
    pub partial_sec: u64,
    pub paused_sec: u64,
    pub disconnected_sec: u64,
    pub missing_sec: u64,
    pub unknown_sec: u64,
    pub credible_for_compare: bool,
    /// "exact" | "hour_archived" | "day_archived"
    pub archived_precision: String,
    /// "complete" | "partial" | "estimated" | "uncollected" | "unknown" | "waiting"
    pub quality: String,
    pub segments: Vec<CoverageDetailSegment>,
    pub segments_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_details: Option<CoverageGapDetails>,
}

#[derive(Debug, Clone)]
pub struct EvaluatedCoverage {
    pub summary: CoverageSummaryDto,
    pub bucket_states: Vec<BucketCoverageState>,
    pub bucket_reasons: Vec<Option<String>>,
}

#[derive(Debug, Default)]
struct IntervalTotals {
    total_sec: u64,
    active_sec: u64,
    estimated_sec: u64,
    partial_sec: u64,
    paused_sec: u64,
    disconnected_sec: u64,
    unknown_sec: u64,
}

/// Exact coordinate-compression interval merger: guarantees zero overlap / zero double-counting.
fn resolve_intervals(
    raw: &[CoverageSegmentRecord],
    clip_start: i64,
    clip_end: i64,
) -> Vec<CoverageSegmentRecord> {
    if clip_end <= clip_start {
        return Vec::new();
    }

    let mut clipped: Vec<&CoverageSegmentRecord> = Vec::new();
    let mut coords: Vec<i64> = Vec::with_capacity(raw.len() * 2 + 2);
    coords.push(clip_start);
    coords.push(clip_end);

    for seg in raw {
        let s = seg.start_ts.max(clip_start);
        let e = seg.end_ts.min(clip_end);
        if e > s {
            clipped.push(seg);
            coords.push(s);
            coords.push(e);
        }
    }

    coords.sort_unstable();
    coords.dedup();

    let mut merged: Vec<CoverageSegmentRecord> = Vec::new();
    for pair in coords.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if b <= a {
            continue;
        }
        let mut best_state = CoverageState::Unknown;
        let mut best_reason = String::new();
        let mut found = false;

        for seg in &clipped {
            if seg.start_ts <= a
                && seg.end_ts >= b
                && (!found || seg.state.priority() > best_state.priority())
            {
                best_state = seg.state;
                best_reason = seg.reason.clone();
                found = true;
            }
        }

        if let Some(last) = merged.last_mut() {
            if last.state == best_state && last.reason == best_reason && last.end_ts == a {
                last.end_ts = b;
                continue;
            }
        }
        merged.push(CoverageSegmentRecord {
            start_ts: a,
            end_ts: b,
            state: best_state,
            reason: best_reason,
        });
    }

    merged
}

fn summarize_resolved_intervals(
    resolved: &[CoverageSegmentRecord],
    clip_start: i64,
    clip_end: i64,
) -> IntervalTotals {
    let mut totals = IntervalTotals {
        total_sec: (clip_end - clip_start).max(0) as u64,
        ..Default::default()
    };
    for seg in resolved {
        let dur = (seg.end_ts - seg.start_ts).max(0) as u64;
        match seg.state {
            CoverageState::Active => totals.active_sec += dur,
            CoverageState::Estimated => totals.estimated_sec += dur,
            CoverageState::Partial => totals.partial_sec += dur,
            CoverageState::Paused => totals.paused_sec += dur,
            CoverageState::Disconnected => totals.disconnected_sec += dur,
            CoverageState::Unknown => totals.unknown_sec += dur,
        }
    }
    totals
}

fn classify_quality(totals: &IntervalTotals) -> &'static str {
    if totals.total_sec == 0 {
        return "waiting";
    }
    let missing = totals.paused_sec + totals.disconnected_sec;
    let covered_any = totals.active_sec + totals.estimated_sec + totals.partial_sec;
    if missing == 0
        && totals.unknown_sec == 0
        && totals.estimated_sec == 0
        && totals.partial_sec == 0
        && totals.active_sec >= totals.total_sec
    {
        return "complete";
    }
    if totals.active_sec * 100 >= totals.total_sec * 99
        && missing == 0
        && totals.estimated_sec == 0
        && totals.partial_sec == 0
    {
        return "complete";
    }
    if totals.active_sec == 0 && totals.partial_sec == 0 && totals.estimated_sec > 0 {
        return "estimated";
    }
    if covered_any > 0 {
        return "partial";
    }
    if missing > 0 {
        return "uncollected";
    }
    "unknown"
}

fn archived_precision_label(
    start_ts: i64,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> &'static str {
    let min_cutoff = now_ts - i64::from(retention_minute_days.max(1)) * 86400;
    let hr_cutoff = now_ts - i64::from(retention_hour_days.max(7)) * 86400;
    if start_ts + 300 >= min_cutoff {
        "exact"
    } else if start_ts + 300 >= hr_cutoff {
        "hour_archived"
    } else {
        "day_archived"
    }
}

#[derive(Debug, Clone)]
struct DailyCoverageRow {
    day_ts: i64,
    day_end: i64,
    active_sec: u64,
    estimated_sec: u64,
    paused_sec: u64,
    disconnected_sec: u64,
    partial_sec: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_coverage(
    conn: &Connection,
    live: &LiveCoverageSnapshot,
    live_active_last_ts: i64,
    range_start: i64,
    range_end: i64,
    now_ts: i64,
    buckets: &[(i64, i64)],
    bucket_totals: &[u64],
    _data_tier: DataTier,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<EvaluatedCoverage, String> {
    let obs_end = range_end.min(now_ts).max(range_start);
    let mut raw_segments: Vec<CoverageSegmentRecord> = Vec::new();

    // 1. Load detailed coverage_segments overlapping [range_start, obs_end)
    if obs_end > range_start {
        let mut stmt = conn
            .prepare_cached(
                "SELECT start_ts, end_ts, state, reason
                 FROM coverage_segments
                 WHERE end_ts > ?1 AND start_ts < ?2
                 ORDER BY start_ts ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![range_start, obs_end], |r| {
                Ok(CoverageSegmentRecord {
                    start_ts: r.get(0)?,
                    end_ts: r.get(1)?,
                    state: CoverageState::from_code(r.get(2)?),
                    reason: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        for seg in rows.flatten() {
            raw_segments.push(seg);
        }
    }

    // 2. Merge live in-memory segments (pending + open segment extended to live_active_last_ts)
    for seg in &live.pending {
        if seg.end_ts > range_start && seg.start_ts < obs_end {
            raw_segments.push(seg.clone());
        }
    }
    if let Some(ref open) = live.open {
        let mut seg = open.clone();
        if matches!(seg.state, CoverageState::Active | CoverageState::Partial) {
            if live_active_last_ts > seg.end_ts {
                seg.end_ts = live_active_last_ts;
            }
        } else {
            seg.end_ts = seg.end_ts.max(now_ts);
        }
        if seg.end_ts > range_start && seg.start_ts < obs_end {
            raw_segments.push(seg);
        }
    }

    // 3. Load legacy sampling_sessions as Estimated (lower priority than verified segments)
    if obs_end > range_start {
        let mut stmt = conn
            .prepare_cached(
                "SELECT start_ts, end_ts
                 FROM sampling_sessions
                 WHERE end_ts > ?1 AND start_ts < ?2
                 ORDER BY start_ts ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![range_start, obs_end], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for (s, e) in rows.flatten() {
            let eff_e = e.max(s + 1);
            if eff_e > range_start && s < obs_end {
                raw_segments.push(CoverageSegmentRecord {
                    start_ts: s,
                    end_ts: eff_e,
                    state: CoverageState::Estimated,
                    reason: "legacy_session".to_string(),
                });
            }
        }
    }

    // 4. Load rolled-up coverage_daily for archived coverage older than 90 days
    let mut daily_rows: Vec<DailyCoverageRow> = Vec::new();
    if obs_end > range_start {
        let (first_day, _) = local_day_bounds(range_start);
        let mut stmt = conn
            .prepare_cached(
                "SELECT day_ts, active_sec, estimated_sec, paused_sec, disconnected_sec, partial_sec
                 FROM coverage_daily
                 WHERE day_ts >= ?1 AND day_ts < ?2
                 ORDER BY day_ts ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![first_day, obs_end], |r| {
                let day_ts: i64 = r.get(0)?;
                let (_, day_end) = local_day_bounds(day_ts);
                Ok(DailyCoverageRow {
                    day_ts,
                    day_end,
                    active_sec: r.get::<_, i64>(1)?.max(0) as u64,
                    estimated_sec: r.get::<_, i64>(2)?.max(0) as u64,
                    paused_sec: r.get::<_, i64>(3)?.max(0) as u64,
                    disconnected_sec: r.get::<_, i64>(4)?.max(0) as u64,
                    partial_sec: r.get::<_, i64>(5)?.max(0) as u64,
                })
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            daily_rows.push(row);
        }
    }

    // Resolve detailed intervals first
    let mut resolved = resolve_intervals(&raw_segments, range_start, obs_end);

    // Incorporate daily rolled-up coverage for days where detailed segments were pruned
    let mut totals = summarize_resolved_intervals(&resolved, range_start, obs_end);
    for d in &daily_rows {
        let overlap_s = d.day_ts.max(range_start);
        let overlap_e = d.day_end.min(obs_end);
        if overlap_e <= overlap_s {
            continue;
        }
        // Only apply daily summary where detailed resolved intervals left Unknown
        let day_unknown_in_resolved: u64 = resolved
            .iter()
            .filter(|seg| seg.state == CoverageState::Unknown)
            .map(|seg| {
                let s = seg.start_ts.max(overlap_s);
                let e = seg.end_ts.min(overlap_e);
                (e - s).max(0) as u64
            })
            .sum();
        if day_unknown_in_resolved > 0 {
            let day_len = (d.day_end - d.day_ts).max(1) as u64;
            let scale = (day_unknown_in_resolved as f64 / day_len as f64).min(1.0);
            let add_active = ((d.active_sec as f64) * scale).round() as u64;
            let add_est = ((d.estimated_sec as f64) * scale).round() as u64;
            let add_partial = ((d.partial_sec as f64) * scale).round() as u64;
            let add_paused = ((d.paused_sec as f64) * scale).round() as u64;
            let add_disc = ((d.disconnected_sec as f64) * scale).round() as u64;
            let replaced = (add_active + add_est + add_partial + add_paused + add_disc)
                .min(day_unknown_in_resolved);
            totals.unknown_sec = totals.unknown_sec.saturating_sub(replaced);
            totals.active_sec += add_active;
            totals.estimated_sec += add_est;
            totals.partial_sec += add_partial;
            totals.paused_sec += add_paused;
            totals.disconnected_sec += add_disc;

            // Also annotate resolved segment for bucket classification
            let dominant = if d.active_sec >= day_len {
                CoverageState::Active
            } else if d.active_sec + d.partial_sec + d.estimated_sec > 0 {
                CoverageState::Partial
            } else if d.paused_sec + d.disconnected_sec > 0 {
                CoverageState::Disconnected
            } else {
                CoverageState::Unknown
            };
            if dominant != CoverageState::Unknown {
                raw_segments.push(CoverageSegmentRecord {
                    start_ts: overlap_s,
                    end_ts: overlap_e,
                    state: dominant,
                    reason: "daily_coverage_rollup".to_string(),
                });
            }
        }
    }
    if !daily_rows.is_empty() {
        resolved = resolve_intervals(&raw_segments, range_start, obs_end);
    }

    // 5. Classify every chart bucket
    let mut bucket_states = Vec::with_capacity(buckets.len());
    let mut bucket_reasons = Vec::with_capacity(buckets.len());

    let mut seg_idx = 0usize;
    for (idx, &(b_start, b_end)) in buckets.iter().enumerate() {
        if b_start >= obs_end {
            bucket_states.push(BucketCoverageState::Future);
            bucket_reasons.push(None);
            continue;
        }
        let eff_b_end = b_end.min(obs_end);
        let b_span = (eff_b_end - b_start).max(0) as u64;
        if b_span == 0 {
            bucket_states.push(BucketCoverageState::Future);
            bucket_reasons.push(None);
            continue;
        }

        while seg_idx < resolved.len() && resolved[seg_idx].end_ts <= b_start {
            seg_idx += 1;
        }

        let mut b_active = 0u64;
        let mut b_est = 0u64;
        let mut b_partial = 0u64;
        let mut b_paused = 0u64;
        let mut b_disc = 0u64;
        let mut b_unknown = 0u64;
        let mut gap_reason: Option<String> = None;

        let mut scan = seg_idx;
        while scan < resolved.len() && resolved[scan].start_ts < eff_b_end {
            let seg = &resolved[scan];
            let s = seg.start_ts.max(b_start);
            let e = seg.end_ts.min(eff_b_end);
            if e > s {
                let dur = (e - s) as u64;
                match seg.state {
                    CoverageState::Active => b_active += dur,
                    CoverageState::Estimated => b_est += dur,
                    CoverageState::Partial => {
                        b_partial += dur;
                        if gap_reason.is_none() && !seg.reason.is_empty() {
                            gap_reason = Some(seg.reason.clone());
                        }
                    }
                    CoverageState::Paused => {
                        b_paused += dur;
                        gap_reason = Some("paused".to_string());
                    }
                    CoverageState::Disconnected => {
                        b_disc += dur;
                        if gap_reason.is_none() {
                            gap_reason = Some("disconnected".to_string());
                        }
                    }
                    CoverageState::Unknown => {
                        b_unknown += dur;
                        if gap_reason.is_none() && !seg.reason.is_empty() {
                            gap_reason = Some(seg.reason.clone());
                        }
                    }
                }
            }
            scan += 1;
        }

        let b_missing = b_paused + b_disc;
        let has_bytes = bucket_totals.get(idx).copied().unwrap_or(0) > 0;

        let (b_state, b_reason) =
            if b_active >= b_span && b_missing == 0 && b_unknown == 0 && b_partial == 0 {
                (BucketCoverageState::Collected, None)
            } else if b_active == 0
                && b_partial == 0
                && b_est >= b_span
                && b_missing == 0
                && b_unknown == 0
            {
                (
                    BucketCoverageState::Estimated,
                    Some("legacy_session".to_string()),
                )
            } else if b_active + b_est + b_partial > 0 {
                if b_missing == 0 && b_unknown == 0 && b_partial == 0 && b_active > 0 {
                    (BucketCoverageState::Collected, None)
                } else {
                    (BucketCoverageState::Partial, gap_reason)
                }
            } else if has_bytes {
                // Never hide real recorded bytes on the chart even if coverage metadata was missing
                (
                    BucketCoverageState::Estimated,
                    Some("recorded_without_session".to_string()),
                )
            } else if b_missing > 0 && b_missing >= b_unknown {
                (
                    BucketCoverageState::Uncollected,
                    gap_reason.or_else(|| Some("uncollected".to_string())),
                )
            } else {
                (
                    BucketCoverageState::Unknown,
                    gap_reason.or_else(|| Some("unknown".to_string())),
                )
            };

        bucket_states.push(b_state);
        bucket_reasons.push(b_reason);
    }

    let missing_sec = totals.paused_sec + totals.disconnected_sec;
    let credible_for_compare = totals.total_sec > 0
        && missing_sec == 0
        && totals.active_sec * 100 >= totals.total_sec * 95
        && totals.unknown_sec * 100 <= totals.total_sec * 5
        && totals.estimated_sec * 100 <= totals.total_sec * 5;

    let quality = classify_quality(&totals).to_string();
    let archived_precision = archived_precision_label(
        range_start,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    )
    .to_string();

    let segments_truncated = resolved.len() > MAX_DETAIL_SEGMENTS_RETURNED;
    let gap_details = segments_truncated.then(|| gap_details(&resolved));
    let detail_segments: Vec<CoverageDetailSegment> = resolved
        .into_iter()
        .take(MAX_DETAIL_SEGMENTS_RETURNED)
        .map(|s| CoverageDetailSegment {
            start_ts: s.start_ts,
            end_ts: s.end_ts,
            state: s.state,
            reason: (!s.reason.is_empty()).then_some(s.reason),
        })
        .collect();

    Ok(EvaluatedCoverage {
        summary: CoverageSummaryDto {
            total_sec: totals.total_sec,
            active_sec: totals.active_sec,
            estimated_sec: totals.estimated_sec,
            partial_sec: totals.partial_sec,
            paused_sec: totals.paused_sec,
            disconnected_sec: totals.disconnected_sec,
            missing_sec,
            unknown_sec: totals.unknown_sec,
            credible_for_compare,
            archived_precision,
            quality,
            segments: detail_segments,
            segments_truncated,
            gap_details,
        },
        bucket_states,
        bucket_reasons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::migrations::run_migrations;
    use rusqlite::TransactionBehavior;

    #[test]
    fn truncated_chart_counts_only_complete_merged_gaps() {
        let mut segments = Vec::new();
        for i in 0..70 {
            for (offset, state, reason) in [
                (0, CoverageState::Active, ""),
                (1, CoverageState::Unknown, "unknown"),
                (2, CoverageState::Disconnected, "ws_closed"),
            ] {
                segments.push(CoverageSegmentRecord {
                    start_ts: i * 3 + offset,
                    end_ts: i * 3 + offset + 1,
                    state,
                    reason: reason.into(),
                });
            }
        }
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let live = LiveCoverageSnapshot {
            pending: segments,
            open: None,
        };
        let summary = |end| {
            evaluate_coverage(
                &conn,
                &live,
                0,
                0,
                end,
                210,
                &[(0, end)],
                &[0],
                DataTier::Minute,
                7,
                90,
            )
            .unwrap()
            .summary
        };
        let small = summary(96);
        assert!(small.segments_truncated);
        assert_eq!(small.segments.len(), 64);
        let details = small.gap_details.unwrap();
        assert_eq!(details.total_count, 32);
        assert_eq!(details.items.len(), 32);
        let all = summary(210).gap_details.unwrap();
        assert_eq!(all.total_count, 70);
        assert_eq!(all.items.len(), 64);
        let last = all.items.last().unwrap();
        assert_eq!((last.start_ts, last.end_ts), (190, 192));
        assert_eq!(last.reasons, ["ws_closed"]);
    }

    #[test]
    fn recorder_tracks_active_pause_disconnect_gap_and_overflow_cap() {
        let mut rec = CoverageRecorder::default();
        let t0 = 1_750_000_000i64;
        assert!(rec.on_valid_frame(t0));
        assert!(!rec.on_valid_frame(t0 + 1));
        assert!(!rec.on_valid_frame(t0 + 2));

        // Pause for 120s
        rec.on_paused(t0 + 3);
        rec.on_resumed(t0 + 123);
        assert!(rec.on_valid_frame(t0 + 124));

        // Large sampling gap (60s)
        assert!(rec.on_valid_frame(t0 + 184));

        // Disconnect
        rec.on_disconnected(t0 + 185, "ws_closed");
        rec.on_shutdown(t0 + 200);

        let snap = rec.export_snapshot();
        assert!(snap
            .pending
            .iter()
            .any(|s| s.state == CoverageState::Active));
        assert!(snap
            .pending
            .iter()
            .any(|s| s.state == CoverageState::Paused));
        assert!(snap
            .pending
            .iter()
            .any(|s| s.state == CoverageState::Unknown && s.reason == "sampling_gap"));
        assert!(snap
            .pending
            .iter()
            .any(|s| s.state == CoverageState::Disconnected));

        // Overflow bound: pushing 400 alternating segments stays <= MAX_PENDING_COVERAGE_SEGMENTS
        let mut flood = CoverageRecorder::default();
        for i in 0..400i64 {
            let base = t0 + i * 100;
            flood.push_closed(CoverageSegmentRecord {
                start_ts: base,
                end_ts: base + 10,
                state: if i % 2 == 0 {
                    CoverageState::Active
                } else {
                    CoverageState::Disconnected
                },
                reason: if i % 2 == 0 {
                    String::new()
                } else {
                    "flap".to_string()
                },
            });
        }
        assert!(flood.pending_closed.len() <= MAX_PENDING_COVERAGE_SEGMENTS);
        assert!(flood
            .pending_closed
            .iter()
            .any(|s| s.state == CoverageState::Unknown && s.reason == "overflow"));
    }

    #[test]
    fn evaluate_coverage_distinguishes_collected_zero_paused_legacy_and_unknown() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let base = 1_750_000_000i64 - (1_750_000_000i64 % 3600);
        // Bucket 0 [0..60): Active verified (0 bytes -> Collected!)
        // Bucket 1 [60..120): Paused (0 bytes -> Uncollected!)
        // Bucket 2 [120..180): Legacy sampling_session only (Estimated!)
        // Bucket 3 [180..240): Nothing at all (Unknown!)
        // Bucket 4 [240..300): Half active, half paused (Partial!)
        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason)
             VALUES (?1, ?2, 1, ''),
                    (?2, ?3, 2, 'paused'),
                    (?5, ?6, 1, ''),
                    (?6, ?7, 2, 'paused')",
            params![
                base,
                base + 60,
                base + 120,
                base + 180,
                base + 240,
                base + 270,
                base + 300
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sampling_sessions (start_ts, end_ts, backend_url)
             VALUES (?1, ?2, 'http://127.0.0.1:9090')",
            params![base + 120, base + 180],
        )
        .unwrap();

        let buckets = vec![
            (base, base + 60),
            (base + 60, base + 120),
            (base + 120, base + 180),
            (base + 180, base + 240),
            (base + 240, base + 300),
        ];
        let totals = vec![0, 0, 0, 0, 500];
        let eval = evaluate_coverage(
            &conn,
            &LiveCoverageSnapshot::default(),
            0,
            base,
            base + 300,
            base + 600,
            &buckets,
            &totals,
            DataTier::Minute,
            7,
            90,
        )
        .unwrap();

        assert_eq!(eval.bucket_states[0], BucketCoverageState::Collected);
        assert_eq!(eval.bucket_states[1], BucketCoverageState::Uncollected);
        assert_eq!(eval.bucket_states[2], BucketCoverageState::Estimated);
        assert_eq!(eval.bucket_states[3], BucketCoverageState::Unknown);
        assert_eq!(eval.bucket_states[4], BucketCoverageState::Partial);

        assert_eq!(eval.summary.total_sec, 300);
        assert_eq!(eval.summary.active_sec, 90);
        assert_eq!(eval.summary.paused_sec, 90);
        assert_eq!(eval.summary.estimated_sec, 60);
        assert_eq!(eval.summary.unknown_sec, 60);
        assert!(!eval.summary.credible_for_compare);

        // Overlapping reconnect segments must never double-count active_sec
        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason)
             VALUES (?1, ?2, 1, '')",
            params![base, base + 60],
        )
        .unwrap();
        let eval2 = evaluate_coverage(
            &conn,
            &LiveCoverageSnapshot::default(),
            0,
            base,
            base + 60,
            base + 600,
            &[(base, base + 60)],
            &[0],
            DataTier::Minute,
            7,
            90,
        )
        .unwrap();
        assert_eq!(eval2.summary.active_sec, 60);
        assert!(eval2.summary.credible_for_compare);

        // Rollup old segments (> 90d) into coverage_daily
        let old_base = base - 100 * 86400;
        let (old_day, old_next) = local_day_bounds(old_base);
        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason)
             VALUES (?1, ?2, 1, '')",
            params![old_day, old_next],
        )
        .unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        rollup_and_prune_coverage_in_tx(&tx, base, local_day_bounds).unwrap();
        tx.commit().unwrap();

        let remaining_old: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM coverage_segments WHERE start_ts < ?1",
                params![base - 89 * 86400],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining_old, 0);
        let daily_active: i64 = conn
            .query_row(
                "SELECT active_sec FROM coverage_daily WHERE day_ts = ?1",
                params![old_day],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(daily_active, old_next - old_day);
    }
}
