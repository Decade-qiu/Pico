use crate::db::query::{OverviewSnapshot, RankItem, TrafficFilter, TrafficScope};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::sync::Arc;

type NamedSetAgg = FxHashMap<u32, (String, String, u64, u64, u64, FxHashSet<String>)>;
type DomainAgg = FxHashMap<String, (u32, u64, u64, u64, FxHashSet<String>)>;
/// key -> (proxy_id, min_proxy_type, max_proxy_type, up_bytes, down_bytes, conn_count)
type ProxyAgg = FxHashMap<String, (u32, u8, u8, u64, u64, u64)>;

#[derive(Debug, Clone)]
pub struct SecondMeta {
    pub app_id: u32,
    pub app_key: String,
    pub app_name: String,
    pub process_id: u32,
    pub process_name: String,
    pub domain_id: u32,
    pub domain: String,
    pub root_domain: String,
    pub proxy_id: u32,
    pub exit_node: String,
    pub entry_group: String,
    pub proxy_type: u8,
    pub rule_id: u32,
    pub rule_full: String,
    pub rule_type: String,
}

#[derive(Debug, Clone)]
pub struct SecondDelta {
    pub meta: Arc<SecondMeta>,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub conn_count: u64,
}

pub struct SecondFrame {
    pub ts: i64,
    pub deltas: Vec<SecondDelta>,
}

const MAX_RING_SPAN_SEC: i64 = 300;
const MAX_RING_FRAMES: usize = 360;

pub struct SecondRingBuffer {
    frames: VecDeque<SecondFrame>,
    max_frames: usize,
}

impl Default for SecondRingBuffer {
    fn default() -> Self {
        Self {
            frames: VecDeque::with_capacity(MAX_RING_FRAMES + 8),
            max_frames: MAX_RING_FRAMES,
        }
    }
}

impl SecondRingBuffer {
    pub fn push_frame(&mut self, ts: i64, deltas: Vec<SecondDelta>) {
        if let Some(last) = self.frames.back_mut() {
            if last.ts == ts {
                last.deltas.extend(deltas);
                return;
            }
        }
        if self.frames.len() >= self.max_frames {
            self.frames.pop_front();
        }
        self.frames.push_back(SecondFrame { ts, deltas });
    }

    pub fn earliest_ts(&self) -> Option<i64> {
        self.frames.front().map(|f| f.ts)
    }

    /// Returns true only when `[start_ts, end_ts]` is a live sub-5-minute window
    /// fully covered by the in-memory ring buffer; historical short zooms or
    /// cold-start windows fall back to SQLite `stats_minute`.
    pub fn covers_range(&self, start_ts: i64, end_ts: i64, now_ts: i64) -> bool {
        if end_ts < start_ts || end_ts - start_ts > MAX_RING_SPAN_SEC {
            return false;
        }
        if end_ts < now_ts - 5 {
            return false;
        }
        self.earliest_ts()
            .is_some_and(|earliest| earliest <= start_ts)
    }

    fn matches_filters(meta: &SecondMeta, filter: &TrafficFilter, respect_scope: bool) -> bool {
        if respect_scope {
            match filter.effective_scope() {
                TrafficScope::Proxy => {
                    if meta.proxy_type != 1 {
                        return false;
                    }
                }
                TrafficScope::Direct => {
                    if meta.proxy_type != 0 {
                        return false;
                    }
                }
                TrafficScope::All => {}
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

        true
    }

    pub fn query_overview(
        &self,
        filter: &TrafficFilter,
        domain_mode: &str,
        proxy_mode: &str,
        app_icons: &FxHashMap<u32, String>,
    ) -> OverviewSnapshot {
        let scope = filter.effective_scope();
        let start_ts = filter.start_ts;
        let end_ts = filter.end_ts.max(start_ts + 1);
        let span = (end_ts - start_ts).clamp(1, MAX_RING_SPAN_SEC) as usize;

        let mut proxy_up = 0u64;
        let mut proxy_down = 0u64;
        let mut direct_up = 0u64;
        let mut direct_down = 0u64;
        let mut all_total_bytes = 0u64;
        let mut total_conns = 0u64;

        let mut raw_points: FxHashMap<i64, (u64, u64)> = FxHashMap::default();
        let mut earliest_non_zero: Option<i64> = None;

        // App agg: app_id -> (key, name, up, down, conns, distinct_proc_names)
        let mut apps_agg: NamedSetAgg = FxHashMap::default();
        // Domain agg: key -> (id, up, down, conns, distinct_subdomains)
        let mut dom_agg: DomainAgg = FxHashMap::default();
        // Proxy agg: key -> (id, min_proxy_type, max_proxy_type, up, down, conns)
        let mut proxy_agg: ProxyAgg = FxHashMap::default();
        // Rule agg: rule_id -> (rule_full, rule_type, up, down, conns, groups)
        let mut rule_agg: NamedSetAgg = FxHashMap::default();

        for frame in &self.frames {
            if frame.ts < start_ts || frame.ts > end_ts {
                continue;
            }
            for d in &frame.deltas {
                // Summary totals respect dimension filters but keep proxy + direct side-by-side
                if Self::matches_filters(&d.meta, filter, false) {
                    all_total_bytes += d.up_bytes + d.down_bytes;
                    if d.meta.proxy_type == 1 {
                        proxy_up += d.up_bytes;
                        proxy_down += d.down_bytes;
                    } else if d.meta.proxy_type == 0 {
                        direct_up += d.up_bytes;
                        direct_down += d.down_bytes;
                    }
                }

                if !Self::matches_filters(&d.meta, filter, true) {
                    continue;
                }

                total_conns += d.conn_count;
                let pt = raw_points.entry(frame.ts).or_insert((0, 0));
                pt.0 += d.down_bytes;
                pt.1 += d.up_bytes;
                if (d.down_bytes > 0 || d.up_bytes > 0)
                    && earliest_non_zero.is_none_or(|cur| frame.ts < cur)
                {
                    earliest_non_zero = Some(frame.ts);
                }

                // App
                let app_entry = apps_agg.entry(d.meta.app_id).or_insert_with(|| {
                    (
                        d.meta.app_key.clone(),
                        d.meta.app_name.clone(),
                        0,
                        0,
                        0,
                        FxHashSet::default(),
                    )
                });
                app_entry.2 += d.up_bytes;
                app_entry.3 += d.down_bytes;
                app_entry.4 += d.conn_count;
                app_entry.5.insert(d.meta.process_name.clone());

                // Domain
                let dom_key = if domain_mode == "full" {
                    &d.meta.domain
                } else {
                    &d.meta.root_domain
                };
                let dom_entry = dom_agg
                    .entry(dom_key.clone())
                    .or_insert_with(|| (d.meta.domain_id, 0, 0, 0, FxHashSet::default()));
                dom_entry.1 += d.up_bytes;
                dom_entry.2 += d.down_bytes;
                dom_entry.3 += d.conn_count;
                dom_entry.4.insert(d.meta.domain.clone());

                // Proxy
                let p_key = if proxy_mode == "group" {
                    &d.meta.entry_group
                } else {
                    &d.meta.exit_node
                };
                let p_entry = proxy_agg.entry(p_key.clone()).or_insert((
                    d.meta.proxy_id,
                    d.meta.proxy_type,
                    d.meta.proxy_type,
                    0,
                    0,
                    0,
                ));
                p_entry.1 = p_entry.1.min(d.meta.proxy_type);
                p_entry.2 = p_entry.2.max(d.meta.proxy_type);
                p_entry.3 += d.up_bytes;
                p_entry.4 += d.down_bytes;
                p_entry.5 += d.conn_count;

                // Rule
                let r_entry = rule_agg.entry(d.meta.rule_id).or_insert_with(|| {
                    (
                        d.meta.rule_full.clone(),
                        d.meta.rule_type.clone(),
                        0,
                        0,
                        0,
                        FxHashSet::default(),
                    )
                });
                r_entry.2 += d.up_bytes;
                r_entry.3 += d.down_bytes;
                r_entry.4 += d.conn_count;
                if !d.meta.entry_group.trim().is_empty() {
                    r_entry.5.insert(d.meta.entry_group.clone());
                }
            }
        }

        let active_total_bytes = match scope {
            TrafficScope::Proxy => proxy_up + proxy_down,
            TrafficScope::Direct => direct_up + direct_down,
            TrafficScope::All => all_total_bytes,
        };
        let denom = active_total_bytes.max(1) as f64;

        let mut ts_col = Vec::with_capacity(span + 1);
        let mut down_col = Vec::with_capacity(span + 1);
        let mut up_col = Vec::with_capacity(span + 1);
        for ts in start_ts..=end_ts {
            let (dn, up) = raw_points.get(&ts).copied().unwrap_or((0, 0));
            ts_col.push(ts);
            down_col.push(dn);
            up_col.push(up);
        }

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
                        .is_some_and(|p| !p.eq_ignore_ascii_case(&name))
                {
                    1
                } else {
                    0
                };
                RankItem {
                    id,
                    key,
                    name,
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
        top_apps.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
        top_apps.truncate(500);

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
                    key: dom.clone(),
                    name: dom,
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
        top_domains.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
        top_domains.truncate(2000);

        let mut top_proxies: Vec<RankItem> = proxy_agg
            .into_iter()
            .map(|(name, (id, min_ptype, max_ptype, up, dn, cc))| {
                let tot = up + dn;
                let badge = if min_ptype == max_ptype {
                    match min_ptype {
                        0 => Some("DIRECT".to_string()),
                        2 => Some("REJECT".to_string()),
                        _ => None,
                    }
                } else {
                    None
                };
                RankItem {
                    id,
                    key: name.clone(),
                    name,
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
        top_proxies.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
        top_proxies.truncate(500);

        let mut top_rules: Vec<RankItem> = rule_agg
            .into_iter()
            .map(|(id, (full, rtype, up, dn, cc, groups))| {
                let tot = up + dn;
                let mut gvec: Vec<String> = groups.into_iter().collect();
                gvec.sort();
                let target_group = if gvec.is_empty() {
                    None
                } else {
                    Some(gvec.join(" · "))
                };
                RankItem {
                    id,
                    key: full.clone(),
                    name: full,
                    sub_label: Some(rtype),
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
        top_rules.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
        top_rules.truncate(500);

        OverviewSnapshot {
            proxy_up,
            proxy_down,
            direct_up,
            direct_down,
            total_conns,
            bucket_sec: 1,
            earliest_ts: earliest_non_zero,
            series: (ts_col, down_col, up_col),
            top_apps,
            top_domains,
            top_proxies,
            top_rules,
            coverage: Vec::new(),
        }
    }

    pub fn query_domain_children(
        &self,
        filter: &TrafficFilter,
        root_domain: &str,
    ) -> Vec<RankItem> {
        let mut agg: FxHashMap<String, (u32, u64, u64, u64)> = FxHashMap::default();
        for frame in &self.frames {
            if frame.ts < filter.start_ts || frame.ts > filter.end_ts {
                continue;
            }
            for d in &frame.deltas {
                if d.meta.root_domain != root_domain {
                    continue;
                }
                if !Self::matches_filters(&d.meta, filter, true) {
                    continue;
                }
                let e = agg
                    .entry(d.meta.domain.clone())
                    .or_insert((d.meta.domain_id, 0, 0, 0));
                e.1 += d.up_bytes;
                e.2 += d.down_bytes;
                e.3 += d.conn_count;
            }
        }
        let total: u64 = agg.values().map(|v| v.1 + v.2).sum();
        let denom = total.max(1) as f64;
        let mut out: Vec<RankItem> = agg
            .into_iter()
            .map(|(dom, (id, up, dn, cc))| {
                let tot = up + dn;
                RankItem {
                    id,
                    key: dom.clone(),
                    name: dom,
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
        out.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
        out.truncate(1000);
        out
    }

    pub fn query_app_processes(&self, filter: &TrafficFilter, app_id: u32) -> Vec<RankItem> {
        let mut agg: FxHashMap<u32, (String, u64, u64, u64)> = FxHashMap::default();
        for frame in &self.frames {
            if frame.ts < filter.start_ts || frame.ts > filter.end_ts {
                continue;
            }
            for d in &frame.deltas {
                if d.meta.app_id != app_id {
                    continue;
                }
                if !Self::matches_filters(&d.meta, filter, true) {
                    continue;
                }
                let e = agg
                    .entry(d.meta.process_id)
                    .or_insert_with(|| (d.meta.process_name.clone(), 0, 0, 0));
                e.1 += d.up_bytes;
                e.2 += d.down_bytes;
                e.3 += d.conn_count;
            }
        }
        let total: u64 = agg.values().map(|v| v.1 + v.2).sum();
        let denom = total.max(1) as f64;
        let mut out: Vec<RankItem> = agg
            .into_iter()
            .map(|(id, (name, up, dn, cc))| {
                let tot = up + dn;
                RankItem {
                    id,
                    key: name.clone(),
                    name,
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
        out.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
        out.truncate(500);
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
            proxy_id,
            exit_node: exit_node.to_string(),
            entry_group: entry_group.to_string(),
            proxy_type,
            rule_id: 1,
            rule_full: "MATCH".to_string(),
            rule_type: "MATCH".to_string(),
        })
    }

    fn base_filter(start_ts: i64, end_ts: i64, scope: &str) -> TrafficFilter {
        TrafficFilter {
            start_ts,
            end_ts,
            only_proxy: scope == "proxy",
            traffic_scope: Some(scope.to_string()),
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
        }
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
}
