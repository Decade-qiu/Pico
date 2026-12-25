use crate::db::query::{OverviewSnapshot, RankItem, TrafficFilter, TrafficScope};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::sync::Arc;

type NamedSetAgg = FxHashMap<u32, (String, String, u64, u64, u64, FxHashSet<String>)>;
type DomainAgg = FxHashMap<String, (u32, u64, u64, u64, FxHashSet<String>)>;
type ProxyAgg = FxHashMap<String, (u32, u8, u64, u64, u64)>;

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

pub struct SecondRingBuffer {
    frames: VecDeque<SecondFrame>,
    max_frames: usize,
}

impl Default for SecondRingBuffer {
    fn default() -> Self {
        Self {
            frames: VecDeque::with_capacity(128),
            max_frames: 120,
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
        let span = (end_ts - start_ts).clamp(1, 120) as usize;

        let mut proxy_up = 0u64;
        let mut proxy_down = 0u64;
        let mut direct_up = 0u64;
        let mut direct_down = 0u64;
        let mut total_conns = 0u64;

        let mut raw_points: FxHashMap<i64, (u64, u64)> = FxHashMap::default();
        let mut earliest_non_zero: Option<i64> = None;

        // App agg: app_id -> (key, name, up, down, conns, distinct_proc_names)
        let mut apps_agg: NamedSetAgg = FxHashMap::default();
        // Domain agg: key -> (id, up, down, conns, distinct_subdomains)
        let mut dom_agg: DomainAgg = FxHashMap::default();
        // Proxy agg: key -> (id, proxy_type, up, down, conns)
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
                    0,
                    0,
                    0,
                ));
                p_entry.2 += d.up_bytes;
                p_entry.3 += d.down_bytes;
                p_entry.4 += d.conn_count;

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
            TrafficScope::All => proxy_up + proxy_down + direct_up + direct_down,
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
            .map(|(name, (id, ptype, up, dn, cc))| {
                let tot = up + dn;
                let badge = match ptype {
                    0 => Some("DIRECT".to_string()),
                    2 => Some("REJECT".to_string()),
                    _ => None,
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
