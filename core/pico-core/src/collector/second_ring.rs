use crate::db::query::{
    OverviewSnapshot, RankItem, SamplingSegment, TrafficFilter, TrafficScope, LIVE_RANK_LIMIT,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::sync::Arc;

type NamedSetAgg<'a> = FxHashMap<u32, (&'a str, &'a str, u64, u64, u64, FxHashSet<&'a str>)>;
type DomainAgg<'a> = FxHashMap<&'a str, (u32, u64, u64, u64, FxHashSet<&'a str>)>;
/// key -> (proxy_id, min_proxy_type, max_proxy_type, up_bytes, down_bytes, conn_count)
type ProxyAgg<'a> = FxHashMap<&'a str, (u32, u8, u8, u64, u64, u64)>;

#[derive(Debug, Clone, Default)]
pub struct SecondMeta {
    pub app_id: u32,
    pub app_key: String,
    pub app_name: String,
    pub process_id: u32,
    pub process_name: String,
    pub domain_id: u32,
    pub domain: String,
    pub root_domain: String,
    pub is_ip: bool,
    pub proxy_id: u32,
    pub exit_node: String,
    pub entry_group: String,
    pub chain_full: String,
    pub proxy_type: u8,
    pub rule_id: u32,
    pub rule_full: String,
    pub rule_type: String,
    pub protocol: u8,
}

#[derive(Debug, Clone)]
pub struct SecondDelta {
    pub meta: Arc<SecondMeta>,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub conn_count: u64,
}

// The live API has no client dimension. Connections with the same IDs
// below are indistinguishable in all ring queries, including routing audit.
pub(crate) type RouteKey = (u32, u32, u32, u32, u32, u8);

impl SecondMeta {
    pub(crate) fn route_key(&self) -> RouteKey {
        (
            self.app_id,
            self.process_id,
            self.domain_id,
            self.proxy_id,
            self.rule_id,
            self.protocol,
        )
    }
}

fn same_meta(a: &Arc<SecondMeta>, b: &Arc<SecondMeta>) -> bool {
    Arc::ptr_eq(a, b)
        || (a.app_id == b.app_id
            && a.process_id == b.process_id
            && a.domain_id == b.domain_id
            && a.proxy_id == b.proxy_id
            && a.rule_id == b.rule_id
            && a.protocol == b.protocol
            && a.proxy_type == b.proxy_type
            && a.is_ip == b.is_ip
            && a.app_key == b.app_key
            && a.app_name == b.app_name
            && a.process_name == b.process_name
            && a.domain == b.domain
            && a.root_domain == b.root_domain
            && a.exit_node == b.exit_node
            && a.entry_group == b.entry_group
            && a.chain_full == b.chain_full
            && a.rule_full == b.rule_full
            && a.rule_type == b.rule_type)
}

#[derive(Default)]
pub struct FrameDeltas {
    positions: FxHashMap<RouteKey, usize>,
    deltas: Vec<SecondDelta>,
}

impl FrameDeltas {
    pub fn record(&mut self, meta: &Arc<SecondMeta>, up: u64, down: u64, conns: u64) {
        let key = meta.route_key();
        let idx = self.positions.entry(key).or_insert_with(|| {
            self.deltas.push(SecondDelta {
                meta: meta.clone(),
                up_bytes: 0,
                down_bytes: 0,
                conn_count: 0,
            });
            self.deltas.len() - 1
        });
        let row = &mut self.deltas[*idx];
        row.up_bytes += up;
        row.down_bytes += down;
        row.conn_count += conns;
    }

    pub fn finish(&mut self) -> Vec<SecondDelta> {
        self.positions.clear();
        if self.positions.capacity() > 4096 {
            self.positions = FxHashMap::default();
        }
        let mut deltas = std::mem::take(&mut self.deltas);
        // Each allocation can remain resident for six minutes.
        if deltas.capacity() > deltas.len() + 16 {
            deltas.shrink_to_fit();
        }
        deltas
    }
}

/// Compact 24-byte integer tuple stored inside the 360-second ring frames.
/// Metadata strings live once per active route in `MetaTable` and are freed
/// automatically when the last frame referencing them rolls off the ring.
#[derive(Clone, Copy)]
pub(crate) struct RingDelta {
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub meta_id: u32,
    pub conn_count: u32,
}

#[derive(Clone)]
struct MetaSlot {
    meta: Arc<SecondMeta>,
    refs: u32,
}

#[derive(Clone, Default)]
struct MetaTable {
    slots: Vec<Option<MetaSlot>>,
    by_key: FxHashMap<RouteKey, u32>,
    free: Vec<u32>,
}

impl MetaTable {
    fn intern(&mut self, meta: Arc<SecondMeta>) -> u32 {
        let key = meta.route_key();
        if let Some(&id) = self.by_key.get(&key) {
            if let Some(slot) = self.slots.get_mut(id as usize).and_then(Option::as_mut) {
                if same_meta(&slot.meta, &meta) {
                    slot.refs = slot.refs.saturating_add(1);
                    return id;
                }
            }
        }
        let slot = MetaSlot { meta, refs: 1 };
        let id = if let Some(reused) = self.free.pop() {
            self.slots[reused as usize] = Some(slot);
            reused
        } else {
            let next = self.slots.len() as u32;
            self.slots.push(Some(slot));
            next
        };
        self.by_key.entry(key).or_insert(id);
        id
    }

    fn release(&mut self, id: u32) {
        let idx = id as usize;
        let remove_key = match self.slots.get_mut(idx).and_then(Option::as_mut) {
            Some(slot) => {
                slot.refs = slot.refs.saturating_sub(1);
                if slot.refs == 0 {
                    Some(slot.meta.route_key())
                } else {
                    None
                }
            }
            None => None,
        };
        if let Some(key) = remove_key {
            if self.by_key.get(&key) == Some(&id) {
                self.by_key.remove(&key);
            }
            self.slots[idx] = None;
            self.free.push(id);
        }
    }

    #[inline]
    fn get(&self, id: u32) -> Option<&SecondMeta> {
        self.slots
            .get(id as usize)
            .and_then(Option::as_ref)
            .map(|s| s.meta.as_ref())
    }

    #[cfg(test)]
    fn active_len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }
}

#[derive(Clone)]
pub struct SecondFrame {
    pub ts: i64,
    pub(crate) deltas: Vec<RingDelta>,
}

const MAX_RING_SPAN_SEC: i64 = 300;
const MAX_RING_FRAMES: usize = 360;
const FIVE_MINUTE_STEP: i64 = 5;

/// Both live presets in computeRange include 59 completed intervals and the current one.
pub fn is_live_preset(filter: &TrafficFilter, now_ts: i64) -> bool {
    if filter.end_ts.abs_diff(now_ts) > 5 {
        return false;
    }
    [1, FIVE_MINUTE_STEP].into_iter().any(|step| {
        let current = filter.end_ts - filter.end_ts.rem_euclid(step);
        filter.start_ts == current - 59 * step
    })
}

/// Presets align the start to the clock. A zoom keeps its exact selected start.
pub struct LiveSeries {
    step: i64,
    timestamps: Vec<i64>,
    down: Vec<u64>,
    up: Vec<u64>,
    coverage: Vec<SamplingSegment>,
}

impl LiveSeries {
    fn new(start: i64, end: i64, first_sample: Option<i64>) -> Self {
        let step = if end - start > 120 {
            FIVE_MINUTE_STEP
        } else {
            1
        };
        let timestamps: Vec<_> = (start..=end).step_by(step as usize).collect();
        let mut coverage = Vec::new();
        if let Some(first) = first_sample.filter(|&ts| ts <= end) {
            let first_idx = ((first.max(start) - start) / step) as usize;
            coverage.push(SamplingSegment {
                start_ts: timestamps[first_idx],
                end_ts: end,
            });
        }
        Self {
            step,
            down: vec![0; timestamps.len()],
            up: vec![0; timestamps.len()],
            timestamps,
            coverage,
        }
    }

    fn add_bytes(&mut self, ts: i64, down_bytes: u64, up_bytes: u64) {
        let idx = ((ts - self.timestamps[0]) / self.step) as usize;
        self.down[idx] += down_bytes;
        self.up[idx] += up_bytes;
    }

    fn first_active(&self) -> Option<i64> {
        self.down
            .iter()
            .zip(&self.up)
            .position(|(&dn, &up)| dn > 0 || up > 0)
            .map(|idx| self.timestamps[idx])
    }

    pub fn apply_to(self, snapshot: &mut OverviewSnapshot) {
        snapshot.bucket_sec = self.step;
        snapshot.earliest_ts = self.first_active();
        snapshot.series = (self.timestamps, self.down, self.up);
        snapshot.coverage = self.coverage;
    }
}

pub(crate) fn rank_and_limit(items: &mut Vec<RankItem>, sort: Option<&str>, limit: usize) {
    let metric = |r: &RankItem| match sort {
        Some("down") => r.down_bytes,
        Some("up") => r.up_bytes,
        _ => r.total_bytes,
    };
    let order = |a: &RankItem, b: &RankItem| {
        metric(b)
            .cmp(&metric(a))
            .then_with(|| b.total_bytes.cmp(&a.total_bytes))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    };
    if items.len() > limit {
        items.select_nth_unstable_by(limit, order);
        items.truncate(limit);
    }
    items.sort_unstable_by(order);
}

// Readers take a cheap snapshot under the runtime lock. A concurrent push
// copies only the frame references and side-table header, never per-delta strings.
#[derive(Clone)]
pub struct SecondRingBuffer {
    frames: Arc<VecDeque<Arc<SecondFrame>>>,
    metas: Arc<MetaTable>,
    max_frames: usize,
}

impl Default for SecondRingBuffer {
    fn default() -> Self {
        Self {
            frames: Arc::new(VecDeque::with_capacity(MAX_RING_FRAMES + 8)),
            metas: Arc::new(MetaTable::default()),
            max_frames: MAX_RING_FRAMES,
        }
    }
}

impl SecondRingBuffer {
    pub fn push_frame(&mut self, ts: i64, deltas: Vec<SecondDelta>) {
        let frames = Arc::make_mut(&mut self.frames);
        let metas = Arc::make_mut(&mut self.metas);
        if let Some(last) = frames.back_mut() {
            if last.ts == ts {
                let last_frame = Arc::make_mut(last);
                for d in deltas {
                    let meta_id = metas.intern(d.meta);
                    let cc = d.conn_count.min(u32::MAX as u64) as u32;
                    if let Some(existing) = last_frame
                        .deltas
                        .iter_mut()
                        .find(|row| row.meta_id == meta_id)
                    {
                        existing.up_bytes += d.up_bytes;
                        existing.down_bytes += d.down_bytes;
                        existing.conn_count = existing.conn_count.saturating_add(cc);
                        metas.release(meta_id);
                    } else {
                        last_frame.deltas.push(RingDelta {
                            up_bytes: d.up_bytes,
                            down_bytes: d.down_bytes,
                            meta_id,
                            conn_count: cc,
                        });
                    }
                }
                return;
            }
        }
        if frames.len() >= self.max_frames {
            if let Some(evicted) = frames.pop_front() {
                for d in &evicted.deltas {
                    metas.release(d.meta_id);
                }
            }
        }
        let mut ring_deltas = Vec::with_capacity(deltas.len());
        for d in deltas {
            let meta_id = metas.intern(d.meta);
            ring_deltas.push(RingDelta {
                up_bytes: d.up_bytes,
                down_bytes: d.down_bytes,
                meta_id,
                conn_count: d.conn_count.min(u32::MAX as u64) as u32,
            });
        }
        frames.push_back(Arc::new(SecondFrame {
            ts,
            deltas: ring_deltas,
        }));
    }

    pub fn earliest_ts(&self) -> Option<i64> {
        self.frames.front().map(|f| f.ts)
    }

    /// Include zooms inside the recent buffer even if the selection ends before now.
    pub fn covers_range(&self, start_ts: i64, end_ts: i64, now_ts: i64) -> bool {
        if end_ts < start_ts || end_ts - start_ts > MAX_RING_SPAN_SEC {
            return false;
        }
        if start_ts < now_ts - MAX_RING_FRAMES as i64 {
            return false;
        }
        self.earliest_ts()
            .is_some_and(|earliest| earliest <= start_ts)
    }

    /// During startup SQLite still owns the totals and rankings. Only replace the
    /// live 1m or 5m plot, leaving the portion before the first sample unobserved.
    pub fn partial_live_series(&self, filter: &TrafficFilter, now_ts: i64) -> Option<LiveSeries> {
        if !is_live_preset(filter, now_ts) {
            return None;
        }
        let (start, end) = (filter.start_ts, filter.end_ts);
        let mut series = LiveSeries::new(start, end, self.earliest_ts());
        let matched: Vec<bool> = self
            .metas
            .slots
            .iter()
            .map(|slot| {
                slot.as_ref()
                    .is_some_and(|s| Self::matches_filters(&s.meta, filter, true))
            })
            .collect();
        for frame in self.frames() {
            if !(start..=end).contains(&frame.ts) {
                continue;
            }
            for delta in &frame.deltas {
                if matched
                    .get(delta.meta_id as usize)
                    .copied()
                    .unwrap_or(false)
                {
                    series.add_bytes(frame.ts, delta.down_bytes, delta.up_bytes);
                }
            }
        }
        Some(series)
    }

    /// Returns a contiguous `window_sec`-point columnar series `(ts, down_bytes, up_bytes)`
    /// ending at `end_ts` (zero-filled for seconds without deltas) for instant live-wave backfill.
    pub fn recent_rate_series(
        &self,
        end_ts: i64,
        window_sec: i64,
    ) -> (Vec<i64>, Vec<u64>, Vec<u64>) {
        let len = window_sec.clamp(1, MAX_RING_FRAMES as i64);
        let cap = len as usize;
        let start_ts = end_ts.saturating_sub(len - 1);
        let mut ts_col = Vec::with_capacity(cap);
        for offset in 0..len {
            ts_col.push(start_ts.saturating_add(offset));
        }
        let mut down_col = vec![0u64; cap];
        let mut up_col = vec![0u64; cap];
        for frame in self.frames() {
            if frame.ts < start_ts || frame.ts > end_ts {
                continue;
            }
            let idx = (frame.ts - start_ts) as usize;
            if idx >= cap {
                continue;
            }
            for d in &frame.deltas {
                down_col[idx] += d.down_bytes;
                up_col[idx] += d.up_bytes;
            }
        }
        (ts_col, down_col, up_col)
    }

    pub(crate) fn frames(&self) -> &VecDeque<Arc<SecondFrame>> {
        &self.frames
    }

    #[inline]
    pub(crate) fn meta(&self, meta_id: u32) -> Option<&SecondMeta> {
        self.metas.get(meta_id)
    }

    fn meta_matches_keyword(meta: &SecondMeta, needle: &str) -> bool {
        [
            meta.app_name.as_str(),
            meta.app_key.as_str(),
            meta.domain.as_str(),
            meta.root_domain.as_str(),
            meta.exit_node.as_str(),
            meta.entry_group.as_str(),
            meta.chain_full.as_str(),
            meta.rule_full.as_str(),
        ]
        .iter()
        .any(|s| crate::state::contains_ascii(s, needle))
    }

    pub(crate) fn matches_filters(
        meta: &SecondMeta,
        filter: &TrafficFilter,
        respect_scope: bool,
    ) -> bool {
        if respect_scope && !filter.effective_scope().includes(meta.proxy_type) {
            return false;
        }

        if let Some(proto) = filter.protocol_code() {
            if meta.protocol != proto {
                return false;
            }
        }

        if !filter.include_apps.is_empty() && !filter.include_apps.contains(&meta.app_id) {
            return false;
        }
        if !filter.exclude_apps.is_empty() && filter.exclude_apps.contains(&meta.app_id) {
            return false;
        }
        if !filter.include_processes.is_empty()
            && !filter.include_processes.contains(&meta.process_id)
        {
            return false;
        }
        if !filter.exclude_processes.is_empty()
            && filter.exclude_processes.contains(&meta.process_id)
        {
            return false;
        }
        if !filter.include_exit_nodes.is_empty()
            && !filter
                .include_exit_nodes
                .iter()
                .any(|v| v == &meta.exit_node)
        {
            return false;
        }
        if !filter.exclude_exit_nodes.is_empty()
            && filter
                .exclude_exit_nodes
                .iter()
                .any(|v| v == &meta.exit_node)
        {
            return false;
        }
        if !filter.include_entry_groups.is_empty()
            && !filter
                .include_entry_groups
                .iter()
                .any(|v| v == &meta.entry_group)
        {
            return false;
        }
        if !filter.include_rules.is_empty() && !filter.include_rules.contains(&meta.rule_id) {
            return false;
        }
        if !filter.include_domains.is_empty()
            && !filter
                .include_domains
                .iter()
                .any(|v| v == &meta.domain || v == &meta.root_domain)
        {
            return false;
        }
        if !filter.exclude_domains.is_empty()
            && filter
                .exclude_domains
                .iter()
                .any(|v| v == &meta.domain || v == &meta.root_domain)
        {
            return false;
        }
        if !filter.include_keywords.is_empty() {
            let mut has_non_empty = false;
            let mut matched = false;
            for kw in &filter.include_keywords {
                let needle = kw.trim();
                if needle.is_empty() {
                    continue;
                }
                has_non_empty = true;
                if Self::meta_matches_keyword(meta, needle) {
                    matched = true;
                    break;
                }
            }
            if has_non_empty && !matched {
                return false;
            }
        }
        for kw in &filter.exclude_keywords {
            let needle = kw.trim();
            if !needle.is_empty() && Self::meta_matches_keyword(meta, needle) {
                return false;
            }
        }

        true
    }

    pub fn query_overview(
        &self,
        filter: &TrafficFilter,
        domain_mode: &str,
        proxy_mode: &str,
        app_icons: &FxHashMap<u32, String>,
    ) -> OverviewSnapshot {
        self.query_ranked_overview(filter, domain_mode, proxy_mode, app_icons, LIVE_RANK_LIMIT)
    }

    pub(crate) fn query_ranked_overview(
        &self,
        filter: &TrafficFilter,
        domain_mode: &str,
        proxy_mode: &str,
        app_icons: &FxHashMap<u32, String>,
        rank_limit: usize,
    ) -> OverviewSnapshot {
        let scope = filter.effective_scope();
        let start_ts = filter.start_ts;
        let end_ts = filter.end_ts.max(start_ts);
        let mut series = LiveSeries::new(start_ts, end_ts, self.earliest_ts());

        let mut proxy_up = 0u64;
        let mut proxy_down = 0u64;
        let mut direct_up = 0u64;
        let mut direct_down = 0u64;
        let mut all_total_bytes = 0u64;
        let mut total_conns = 0u64;

        // Pre-evaluate dimension filters once per unique route slot rather than per delta.
        // 0 = filtered out, 1 = summary totals only, 2 = included in active scope & rankings.
        let slot_count = self.metas.slots.len();
        let mut flags = vec![0u8; slot_count];
        for (idx, slot) in self.metas.slots.iter().enumerate() {
            if let Some(s) = slot {
                if Self::matches_filters(&s.meta, filter, false) {
                    flags[idx] = if scope.includes(s.meta.proxy_type) {
                        2
                    } else {
                        1
                    };
                }
            }
        }

        // Hot pass: scan compact 24-byte integer deltas with zero metadata pointer chasing
        // or HashMap/HashSet probes; fold into flat slot accumulators.
        let mut slot_totals = vec![(0u64, 0u64, 0u64, false); slot_count];
        for frame in self.frames() {
            if frame.ts < start_ts || frame.ts > end_ts {
                continue;
            }
            for d in &frame.deltas {
                let idx = d.meta_id as usize;
                let flag = flags.get(idx).copied().unwrap_or(0);
                if flag == 0 {
                    continue;
                }
                let acc = &mut slot_totals[idx];
                acc.0 += d.up_bytes;
                acc.1 += d.down_bytes;
                acc.2 += u64::from(d.conn_count);
                acc.3 = true;
                if flag == 2 {
                    series.add_bytes(frame.ts, d.down_bytes, d.up_bytes);
                }
            }
        }

        // Cold pass: aggregate only unique active routes into the 4 ranking maps.
        let mut apps_agg: NamedSetAgg = FxHashMap::default();
        let mut dom_agg: DomainAgg = FxHashMap::default();
        let mut proxy_agg: ProxyAgg = FxHashMap::default();
        let mut rule_agg: NamedSetAgg = FxHashMap::default();

        for (idx, (up_bytes, down_bytes, conn_count, seen)) in slot_totals.into_iter().enumerate() {
            if !seen {
                continue;
            }
            let Some(meta) = self.metas.get(idx as u32) else {
                continue;
            };
            all_total_bytes += up_bytes + down_bytes;
            if meta.proxy_type == 1 {
                proxy_up += up_bytes;
                proxy_down += down_bytes;
            } else if meta.proxy_type == 0 {
                direct_up += up_bytes;
                direct_down += down_bytes;
            }
            if flags[idx] != 2 {
                continue;
            }

            total_conns += conn_count;

            // App
            let app_entry = apps_agg.entry(meta.app_id).or_insert_with(|| {
                (
                    meta.app_key.as_str(),
                    meta.app_name.as_str(),
                    0,
                    0,
                    0,
                    FxHashSet::default(),
                )
            });
            app_entry.2 += up_bytes;
            app_entry.3 += down_bytes;
            app_entry.4 += conn_count;
            app_entry.5.insert(meta.process_name.as_str());

            // Domain
            let dom_key = if domain_mode == "full" {
                &meta.domain
            } else {
                &meta.root_domain
            };
            let dom_entry = dom_agg
                .entry(dom_key.as_str())
                .or_insert_with(|| (meta.domain_id, 0, 0, 0, FxHashSet::default()));
            dom_entry.1 += up_bytes;
            dom_entry.2 += down_bytes;
            dom_entry.3 += conn_count;
            dom_entry.4.insert(meta.domain.as_str());

            // Proxy
            let p_key = if proxy_mode == "group" {
                &meta.entry_group
            } else {
                &meta.exit_node
            };
            let p_entry = proxy_agg.entry(p_key.as_str()).or_insert((
                meta.proxy_id,
                meta.proxy_type,
                meta.proxy_type,
                0,
                0,
                0,
            ));
            p_entry.1 = p_entry.1.min(meta.proxy_type);
            p_entry.2 = p_entry.2.max(meta.proxy_type);
            p_entry.3 += up_bytes;
            p_entry.4 += down_bytes;
            p_entry.5 += conn_count;

            // Rule
            let r_entry = rule_agg.entry(meta.rule_id).or_insert_with(|| {
                (
                    meta.rule_full.as_str(),
                    meta.rule_type.as_str(),
                    0,
                    0,
                    0,
                    FxHashSet::default(),
                )
            });
            r_entry.2 += up_bytes;
            r_entry.3 += down_bytes;
            r_entry.4 += conn_count;
            if !meta.entry_group.trim().is_empty() {
                r_entry.5.insert(meta.entry_group.as_str());
            }
        }

        let active_total_bytes = match scope {
            TrafficScope::Proxy => proxy_up + proxy_down,
            TrafficScope::Direct => direct_up + direct_down,
            TrafficScope::ProxyAndDirect => proxy_up + proxy_down + direct_up + direct_down,
            TrafficScope::All => all_total_bytes,
        };
        let denom = active_total_bytes.max(1) as f64;

        let mut top_apps: Vec<RankItem> = apps_agg
            .into_iter()
            .map(|(id, (key, name, up, dn, cc, procs))| {
                let tot = up + dn;
                let child_count = if procs.len() > 1 {
                    procs.len() as u64
                } else if procs.len() == 1
                    && procs
                        .iter()
                        .next()
                        .is_some_and(|p| !p.eq_ignore_ascii_case(name))
                {
                    1
                } else {
                    0
                };
                RankItem {
                    id,
                    key: key.to_owned(),
                    name: name.to_owned(),
                    sub_label: None,
                    target_group: None,
                    icon_cache: app_icons.get(&id).cloned(),
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: cc,
                    child_count,
                    share: (tot as f64) / denom,
                }
            })
            .collect();
        rank_and_limit(&mut top_apps, filter.sorts.app.as_deref(), rank_limit);

        let mut top_domains: Vec<RankItem> = dom_agg
            .into_iter()
            .map(|(dom, (id, up, dn, cc, subs))| {
                let tot = up + dn;
                let child_count = if domain_mode == "full" {
                    0
                } else if subs.len() > 1 {
                    subs.len() as u64
                } else if subs.len() == 1 && subs.iter().next().is_some_and(|s| s != &dom) {
                    1
                } else {
                    0
                };
                RankItem {
                    id,
                    key: dom.to_owned(),
                    name: dom.to_owned(),
                    sub_label: None,
                    target_group: None,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: cc,
                    child_count,
                    share: (tot as f64) / denom,
                }
            })
            .collect();
        rank_and_limit(&mut top_domains, filter.sorts.domain.as_deref(), rank_limit);

        let mut top_proxies: Vec<RankItem> = proxy_agg
            .into_iter()
            .map(|(name, (id, min_ptype, max_ptype, up, dn, cc))| {
                let tot = up + dn;
                let badge = if min_ptype == max_ptype {
                    match min_ptype {
                        0 => Some("DIRECT".to_string()),
                        2 => Some("REJECT".to_string()),
                        3 => Some("UNKNOWN".to_string()),
                        _ => None,
                    }
                } else {
                    None
                };
                RankItem {
                    id,
                    key: name.to_owned(),
                    name: name.to_owned(),
                    sub_label: badge,
                    target_group: None,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: cc,
                    child_count: 0,
                    share: (tot as f64) / denom,
                }
            })
            .collect();
        rank_and_limit(&mut top_proxies, filter.sorts.proxy.as_deref(), rank_limit);

        let mut top_rules: Vec<RankItem> = rule_agg
            .into_iter()
            .map(|(id, (full, rtype, up, dn, cc, groups))| {
                let tot = up + dn;
                let mut gvec: Vec<&str> = groups.into_iter().collect();
                gvec.sort();
                let target_group = if gvec.is_empty() {
                    None
                } else {
                    Some(gvec.join(" · "))
                };
                RankItem {
                    id,
                    key: full.to_owned(),
                    name: full.to_owned(),
                    sub_label: Some(rtype.to_owned()),
                    target_group,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: cc,
                    child_count: 0,
                    share: (tot as f64) / denom,
                }
            })
            .collect();
        rank_and_limit(&mut top_rules, filter.sorts.rule.as_deref(), rank_limit);

        OverviewSnapshot {
            proxy_up,
            proxy_down,
            direct_up,
            direct_down,
            total_conns,
            bucket_sec: series.step,
            earliest_ts: series.first_active(),
            series: (series.timestamps, series.down, series.up),
            top_apps,
            top_domains,
            top_proxies,
            top_rules,
            coverage: series.coverage,
        }
    }

    pub fn query_domain_children(
        &self,
        filter: &TrafficFilter,
        root_domain: &str,
    ) -> Vec<RankItem> {
        let slot_count = self.metas.slots.len();
        let matched: Vec<bool> = self
            .metas
            .slots
            .iter()
            .map(|slot| {
                slot.as_ref().is_some_and(|s| {
                    s.meta.root_domain == root_domain
                        && Self::matches_filters(&s.meta, filter, true)
                })
            })
            .collect();
        let mut slot_totals = vec![(0u64, 0u64, 0u64, false); slot_count];
        for frame in self.frames() {
            if frame.ts < filter.start_ts || frame.ts > filter.end_ts {
                continue;
            }
            for d in &frame.deltas {
                let idx = d.meta_id as usize;
                if !matched.get(idx).copied().unwrap_or(false) {
                    continue;
                }
                let acc = &mut slot_totals[idx];
                acc.0 += d.up_bytes;
                acc.1 += d.down_bytes;
                acc.2 += u64::from(d.conn_count);
                acc.3 = true;
            }
        }
        let mut agg: FxHashMap<&str, (u32, u64, u64, u64)> = FxHashMap::default();
        for (idx, (up, dn, cc, seen)) in slot_totals.into_iter().enumerate() {
            if !seen {
                continue;
            }
            let Some(meta) = self.metas.get(idx as u32) else {
                continue;
            };
            let e = agg
                .entry(meta.domain.as_str())
                .or_insert((meta.domain_id, 0, 0, 0));
            e.1 += up;
            e.2 += dn;
            e.3 += cc;
        }
        let total: u64 = agg.values().map(|v| v.1 + v.2).sum();
        let denom = total.max(1) as f64;
        let mut out: Vec<RankItem> = agg
            .into_iter()
            .map(|(dom, (id, up, dn, cc))| {
                let tot = up + dn;
                RankItem {
                    id,
                    key: dom.to_owned(),
                    name: dom.to_owned(),
                    sub_label: None,
                    target_group: None,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: cc,
                    child_count: 0,
                    share: (tot as f64) / denom,
                }
            })
            .collect();
        rank_and_limit(&mut out, filter.sorts.domain.as_deref(), 1000);
        out
    }

    pub fn query_app_processes(&self, filter: &TrafficFilter, app_id: u32) -> Vec<RankItem> {
        let slot_count = self.metas.slots.len();
        let matched: Vec<bool> = self
            .metas
            .slots
            .iter()
            .map(|slot| {
                slot.as_ref().is_some_and(|s| {
                    s.meta.app_id == app_id && Self::matches_filters(&s.meta, filter, true)
                })
            })
            .collect();
        let mut slot_totals = vec![(0u64, 0u64, 0u64, false); slot_count];
        for frame in self.frames() {
            if frame.ts < filter.start_ts || frame.ts > filter.end_ts {
                continue;
            }
            for d in &frame.deltas {
                let idx = d.meta_id as usize;
                if !matched.get(idx).copied().unwrap_or(false) {
                    continue;
                }
                let acc = &mut slot_totals[idx];
                acc.0 += d.up_bytes;
                acc.1 += d.down_bytes;
                acc.2 += u64::from(d.conn_count);
                acc.3 = true;
            }
        }
        let mut agg: FxHashMap<u32, (&str, u64, u64, u64)> = FxHashMap::default();
        for (idx, (up, dn, cc, seen)) in slot_totals.into_iter().enumerate() {
            if !seen {
                continue;
            }
            let Some(meta) = self.metas.get(idx as u32) else {
                continue;
            };
            let e = agg
                .entry(meta.process_id)
                .or_insert((meta.process_name.as_str(), 0, 0, 0));
            e.1 += up;
            e.2 += dn;
            e.3 += cc;
        }
        let total: u64 = agg.values().map(|v| v.1 + v.2).sum();
        let denom = total.max(1) as f64;
        let mut out: Vec<RankItem> = agg
            .into_iter()
            .map(|(id, (name, up, dn, cc))| {
                let tot = up + dn;
                RankItem {
                    id,
                    key: name.to_owned(),
                    name: name.to_owned(),
                    sub_label: None,
                    target_group: None,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: cc,
                    child_count: 0,
                    share: (tot as f64) / denom,
                }
            })
            .collect();
        rank_and_limit(&mut out, filter.sorts.app.as_deref(), 500);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{SecondDelta, SecondMeta, SecondRingBuffer};
    use crate::db::query::TrafficFilter;
    use rustc_hash::FxHashMap;
    use std::sync::Arc;

    fn make_meta(
        entry_group: &str,
        exit_node: &str,
        proxy_type: u8,
        proxy_id: u32,
    ) -> Arc<SecondMeta> {
        Arc::new(SecondMeta {
            app_id: 1,
            app_key: "Safari".to_string(),
            app_name: "Safari".to_string(),
            process_id: 1,
            process_name: "Safari".to_string(),
            domain_id: 1,
            domain: "api.example.com".to_string(),
            root_domain: "example.com".to_string(),
            is_ip: false,
            proxy_id,
            exit_node: exit_node.to_string(),
            entry_group: entry_group.to_string(),
            chain_full: if entry_group == exit_node {
                exit_node.to_string()
            } else {
                format!("{entry_group} > {exit_node}")
            },
            proxy_type,
            rule_id: 1,
            rule_full: "MATCH".to_string(),
            rule_type: "MATCH".to_string(),
            protocol: 1,
        })
    }

    fn base_filter(start_ts: i64, end_ts: i64, scope: &str) -> TrafficFilter {
        TrafficFilter {
            sorts: Default::default(),
            start_ts,
            end_ts,
            only_proxy: scope == "proxy",
            traffic_scope: Some(scope.to_string()),
            protocol: None,
            include_apps: vec![],
            exclude_apps: vec![],
            include_processes: vec![],
            exclude_processes: vec![],
            include_domains: vec![],
            exclude_domains: vec![],
            include_exit_nodes: vec![],
            exclude_exit_nodes: vec![],
            include_entry_groups: vec![],
            include_rules: vec![],
            include_keywords: vec![],
            exclude_keywords: vec![],
        }
    }

    #[test]
    fn snapshots_survive_same_second_merges_and_eviction() {
        let mut ring = SecondRingBuffer {
            max_frames: 1,
            ..Default::default()
        };
        let d = SecondDelta {
            meta: make_meta("group", "exit", 1, 1),
            up_bytes: 3,
            down_bytes: 4,
            conn_count: 1,
        };
        ring.push_frame(1, vec![d.clone()]);
        assert_eq!(ring.metas.active_len(), 1);
        let snapshot = ring.clone();
        ring.push_frame(1, vec![d]);
        assert_eq!(ring.metas.active_len(), 1);
        assert_eq!(ring.recent_rate_series(1, 1).1, [8]);
        assert_eq!(
            ring.query_overview(
                &base_filter(1, 1, "proxy"),
                "root",
                "exit",
                &FxHashMap::default()
            )
            .total_conns,
            2
        );
        ring.push_frame(2, vec![]);
        assert_eq!(ring.earliest_ts(), Some(2));
        assert_eq!(
            ring.metas.active_len(),
            0,
            "evicted frame metadata must be reclaimed from side table"
        );
        assert_eq!(snapshot.recent_rate_series(1, 1).1, [4]);
        assert_eq!(snapshot.earliest_ts(), Some(1));
        assert_eq!(snapshot.metas.active_len(), 1);
        assert_eq!(
            snapshot
                .query_overview(
                    &base_filter(1, 1, "proxy"),
                    "root",
                    "exit",
                    &FxHashMap::default()
                )
                .proxy_down,
            4
        );
    }

    #[test]
    fn covers_range_rejects_historical_zoom_and_cold_start_gaps() {
        let mut ring = SecondRingBuffer::default();
        let now = 1_700_005_000;
        assert!(!ring.covers_range(now - 59, now, now));

        // Cold start: only 10 seconds buffered -> cannot cover full 60s window
        for ts in (now - 10)..=now {
            ring.push_frame(ts, vec![]);
        }
        assert!(!ring.covers_range(now - 59, now, now));
        assert!(ring.covers_range(now - 10, now, now));

        // Full 360s buffered covers both 1m and 5m live presets
        let mut full_ring = SecondRingBuffer::default();
        for ts in (now - 359)..=now {
            full_ring.push_frame(ts, vec![]);
        }
        assert!(full_ring.covers_range(now - 59, now, now));
        assert!(full_ring.covers_range(now - 299, now, now));
        assert!(full_ring.covers_range(now - 230, now - 180, now));
        // Historical 60s zoom 30 minutes ago must fall back to SQLite
        assert!(!full_ring.covers_range(now - 1860, now - 1800, now));
        // Span > 300s must fall back to SQLite
        assert!(!full_ring.covers_range(now - 301, now, now));
    }

    #[test]
    fn mixed_group_badge_and_reject_share_denominator_are_consistent() {
        let mut ring = SecondRingBuffer::default();
        let ts = 1_700_005_000;
        ring.push_frame(
            ts,
            vec![
                SecondDelta {
                    meta: make_meta("Auto", "DIRECT", 0, 1),
                    up_bytes: 100,
                    down_bytes: 300,
                    conn_count: 1,
                },
                SecondDelta {
                    meta: make_meta("Auto", "HK-01", 1, 2),
                    up_bytes: 100,
                    down_bytes: 300,
                    conn_count: 1,
                },
                SecondDelta {
                    meta: make_meta("Ads", "REJECT-TINYGIF", 2, 3),
                    up_bytes: 50,
                    down_bytes: 150,
                    conn_count: 1,
                },
            ],
        );

        let snap = ring.query_overview(
            &base_filter(ts, ts, "all"),
            "root",
            "group",
            &FxHashMap::default(),
        );
        // Total matched bytes = 400 (direct) + 400 (proxy) + 200 (reject) = 1000
        let auto = snap
            .top_proxies
            .iter()
            .find(|p| p.name == "Auto")
            .expect("Auto group");
        assert_eq!(
            auto.sub_label, None,
            "mixed policy group must not display DIRECT/REJECT badge"
        );
        assert!((auto.share - 0.8).abs() < 1e-6);

        let ads = snap
            .top_proxies
            .iter()
            .find(|p| p.name == "Ads")
            .expect("Ads group");
        assert_eq!(ads.sub_label.as_deref(), Some("REJECT"));
        assert!((ads.share - 0.2).abs() < 1e-6);
    }

    #[test]
    fn five_minute_window_uses_5s_buckets_without_dropping_bytes() {
        let mut ring = SecondRingBuffer::default();
        let now = 1_700_005_002i64; // intentionally not a multiple of 5
        let meta = make_meta("Proxy", "HK-01", 1, 1);
        for ts in (now - 359)..=now {
            ring.push_frame(
                ts,
                vec![SecondDelta {
                    meta: Arc::clone(&meta),
                    up_bytes: 10,
                    down_bytes: 20,
                    conn_count: 0,
                }],
            );
        }

        // 5m window (span = 299 > 120) -> 5s buckets, exact byte conservation
        let snap_5m = ring.query_overview(
            &base_filter(now - 299, now, "all"),
            "root",
            "exit",
            &FxHashMap::default(),
        );
        assert_eq!(snap_5m.bucket_sec, 5);
        assert_eq!(snap_5m.series.0.len(), 60);
        assert_eq!(snap_5m.series.1.iter().sum::<u64>(), 300 * 20);
        assert_eq!(snap_5m.series.2.iter().sum::<u64>(), 300 * 10);

        // Every phase of the current bucket, including a rollover, keeps exactly 60 points.
        for end in (now - 5)..=now {
            let current = end - end.rem_euclid(5);
            let start = current - 59 * 5;
            let filter = base_filter(start, end, "all");
            assert!(super::is_live_preset(&filter, end));
            let snap = ring.query_overview(&filter, "root", "exit", &FxHashMap::default());
            let (ts, down, up) = snap.series;
            assert_eq!(snap.bucket_sec, 5);
            assert_eq!(ts.len(), 60);
            assert_eq!((ts[0], ts[59]), (start, current));
            assert!(ts.windows(2).all(|w| w[1] - w[0] == 5));
            assert_eq!(down[..59], [5 * 20; 59]);
            assert_eq!(up[59], (end - current + 1) as u64 * 10);
            assert_eq!(down.iter().sum::<u64>(), snap.proxy_down);
            assert_eq!(up.iter().sum::<u64>(), snap.proxy_up);
        }

        // 1m window (span = 59 <= 120) -> stays 1s resolution with 60 points
        let snap_1m = ring.query_overview(
            &base_filter(now - 59, now, "all"),
            "root",
            "exit",
            &FxHashMap::default(),
        );
        assert_eq!(snap_1m.bucket_sec, 1);
        assert_eq!(snap_1m.series.0.len(), 60);
        assert_eq!(snap_1m.series.1.iter().sum::<u64>(), 60 * 20);
    }

    #[test]
    fn one_minute_warmup_stays_per_second_through_the_first_full_window() {
        let mut ring = SecondRingBuffer::default();
        let first = 1_700_005_019; // one second before a minute boundary
        let filter = base_filter(first - 59, first, "proxy");
        let empty = ring.partial_live_series(&filter, first).unwrap();
        assert_eq!(empty.step, 1);
        assert_eq!(empty.timestamps.len(), 60);
        assert!(empty.coverage.is_empty());
        assert!(ring.partial_live_series(&filter, first + 600).is_none());

        let proxy = make_meta("Group", "Route", 1, 1);
        let direct = make_meta("Group", "DIRECT", 0, 2);
        for elapsed in 0..=60 {
            let now = first + elapsed;
            ring.push_frame(
                now,
                vec![
                    SecondDelta {
                        meta: Arc::clone(&proxy),
                        up_bytes: 10,
                        down_bytes: 20,
                        conn_count: 0,
                    },
                    SecondDelta {
                        meta: Arc::clone(&direct),
                        up_bytes: 30,
                        down_bytes: 40,
                        conn_count: 0,
                    },
                ],
            );
            let filter = base_filter(now - 59, now, "proxy");
            let covered = ring.covers_range(filter.start_ts, now, now);
            assert_eq!(covered, elapsed >= 59);
            let mut snap = ring.query_overview(&filter, "root", "exit", &FxHashMap::default());
            if !covered {
                snap.proxy_down += 1_000;
                snap.bucket_sec = 60;
                snap.series = (vec![now - 60, now], vec![1_000, 20], vec![0, 10]);
                ring.partial_live_series(&filter, now)
                    .unwrap()
                    .apply_to(&mut snap);
                assert_eq!(snap.proxy_down, 1_000 + 20 * (elapsed as u64 + 1));
            }
            assert_eq!(snap.bucket_sec, 1);
            assert_eq!(snap.series.0, (now - 59..=now).collect::<Vec<_>>());
            assert_eq!(snap.coverage[0].start_ts, first.max(now - 59));
            let observed = (elapsed as u64 + 1).min(60);
            assert_eq!(snap.series.1.iter().sum::<u64>(), observed * 20);
            assert_eq!(snap.series.2.iter().sum::<u64>(), observed * 10);
            assert_eq!(snap.series.1[59], 20);
        }
    }

    #[test]
    fn five_minute_warmup_keeps_history_out_of_the_live_series() {
        let mut ring = SecondRingBuffer::default();
        let now = 1_700_005_000;
        let mut filter = base_filter(now - 295, now, "proxy");
        let empty = ring.partial_live_series(&filter, now).unwrap();
        assert!(empty.coverage.is_empty());
        assert_eq!(empty.timestamps.len(), 60);
        assert!(ring.partial_live_series(&filter, now + 600).is_none());
        assert!(ring
            .partial_live_series(&base_filter(now - 45, now, "proxy"), now)
            .is_none());

        let delta = |kind| SecondDelta {
            meta: make_meta("Group", "Route", kind, 1),
            up_bytes: 10,
            down_bytes: 20,
            conn_count: 1,
        };
        ring.push_frame(now - 12, vec![]);
        ring.push_frame(now - 6, vec![delta(0), delta(1)]);
        ring.push_frame(now - 5, vec![delta(1)]);
        ring.push_frame(now - 1, vec![delta(1)]);
        ring.push_frame(now, vec![delta(1)]);
        let mut snapshot = ring.query_overview(&filter, "root", "exit", &FxHashMap::default());
        // A previous session contributed to the stored totals, but has no 5s samples.
        snapshot.proxy_down += 1_000;
        snapshot.bucket_sec = 60;
        snapshot.series = (vec![now], vec![1_080], vec![40]);
        ring.partial_live_series(&filter, now)
            .unwrap()
            .apply_to(&mut snapshot);
        assert_eq!(snapshot.proxy_down, 1_080);
        assert_eq!(snapshot.bucket_sec, 5);
        assert_eq!(snapshot.coverage[0].start_ts, now - 15);
        assert_eq!(snapshot.earliest_ts, Some(now - 10));
        assert_eq!(snapshot.series.1[56..], [0, 20, 40, 20]);
        assert_eq!(snapshot.series.2[56..], [0, 10, 20, 10]);

        filter.exclude_apps.push(1);
        let hidden = ring.partial_live_series(&filter, now).unwrap();
        assert_eq!(hidden.first_active(), None);
        assert_eq!(hidden.down, vec![0; 60]);
    }

    #[test]
    fn recent_rate_series_returns_contiguous_60s_backfill() {
        let mut ring = SecondRingBuffer::default();
        let now = 1_700_005_000i64;
        let meta = make_meta("Proxy", "HK-01", 1, 1);
        ring.push_frame(
            now - 10,
            vec![SecondDelta {
                meta: Arc::clone(&meta),
                up_bytes: 120,
                down_bytes: 340,
                conn_count: 1,
            }],
        );
        ring.push_frame(
            now,
            vec![SecondDelta {
                meta,
                up_bytes: 50,
                down_bytes: 90,
                conn_count: 0,
            }],
        );
        let (ts, dn, up) = ring.recent_rate_series(now, 60);
        assert_eq!(ts.len(), 60);
        assert_eq!(ts[0], now - 59);
        assert_eq!(ts[59], now);
        assert_eq!(dn[49], 340);
        assert_eq!(up[49], 120);
        assert_eq!(dn[59], 90);
        assert_eq!(up[59], 50);
        assert_eq!(dn[0], 0);
    }

    #[test]
    fn audit_pages_preserve_ties_and_search_before_fifty_row_pagination() {
        use crate::db::routing::{routing_audit_from_ring, RoutingAuditRequest};
        use crate::db::time_range::{resolve_time_plan, CompareConfig, RangeIntent};

        let now = 1_750_000_000;
        let intent = RangeIntent::Rolling {
            preset: "1m".into(),
        };
        let plan =
            resolve_time_plan(&intent, None, &CompareConfig::default(), Some(now), 7, 90).unwrap();
        for tab in ["ip_and_unknown", "match_fallback", "split_route"] {
            let mut ring = SecondRingBuffer::default();
            let mut deltas = Vec::new();
            for id in (1..=53).rev() {
                for proxy_type in [0, 1] {
                    let mut meta =
                        make_meta("Group", "Node", proxy_type, u32::from(proxy_type) + 1);
                    let m = Arc::make_mut(&mut meta);
                    m.domain_id = id;
                    m.is_ip = tab == "ip_and_unknown";
                    m.root_domain = if m.is_ip {
                        format!("192.0.{id}.1")
                    } else {
                        format!("site{id:02}.example")
                    };
                    m.domain.clone_from(&m.root_domain);
                    deltas.push(SecondDelta {
                        meta,
                        up_bytes: 0,
                        down_bytes: 65536,
                        conn_count: 1,
                    });
                }
            }
            ring.push_frame(now - 1, deltas);
            let page = |offset, term: &str| {
                routing_audit_from_ring(
                    &ring,
                    &FxHashMap::default(),
                    &plan,
                    &RoutingAuditRequest {
                        audit_tab: tab.into(),
                        intent: intent.clone(),
                        zoom: None,
                        anchor_ts: Some(now),
                        filter: Default::default(),
                        hide_private_ips: true,
                        offset,
                        group_by_network: false,
                        search: term.into(),
                        min_bytes: 0,
                        min_mix_percent: 0,
                        limit: 50,
                    },
                )
                .unwrap()
            };
            let mut seen = Vec::new();
            for offset in [0, 50] {
                let response = page(offset, "nOdE");
                assert_eq!(response.total_count, 53);
                assert_eq!(response.has_more, offset == 0);
                if let Some(ip) = response.ip_unknown {
                    seen.extend(ip.ip_groups.into_iter().map(|item| item.prefix));
                }
                seen.extend(response.match_items.into_iter().map(|item| item.domain));
                seen.extend(response.split_items.into_iter().map(|item| item.domain));
                assert_eq!(seen.len(), if offset == 0 { 50 } else { 53 });
            }
            assert_eq!(page(0, "53").total_count, 1);
            assert_eq!(page(0, "no-such-entity").total_count, 0);
            assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{tab}");
        }
    }

    #[test]
    fn upload_ranking_before_limit_includes_the_only_uploader() {
        let mut ring = SecondRingBuffer::default();
        let deltas = (1..=2001)
            .map(|id| {
                let mut meta = make_meta("Group", "Node", 1, 1);
                let m = Arc::make_mut(&mut meta);
                m.domain_id = id;
                m.root_domain = format!("site{id}.example");
                SecondDelta {
                    meta,
                    up_bytes: if id == 2001 { 999 } else { 0 },
                    down_bytes: if id == 2001 { 0 } else { 1000 },
                    conn_count: 1,
                }
            })
            .collect();
        ring.push_frame(100, deltas);
        let mut filter = base_filter(100, 100, "proxy");
        filter.sorts.domain = Some("up".into());
        let snap = ring.query_overview(&filter, "root", "exit", &Default::default());
        assert_eq!(snap.top_domains.len(), super::LIVE_RANK_LIMIT);
        assert_eq!(snap.top_domains[0].up_bytes, 999);
    }

    #[test]
    fn protocol_filter_filters_ring_overview_and_processes() {
        let mut ring = SecondRingBuffer::default();
        let ts = 1_700_005_000i64;
        let tcp_meta = Arc::new(SecondMeta {
            app_id: 1,
            app_key: "Browser".to_string(),
            app_name: "Browser".to_string(),
            process_id: 10,
            process_name: "Browser-TCP".to_string(),
            domain_id: 1,
            domain: "tcp.example.com".to_string(),
            root_domain: "example.com".to_string(),
            is_ip: false,
            proxy_id: 1,
            exit_node: "HK-01".to_string(),
            entry_group: "Proxy".to_string(),
            chain_full: "Proxy > HK-01".to_string(),
            proxy_type: 1,
            rule_id: 1,
            rule_full: "MATCH".to_string(),
            rule_type: "MATCH".to_string(),
            protocol: 1,
        });
        let udp_meta = Arc::new(SecondMeta {
            app_id: 1,
            app_key: "Browser".to_string(),
            app_name: "Browser".to_string(),
            process_id: 11,
            process_name: "Browser-QUIC".to_string(),
            domain_id: 2,
            domain: "quic.example.com".to_string(),
            root_domain: "example.com".to_string(),
            is_ip: false,
            proxy_id: 1,
            exit_node: "HK-01".to_string(),
            entry_group: "Proxy".to_string(),
            chain_full: "Proxy > HK-01".to_string(),
            proxy_type: 1,
            rule_id: 1,
            rule_full: "MATCH".to_string(),
            rule_type: "MATCH".to_string(),
            protocol: 2,
        });

        ring.push_frame(
            ts,
            vec![
                SecondDelta {
                    meta: tcp_meta,
                    up_bytes: 100,
                    down_bytes: 400,
                    conn_count: 2,
                },
                SecondDelta {
                    meta: udp_meta,
                    up_bytes: 300,
                    down_bytes: 700,
                    conn_count: 3,
                },
            ],
        );

        let mut udp_filter = base_filter(ts, ts, "proxy");
        udp_filter.protocol = Some("udp".to_string());

        let snap = ring.query_overview(&udp_filter, "root", "exit", &FxHashMap::default());
        assert_eq!(snap.proxy_up, 300);
        assert_eq!(snap.proxy_down, 700);
        assert_eq!(snap.total_conns, 3);

        let procs = ring.query_app_processes(&udp_filter, 1);
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].name, "Browser-QUIC");
        assert_eq!(procs[0].total_bytes, 1000);
    }

    #[test]
    fn meta_side_table_interns_across_frames_and_reclaims_freed_slots() {
        let mut ring = SecondRingBuffer {
            max_frames: 3,
            ..Default::default()
        };
        let route_a = make_meta("Proxy", "HK-01", 1, 1);
        let route_b = make_meta("Proxy", "JP-02", 1, 2);

        // Push route_a across 3 frames using distinct Arcs with identical content.
        for ts in 1..=3 {
            ring.push_frame(
                ts,
                vec![SecondDelta {
                    meta: make_meta("Proxy", "HK-01", 1, 1),
                    up_bytes: 10,
                    down_bytes: 20,
                    conn_count: 1,
                }],
            );
        }
        assert_eq!(
            ring.metas.active_len(),
            1,
            "identical routes across frames share one side-table slot"
        );
        assert_eq!(std::mem::size_of::<super::RingDelta>(), 24);

        // Evict frames 1..=3 with frames 4..=6 referencing only route_b.
        for ts in 4..=6 {
            ring.push_frame(
                ts,
                vec![SecondDelta {
                    meta: Arc::clone(&route_b),
                    up_bytes: 5,
                    down_bytes: 15,
                    conn_count: 1,
                }],
            );
        }
        assert_eq!(
            ring.metas.active_len(),
            1,
            "evicted route_a slot must be freed once no frames reference it"
        );
        assert!(
            ring.metas.slots.len() <= 2,
            "freed side-table slots should be recycled rather than growing unbounded"
        );

        // Re-inserting route_a reuses the freed slot cleanly.
        ring.push_frame(
            7,
            vec![SecondDelta {
                meta: route_a,
                up_bytes: 1,
                down_bytes: 2,
                conn_count: 1,
            }],
        );
        assert_eq!(ring.metas.active_len(), 2);
        assert_eq!(ring.metas.slots.len(), 2);
    }

    #[test]
    fn keyword_filter_matches_ring_overview_processes_and_children() {
        let mut ring = SecondRingBuffer::default();
        let ts = 1_700_005_000i64;

        let chrome_gh = Arc::new(SecondMeta {
            app_id: 1,
            app_key: "/Applications/Google Chrome.app".into(),
            app_name: "Google Chrome".into(),
            process_id: 10,
            process_name: "Google Chrome Helper".into(),
            domain_id: 1,
            domain: "github.com".into(),
            root_domain: "github.com".into(),
            is_ip: false,
            proxy_id: 1,
            exit_node: "HK-01".into(),
            entry_group: "Proxy".into(),
            chain_full: "Proxy > HK-01".into(),
            proxy_type: 1,
            rule_id: 1,
            rule_full: "MATCH".into(),
            rule_type: "MATCH".into(),
            protocol: 1,
        });
        let safari_gapi = Arc::new(SecondMeta {
            app_id: 2,
            app_key: "com.apple.Safari".into(),
            app_name: "Safari".into(),
            process_id: 20,
            process_name: "Safari-Google".into(),
            domain_id: 2,
            domain: "daily-cloudcode.googleapis.com".into(),
            root_domain: "googleapis.com".into(),
            is_ip: false,
            proxy_id: 1,
            exit_node: "HK-01".into(),
            entry_group: "Proxy".into(),
            chain_full: "Proxy > HK-01".into(),
            proxy_type: 1,
            rule_id: 2,
            rule_full: "DOMAIN-SUFFIX,googleapis.com".into(),
            rule_type: "DOMAIN-SUFFIX".into(),
            protocol: 1,
        });
        let safari_ads = Arc::new(SecondMeta {
            app_id: 2,
            app_key: "com.apple.Safari".into(),
            app_name: "Safari".into(),
            process_id: 21,
            process_name: "Safari-Ads".into(),
            domain_id: 3,
            domain: "googleadsserving.cn".into(),
            root_domain: "googleadsserving.cn".into(),
            is_ip: false,
            proxy_id: 2,
            exit_node: "香港_02".into(),
            entry_group: "节点组".into(),
            chain_full: "节点组 > 香港_02".into(),
            proxy_type: 1,
            rule_id: 1,
            rule_full: "MATCH".into(),
            rule_type: "MATCH".into(),
            protocol: 1,
        });
        let safari_other = Arc::new(SecondMeta {
            app_id: 2,
            app_key: "com.apple.Safari".into(),
            app_name: "Safari".into(),
            process_id: 22,
            process_name: "Safari-Other".into(),
            domain_id: 4,
            domain: "example.org".into(),
            root_domain: "example.org".into(),
            is_ip: false,
            proxy_id: 1,
            exit_node: "HK-01".into(),
            entry_group: "Proxy".into(),
            chain_full: "Proxy > HK-01".into(),
            proxy_type: 1,
            rule_id: 1,
            rule_full: "MATCH".into(),
            rule_type: "MATCH".into(),
            protocol: 1,
        });

        ring.push_frame(
            ts,
            vec![
                SecondDelta {
                    meta: chrome_gh,
                    up_bytes: 20,
                    down_bytes: 80,
                    conn_count: 1,
                },
                SecondDelta {
                    meta: safari_gapi,
                    up_bytes: 50,
                    down_bytes: 150,
                    conn_count: 1,
                },
                SecondDelta {
                    meta: safari_ads,
                    up_bytes: 100,
                    down_bytes: 200,
                    conn_count: 1,
                },
                SecondDelta {
                    meta: safari_other,
                    up_bytes: 150,
                    down_bytes: 350,
                    conn_count: 1,
                },
            ],
        );

        let mut f_google = base_filter(ts, ts, "proxy");
        f_google.include_keywords = vec![" GOOGLE ".into()];
        let snap = ring.query_overview(&f_google, "root", "exit", &FxHashMap::default());
        assert_eq!(snap.proxy_up + snap.proxy_down, 600);
        assert_eq!(snap.total_conns, 3);

        let mut f_no_ads = f_google.clone();
        f_no_ads.exclude_keywords = vec!["ads".into()];
        let snap_no_ads = ring.query_overview(&f_no_ads, "root", "exit", &FxHashMap::default());
        assert_eq!(snap_no_ads.proxy_up + snap_no_ads.proxy_down, 300);

        // UTF-8 keyword matches proxy node
        let mut f_zh = base_filter(ts, ts, "proxy");
        f_zh.include_keywords = vec!["香港_02".into()];
        let snap_zh = ring.query_overview(&f_zh, "root", "exit", &FxHashMap::default());
        assert_eq!(snap_zh.proxy_up + snap_zh.proxy_down, 300);

        // Drill-down processes and domain children respect keyword filter
        let procs = ring.query_app_processes(&f_no_ads, 2);
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].name, "Safari-Google");

        let mut f_sub = base_filter(ts, ts, "proxy");
        f_sub.include_keywords = vec!["cloudcode".into()];
        let children = ring.query_domain_children(&f_sub, "googleapis.com");
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].name, "daily-cloudcode.googleapis.com");
    }
}
