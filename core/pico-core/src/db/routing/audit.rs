//! Shared audit aggregation for SQLite history and the live ring.
//! List requests collect counters only. Expandable rows have separate, scoped
//! queries so a single large network or a busy domain cannot inflate a page.
use super::*;
use crate::collector::normalizer::{PROXY_TYPE_UNKNOWN, UNKNOWN_RULE};
use crate::db::query::{TrafficFilter, TrafficScope};
use crate::state::contains_ascii;
use std::cmp::{Ordering, Reverse};

const MAX_DETAIL_LIMIT: usize = 50;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditDetail {
    IpMembers { prefix: String },
    UnknownApp,
    UnknownRouting,
    SplitPaths { domain: String, side: AuditSide },
    SplitDomains { domain: String, side: AuditSide },
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditSide {
    Proxy,
    Direct,
}

impl AuditSide {
    fn code(self) -> u8 {
        match self {
            Self::Proxy => PROXY_TYPE_PROXY,
            Self::Direct => PROXY_TYPE_DIRECT,
        }
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditDetailResponse {
    pub total_count: usize,
    pub members: Vec<IpMemberDto>,
    pub targets: Vec<UnknownTargetBriefDto>,
    pub paths: Vec<AuditPathBriefDto>,
}

// Partition off the two unwanted ranges, then only sort the visible page.
// All comparators include a unique key so equal byte totals paginate stably.
fn page<T>(
    mut rows: Vec<T>,
    request: &RoutingAuditRequest,
    max: usize,
    compare: impl Fn(&T, &T) -> Ordering,
) -> (Vec<T>, usize) {
    let total = rows.len();
    let start = (request.offset as usize).min(total);
    if start == total {
        return (Vec::new(), total);
    }
    let end = (start + (request.limit as usize).clamp(1, max)).min(total);
    if end < total {
        rows.select_nth_unstable_by(end, &compare);
        rows.truncate(end);
    }
    if start > 0 {
        rows.select_nth_unstable_by(start, &compare);
    }
    let mut visible: Vec<_> = rows.into_iter().skip(start).collect();
    visible.sort_unstable_by(compare);
    (visible, total)
}

impl RoutingAuditRequest {
    fn accepts(&self, bytes: u64) -> bool {
        bytes > 0 && bytes >= self.min_bytes
    }

    fn accepts_mix(&self, proxy: u64, direct: u64) -> bool {
        let smaller = proxy.min(direct);
        self.accepts(smaller)
            && u128::from(smaller) * 100
                >= (u128::from(proxy) + u128::from(direct)) * u128::from(self.min_mix_percent)
    }
}

// Text is borrowed for the duration of one row. Copy strings only when a new
// grouping key appears, not once per second/minute of activity.
struct Fact<'a> {
    bucket: i64,
    root: &'a str,
    domain: &'a str,
    is_ip: bool,
    app_id: u32,
    app_key: &'a str,
    app_name: &'a str,
    icon: Option<&'a str>,
    proxy_id: u32,
    chain: &'a str,
    exit: &'a str,
    entry: &'a str,
    proxy: u8,
    rule_type: &'a str,
    rule: &'a str,
    protocol: u8,
    bytes: u64,
    connections: u64,
}

impl Fact<'_> {
    fn matches(&self, needle: &str) -> bool {
        needle.is_empty()
            || [
                self.root,
                self.domain,
                self.app_key,
                self.app_name,
                self.exit,
                self.chain,
            ]
            .iter()
            .any(|s| contains_ascii(s, needle))
    }

    fn unknown_route(&self) -> bool {
        self.rule_type == UNKNOWN_RULE || self.proxy == PROXY_TYPE_UNKNOWN
    }
}

enum Source<'a> {
    History(&'a Connection),
    Live(&'a SecondRingBuffer, &'a FxHashMap<u32, String>),
}

struct Audit<'a> {
    plan: &'a ResolvedTimePlan,
    request: &'a RoutingAuditRequest,
    source: Source<'a>,
    filter: TrafficFilter,
    needle: String,
}

impl<'a> Audit<'a> {
    fn new(
        plan: &'a ResolvedTimePlan,
        request: &'a RoutingAuditRequest,
        source: Source<'a>,
    ) -> Self {
        Self {
            plan,
            request,
            source,
            needle: request.search.trim().to_ascii_lowercase(),
            filter: request
                .filter
                .to_traffic_filter(plan.display_start_ts, plan.query_end_ts),
        }
    }

    fn visit(
        &self,
        detail: Option<&AuditDetail>,
        mut consume: impl FnMut(Fact<'_>),
    ) -> Result<(), String> {
        let mut filter = self.filter.clone();
        let split = self.request.audit_tab == "split_route"
            || matches!(
                detail,
                Some(AuditDetail::SplitPaths { .. } | AuditDetail::SplitDomains { .. })
            );
        if split {
            filter.traffic_scope = Some("proxy_and_direct".into());
            filter.only_proxy = false;
        }
        // Unknown routing includes missing exits even when the main IP table is proxy-only.
        let scoped = !matches!(detail, Some(AuditDetail::UnknownRouting))
            && (detail.is_some() || self.request.audit_tab != "ip_and_unknown");
        match self.source {
            Source::Live(ring, icons) => {
                for frame in ring.frames() {
                    if frame.ts < filter.start_ts || frame.ts >= filter.end_ts {
                        continue;
                    }
                    for delta in &frame.deltas {
                        let Some(m) = ring.meta(delta.meta_id) else {
                            continue;
                        };
                        let bytes = delta.up_bytes + delta.down_bytes;
                        if bytes == 0 || !SecondRingBuffer::matches_filters(m, &filter, scoped) {
                            continue;
                        }
                        consume(Fact {
                            bucket: frame.ts - frame.ts.rem_euclid(5),
                            root: &m.root_domain,
                            domain: &m.domain,
                            is_ip: m.is_ip,
                            app_id: m.app_id,
                            app_name: &m.app_name,
                            app_key: &m.app_key,
                            icon: icons.get(&m.app_id).map(String::as_str),
                            proxy_id: m.proxy_id,
                            chain: &m.chain_full,
                            exit: &m.exit_node,
                            entry: &m.entry_group,
                            proxy: m.proxy_type,
                            rule_type: &m.rule_type,
                            rule: &m.rule_full,
                            protocol: m.protocol,
                            bytes,
                            connections: u64::from(delta.conn_count),
                        });
                    }
                }
                Ok(())
            }
            Source::History(conn) => {
                let source = build_fact_source(
                    to_query_tier(self.plan.data_tier),
                    filter.start_ts,
                    filter.end_ts,
                    read_meta_i64(conn, "last_hourly_rollup_ts"),
                    read_meta_i64(conn, "last_daily_rollup_ts"),
                    filter.has_process_filter(),
                );
                let (mut conditions, mut args) = build_where(
                    &filter,
                    source.effective_start_ts,
                    source.effective_end_ts,
                    scoped,
                );
                match detail {
                    Some(AuditDetail::IpMembers { .. }) => conditions.push_str(" AND dr.is_ip=1"),
                    Some(AuditDetail::UnknownApp) => {
                        conditions.push_str(" AND lower(a.app_key)='unknown'")
                    }
                    Some(AuditDetail::UnknownRouting) => {
                        conditions.push_str(" AND (r.rule_type=? OR p.proxy_type=?)");
                        args.push(SqlValue::Text(UNKNOWN_RULE.to_owned()));
                        args.push(SqlValue::Integer(PROXY_TYPE_UNKNOWN.into()));
                    }
                    Some(AuditDetail::SplitPaths { domain, side }) => {
                        conditions.push_str(" AND dr.is_ip=0 AND dr.domain=? AND p.proxy_type=?");
                        args.push(SqlValue::Text(domain.clone()));
                        args.push(SqlValue::Integer(side.code().into()));
                    }
                    Some(AuditDetail::SplitDomains { domain, side }) => {
                        conditions.push_str(
                            " AND dr.is_ip=0 AND dr.domain=? AND p.proxy_type=? AND d.id!=d.root_id",
                        );
                        args.push(SqlValue::Text(domain.clone()));
                        args.push(SqlValue::Integer(side.code().into()));
                    }
                    None if split => conditions.push_str(" AND dr.is_ip=0"),
                    None => {}
                }
                // Preserve bucket order for concurrent splits. Streaming counters
                // avoids a window-sized SQLite GROUP BY sorter on the other tabs.
                let order = if split && detail.is_none() {
                    "ORDER BY f.bucket_ts"
                } else {
                    ""
                };
                let search = !self.needle.is_empty();
                let paths = matches!(detail, Some(AuditDetail::SplitPaths { .. }));
                let app = search
                    || self.request.audit_tab == "ip_and_unknown"
                    || matches!(detail, Some(AuditDetail::UnknownApp));
                let rule = !split || paths || matches!(detail, Some(AuditDetail::UnknownRouting));
                let app_join = if app {
                    "JOIN dim_apps a ON f.app_id=a.id"
                } else {
                    ""
                };
                let rule_join = if rule {
                    "JOIN dim_rules r ON r.id=f.rule_id"
                } else {
                    ""
                };
                let app_key = if app { "a.app_key" } else { "NULL" };
                let app_name = if search { "a.display_name" } else { "NULL" };
                let domain = if search || matches!(detail, Some(AuditDetail::SplitDomains { .. })) {
                    "d.domain"
                } else {
                    "NULL"
                };
                let rule_type = if rule { "r.rule_type" } else { "NULL" };
                let rule_full = if paths { "r.rule_full" } else { "NULL" };
                let chain = if paths || search {
                    "p.chain_full"
                } else {
                    "NULL"
                };
                let exit = if search || detail.is_some() {
                    "p.exit_node"
                } else {
                    "NULL"
                };
                let entry = if split || search {
                    "p.entry_group"
                } else {
                    "NULL"
                };
                let sql = format!(
                    "SELECT f.bucket_ts, dr.domain, {domain}, dr.is_ip,
                    f.app_id, {app_key}, {app_name}, f.proxy_id,
                    {chain}, {exit}, {entry}, p.proxy_type,
                    {rule_type}, {rule_full}, f.protocol, f.up_bytes+f.down_bytes, f.conn_count
                    FROM {} {app_join}
                    JOIN dim_domains d ON f.domain_id=d.id JOIN dim_domains dr ON dr.id=d.root_id
                    JOIN dim_proxies p ON p.id=f.proxy_id {rule_join}
                    WHERE {conditions} AND (f.up_bytes>0 OR f.down_bytes>0) {order}",
                    source.sql
                );
                let mut stmt = conn.prepare_cached(&sql).map_err(|e| e.to_string())?;
                let mut rows = stmt
                    .query(params_from_iter(args))
                    .map_err(|e| e.to_string())?;
                while let Some(row) = rows.next().map_err(|e| e.to_string())? {
                    let field = |idx: usize| row.get_ref(idx).map_err(|e| e.to_string());
                    let text = |idx: usize| {
                        field(idx)?
                            .as_str_or_null()
                            .map(Option::unwrap_or_default)
                            .map_err(|e| e.to_string())
                    };
                    consume(Fact {
                        bucket: row.get(0).map_err(|e| e.to_string())?,
                        root: text(1)?,
                        domain: text(2)?,
                        is_ip: row.get(3).map_err(|e| e.to_string())?,
                        app_id: row.get(4).map_err(|e| e.to_string())?,
                        app_key: text(5)?,
                        app_name: text(6)?,
                        icon: None,
                        proxy_id: row.get(7).map_err(|e| e.to_string())?,
                        chain: text(8)?,
                        exit: text(9)?,
                        entry: text(10)?,
                        proxy: row.get(11).map_err(|e| e.to_string())?,
                        rule_type: text(12)?,
                        rule: text(13)?,
                        protocol: row.get(14).map_err(|e| e.to_string())?,
                        bytes: row.get(15).map_err(|e| e.to_string())?,
                        connections: row.get(16).map_err(|e| e.to_string())?,
                    });
                }
                Ok(())
            }
        }
    }
}

#[derive(Default)]
struct Traffic {
    total: u64,
    proxy: u64,
    direct: u64,
    tcp: u64,
    udp: u64,
    connections: u64,
}

impl Traffic {
    fn add(&mut self, f: &Fact<'_>) {
        self.total += f.bytes;
        self.connections += f.connections;
        match f.proxy {
            PROXY_TYPE_PROXY => self.proxy += f.bytes,
            PROXY_TYPE_DIRECT => self.direct += f.bytes,
            _ => {}
        }
        match f.protocol {
            1 => self.tcp += f.bytes,
            2 => self.udp += f.bytes,
            _ => {}
        }
    }
}

fn counter<'a, T: Default>(map: &'a mut FxHashMap<String, T>, key: &str) -> &'a mut T {
    if !map.contains_key(key) {
        map.insert(key.to_owned(), T::default());
    }
    map.get_mut(key).expect("inserted grouping key")
}

#[derive(Default)]
struct AppTotal {
    key: String,
    name: String,
    icon: Option<String>,
    bytes: u64,
}
#[derive(Default)]
struct ExitTotal {
    chain: String,
    exit: String,
    entry: String,
    proxy: u8,
    bytes: u64,
}

#[derive(Default)]
struct MainRow {
    traffic: Traffic,
    matched: bool,
    apps: FxHashMap<u32, AppTotal>,
    chains: FxHashMap<u32, ExitTotal>,
}

impl MainRow {
    fn add(&mut self, f: &Fact<'_>, needle: &str) {
        self.traffic.add(f);
        self.matched = self.matched || f.matches(needle);
        self.apps
            .entry(f.app_id)
            .or_insert_with(|| AppTotal {
                key: f.app_key.into(),
                name: f.app_name.into(),
                icon: f.icon.map(str::to_owned),
                bytes: 0,
            })
            .bytes += f.bytes;
        let exit = self.chains.entry(f.proxy_id).or_default();
        if exit.bytes == 0 {
            exit.chain = f.chain.to_owned();
            exit.exit = f.exit.to_owned();
            exit.entry = f.entry.to_owned();
            exit.proxy = f.proxy;
        }
        exit.bytes += f.bytes;
    }

    fn app_id(&self) -> u32 {
        self.apps
            .iter()
            .max_by_key(|(id, app)| (app.bytes, Reverse(**id)))
            .map_or(0, |(id, _)| *id)
    }

    fn leaders(mut self) -> (u32, AppTotal, ExitTotal) {
        let id = self.app_id();
        let app = self.apps.remove(&id).unwrap_or_default();
        let exit = self
            .chains
            .into_values()
            .max_by(|a, b| a.bytes.cmp(&b.bytes).then_with(|| b.chain.cmp(&a.chain)))
            .unwrap_or_default();
        (id, app, exit)
    }
}

#[derive(Default)]
struct MatchRow {
    main: MainRow,
    total: u64,
    is_ip: bool,
}

#[derive(Default)]
struct SplitRow {
    main: MainRow,
    bucket: Option<(i64, u8)>,
    concurrent: bool,
    proxy_tcp: u64,
    proxy_udp: u64,
}

#[derive(Default)]
struct IpRow {
    main: MainRow,
    class: String,
    v6: bool,
    count: usize,
}

#[derive(Default)]
struct Target {
    traffic: Traffic,
    unknown_rule: u64,
    unknown_exit: u64,
    rule_conns: u64,
    exit_conns: u64,
    exits: FxHashMap<String, u64>,
}

impl Target {
    fn add(&mut self, f: &Fact<'_>, with_exits: bool) {
        self.traffic.add(f);
        if f.rule_type == UNKNOWN_RULE {
            self.unknown_rule += f.bytes;
            self.rule_conns += f.connections;
        }
        if f.proxy == PROXY_TYPE_UNKNOWN {
            self.unknown_exit += f.bytes;
            self.exit_conns += f.connections;
        }
        if with_exits {
            *counter(&mut self.exits, f.exit) += f.bytes;
        }
    }
    fn top_exit(self) -> String {
        self.exits
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .map(|(key, _)| key)
            .unwrap_or_default()
    }
}

fn traffic_order(a: (&str, u64), b: (&str, u64)) -> Ordering {
    b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0))
}

impl Audit<'_> {
    // Resolve only the page's winning apps and chains. Include ties so
    // the lexical chain tie-break stays identical to the live ring.
    fn page_labels<'a>(
        &self,
        rows: impl Iterator<Item = &'a mut MainRow>,
        paths: bool,
    ) -> Result<(), String> {
        let Source::History(conn) = self.source else {
            return Ok(());
        };
        let mut apps = FxHashMap::<u32, Vec<&mut AppTotal>>::default();
        let mut chains = FxHashMap::<u32, Vec<&mut ExitTotal>>::default();
        for row in rows {
            let id = row.app_id();
            if let Some(app) = row.apps.get_mut(&id) {
                apps.entry(id).or_default().push(app);
            }
            if paths && self.needle.is_empty() {
                let max = row
                    .chains
                    .values()
                    .map(|v| v.bytes)
                    .max()
                    .unwrap_or_default();
                for (&id, chain) in &mut row.chains {
                    if chain.bytes == max {
                        chains.entry(id).or_default().push(chain);
                    }
                }
            }
        }
        if !apps.is_empty() {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT id,app_key,display_name,icon_cache FROM dim_apps
                     WHERE id IN (SELECT value FROM json_each(?))",
                )
                .map_err(|e| e.to_string())?;
            let ids = serde_json::to_string(&apps.keys().collect::<Vec<_>>())
                .map_err(|e| e.to_string())?;
            let mut labels = stmt.query([ids]).map_err(|e| e.to_string())?;
            while let Some(r) = labels.next().map_err(|e| e.to_string())? {
                let id: u32 = r.get(0).map_err(|e| e.to_string())?;
                for app in apps.remove(&id).unwrap_or_default() {
                    app.key = r.get(1).map_err(|e| e.to_string())?;
                    app.name = r.get(2).map_err(|e| e.to_string())?;
                    app.icon = r.get(3).map_err(|e| e.to_string())?;
                }
            }
        }
        if !chains.is_empty() {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT id,chain_full,exit_node,entry_group FROM dim_proxies
                     WHERE id IN (SELECT value FROM json_each(?))",
                )
                .map_err(|e| e.to_string())?;
            let ids = serde_json::to_string(&chains.keys().collect::<Vec<_>>())
                .map_err(|e| e.to_string())?;
            let mut labels = stmt.query([ids]).map_err(|e| e.to_string())?;
            while let Some(r) = labels.next().map_err(|e| e.to_string())? {
                let id: u32 = r.get(0).map_err(|e| e.to_string())?;
                for chain in chains.remove(&id).unwrap_or_default() {
                    chain.chain = r.get(1).map_err(|e| e.to_string())?;
                    chain.exit = r.get(2).map_err(|e| e.to_string())?;
                    chain.entry = r.get(3).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    fn list(&self) -> Result<RoutingAuditResponse, String> {
        let semantics_v2_ts = match self.source {
            Source::Live(..) => None,
            Source::History(conn) => {
                Some(read_meta_i64(conn, "routing_semantics_v2_ts")).filter(|v| *v > 0)
            }
        };
        let mut result = RoutingAuditResponse {
            audit_tab: self.request.audit_tab.clone(),
            range: self.plan.to_range_meta(),
            semantics_v2_ts,
            crosses_semantics_cutoff: semantics_v2_ts
                .is_some_and(|ts| self.plan.display_start_ts < ts),
            scope_ignored_for_audit: self.request.audit_tab == "split_route"
                && matches!(
                    self.filter.effective_scope(),
                    TrafficScope::Proxy | TrafficScope::Direct
                ),
            total_count: 0,
            has_more: false,
            split_items: Vec::new(),
            match_items: Vec::new(),
            ip_unknown: None,
        };
        let total = match self.request.audit_tab.as_str() {
            "split_route" => self.split(&mut result)?,
            "match_fallback" => self.matches(&mut result)?,
            _ => self.ip(&mut result)?,
        };
        result.total_count = total as u64;
        result.has_more = self
            .request
            .offset
            .saturating_add(self.request.limit.clamp(1, MAX_AUDIT_LIMIT))
            < result.total_count;
        Ok(result)
    }

    fn split(&self, result: &mut RoutingAuditResponse) -> Result<usize, String> {
        let mut map = FxHashMap::<String, SplitRow>::default();
        self.visit(None, |f| {
            if f.is_ip {
                return;
            }
            let item = counter(&mut map, f.root);
            item.main.add(&f, &self.needle);
            // Both sources are ordered by time. A single previous bucket per
            // domain suffices even for a long window.
            if let Some((ts, previous)) = item.bucket {
                if ts == f.bucket && previous != f.proxy {
                    item.concurrent = true;
                }
            }
            item.bucket = Some((f.bucket, f.proxy));
            if f.proxy == PROXY_TYPE_PROXY {
                match f.protocol {
                    1 => item.proxy_tcp += f.bytes,
                    2 => item.proxy_udp += f.bytes,
                    _ => {}
                }
            }
        })?;
        let candidates = map
            .into_iter()
            .filter(|(_, item)| {
                let t = &item.main.traffic;
                item.main.matched && self.request.accepts_mix(t.proxy, t.direct)
            })
            .collect();
        let (mut visible, total) = page(
            candidates,
            self.request,
            MAX_AUDIT_LIMIT as usize,
            |a, b| {
                let at = &a.1.main.traffic;
                let bt = &b.1.main.traffic;
                bt.proxy
                    .min(bt.direct)
                    .cmp(&at.proxy.min(at.direct))
                    .then_with(|| traffic_order((&a.0, at.total), (&b.0, bt.total)))
            },
        );
        self.page_labels(visible.iter_mut().map(|(_, r)| &mut r.main), false)?;
        result.split_items = visible
            .into_iter()
            .map(|(domain, item)| {
                let t = &item.main.traffic;
                let (total_bytes, proxy_bytes, direct_bytes) = (t.total, t.proxy, t.direct);
                let (direct_tcp_bytes, direct_udp_bytes) =
                    (t.tcp - item.proxy_tcp, t.udp - item.proxy_udp);
                let minor_bytes = proxy_bytes.min(direct_bytes);
                let mut entry_groups: Vec<_> = item
                    .main
                    .chains
                    .values()
                    .filter(|v| v.proxy == PROXY_TYPE_PROXY && !v.entry.is_empty())
                    .map(|v| v.entry.clone())
                    .collect();
                entry_groups.sort_unstable();
                entry_groups.dedup();
                let (id, app, _) = item.main.leaders();
                SplitRouteAuditItemDto {
                    domain,
                    total_bytes,
                    proxy_bytes,
                    direct_bytes,
                    minor_bytes,
                    minor_share: minor_bytes as f64 / total_bytes as f64,
                    concurrent_split: item.concurrent,
                    proxy_tcp_bytes: item.proxy_tcp,
                    proxy_udp_bytes: item.proxy_udp,
                    direct_tcp_bytes,
                    direct_udp_bytes,
                    top_app_id: Some(id),
                    top_app_key: app.key,
                    top_app_name: app.name,
                    top_app_icon: app.icon,
                    entry_groups,
                }
            })
            .collect();
        Ok(total)
    }

    fn matches(&self, result: &mut RoutingAuditResponse) -> Result<usize, String> {
        let mut map = FxHashMap::<String, MatchRow>::default();
        self.visit(None, |f| {
            let item = counter(&mut map, f.root);
            item.total += f.bytes;
            if f.rule_type.eq_ignore_ascii_case("match") {
                item.is_ip = f.is_ip;
                item.main.add(&f, &self.needle);
            }
        })?;
        let candidates = map
            .into_iter()
            .filter(|(_, item)| item.main.matched && self.request.accepts(item.main.traffic.total))
            .collect();
        let (mut visible, total) = page(
            candidates,
            self.request,
            MAX_AUDIT_LIMIT as usize,
            |a, b| {
                traffic_order(
                    (&a.0, a.1.main.traffic.total),
                    (&b.0, b.1.main.traffic.total),
                )
            },
        );
        self.page_labels(visible.iter_mut().map(|(_, r)| &mut r.main), true)?;
        result.match_items = visible
            .into_iter()
            .map(|(domain, item)| {
                let t = &item.main.traffic;
                let (match_bytes, proxy_bytes, direct_bytes, tcp_bytes, udp_bytes, conn_count) =
                    (t.total, t.proxy, t.direct, t.tcp, t.udp, t.connections);
                let (id, app, exit) = item.main.leaders();
                MatchFallbackAuditItemDto {
                    ip_class: if item.is_ip {
                        classify_ip_and_prefix(&domain).map(|x| x.1)
                    } else {
                        None
                    },
                    domain,
                    is_ip: item.is_ip,
                    match_bytes,
                    domain_total_bytes: item.total,
                    match_share: match_bytes as f64 / item.total as f64,
                    proxy_bytes,
                    direct_bytes,
                    tcp_bytes,
                    udp_bytes,
                    conn_count,
                    dominant_proxy_type: exit.proxy,
                    top_app_id: Some(id),
                    top_app_key: app.key,
                    top_app_name: app.name,
                    top_app_icon: app.icon,
                    top_app_share: app.bytes as f64 / match_bytes as f64,
                    top_chain: exit.chain,
                    top_exit: exit.exit,
                    top_entry_group: exit.entry,
                }
            })
            .collect();
        Ok(total)
    }

    fn ip(&self, result: &mut RoutingAuditResponse) -> Result<usize, String> {
        let mut map = FxHashMap::<String, IpRow>::default();
        let mut networks = FxHashMap::<String, String>::default();
        let mut apps = FxHashMap::<String, Target>::default();
        let mut routes = FxHashMap::<String, Target>::default();
        let mut grand_total = 0;
        let scope = self.filter.effective_scope();
        self.visit(None, |f| {
            if f.unknown_route() && f.matches(&self.needle) {
                counter(&mut routes, f.root).add(&f, false);
            }
            if !scope.includes(f.proxy) {
                return;
            }
            grand_total += f.bytes;
            if f.app_key.eq_ignore_ascii_case("unknown") && f.matches(&self.needle) {
                counter(&mut apps, f.root).add(&f, false);
            }
            if !f.is_ip {
                return;
            }
            let grouped = self.request.group_by_network;
            let prefix = if grouped {
                if !networks.contains_key(f.root) {
                    let (key, class, v6) = self.request.ip_key(f.root);
                    let group = counter(&mut map, &key);
                    group.count += 1;
                    group.class = class;
                    group.v6 = v6;
                    networks.insert(f.root.to_owned(), key);
                }
                &networks[f.root]
            } else {
                f.root
            };
            let group = counter(&mut map, prefix);
            if !grouped && group.count == 0 {
                let (_, class, v6) = self.request.ip_key(f.root);
                group.class = class;
                group.v6 = v6;
                group.count = 1;
            }
            group.main.add(&f, &self.needle);
        })?;
        let mut ip = IpAndUnknownAuditDto::default();
        let mut ua = UnknownAppSummaryDto::default();
        for target in apps
            .into_values()
            .filter(|v| self.request.accepts(v.traffic.total))
        {
            ua.total_bytes += target.traffic.total;
            ua.proxy_bytes += target.traffic.proxy;
            ua.direct_bytes += target.traffic.direct;
            ua.conn_count += target.traffic.connections;
            ua.target_count += 1;
        }
        if ua.total_bytes > 0 {
            ua.total_share = ua.total_bytes as f64 / grand_total as f64;
            ip.unknown_app = Some(ua);
        }
        let mut ur = UnknownRoutingSummaryDto::default();
        for target in routes
            .into_values()
            .filter(|v| self.request.accepts(v.traffic.total))
        {
            ur.unknown_rule_bytes += target.unknown_rule;
            ur.unknown_rule_conns += target.rule_conns;
            ur.unknown_exit_bytes += target.unknown_exit;
            ur.unknown_exit_conns += target.exit_conns;
            ur.target_count += 1;
        }
        if ur.target_count > 0 {
            ip.unknown_routing = Some(ur);
        }
        let candidates = map
            .into_iter()
            .filter(|(key, g)| {
                if !self.request.accepts(g.main.traffic.total)
                    || (!g.main.matched && !contains_ascii(key, &self.needle))
                {
                    return false;
                }
                if self.request.hide_private_ips && g.class == "private" {
                    ip.hidden_private_ip_count += 1;
                    ip.hidden_private_ip_bytes += g.main.traffic.total;
                    return false;
                }
                true
            })
            .collect();
        let (mut visible, total) = page(
            candidates,
            self.request,
            MAX_AUDIT_LIMIT as usize,
            |a, b| {
                (b.1.class == "fake_ip")
                    .cmp(&(a.1.class == "fake_ip"))
                    .then_with(|| {
                        traffic_order(
                            (&a.0, a.1.main.traffic.total),
                            (&b.0, b.1.main.traffic.total),
                        )
                    })
            },
        );
        self.page_labels(visible.iter_mut().map(|(_, r)| &mut r.main), true)?;
        ip.ip_groups = visible
            .into_iter()
            .map(|(prefix, g)| {
                let t = &g.main.traffic;
                let (total_bytes, proxy_bytes, direct_bytes, tcp_bytes, udp_bytes, conn_count) =
                    (t.total, t.proxy, t.direct, t.tcp, t.udp, t.connections);
                let (id, app, exit) = g.main.leaders();
                IpGroupAuditItemDto {
                    prefix,
                    ip_class: g.class,
                    is_ipv6: g.v6,
                    total_bytes,
                    proxy_bytes,
                    direct_bytes,
                    tcp_bytes,
                    udp_bytes,
                    conn_count,
                    ip_count: g.count as u64,
                    top_chain: exit.chain,
                    top_exit: exit.exit,
                    top_app_id: Some(id),
                    top_app_name: app.name,
                    top_app_key: app.key,
                    top_app_icon: app.icon,
                }
            })
            .collect();
        result.ip_unknown = Some(ip);
        Ok(total)
    }
}

impl Audit<'_> {
    fn detail(&self, detail: &AuditDetail) -> Result<AuditDetailResponse, String> {
        let mut result = AuditDetailResponse::default();
        match detail {
            AuditDetail::SplitPaths { domain, side } => {
                let mut paths = FxHashMap::<(String, String, String), Traffic>::default();
                self.visit(Some(detail), |f| {
                    if !f.is_ip && f.root == domain && f.proxy == side.code() {
                        paths
                            .entry((f.rule.into(), f.chain.into(), f.exit.into()))
                            .or_default()
                            .add(&f);
                    }
                })?;
                let (visible, total) = page(
                    paths.into_iter().collect(),
                    self.request,
                    MAX_DETAIL_LIMIT,
                    |a, b| b.1.total.cmp(&a.1.total).then_with(|| a.0.cmp(&b.0)),
                );
                result.total_count = total;
                result.paths = visible
                    .into_iter()
                    .map(
                        |((rule_full, chain_full, exit_node), t)| AuditPathBriefDto {
                            rule_full,
                            chain_full,
                            exit_node,
                            total_bytes: t.total,
                            tcp_bytes: t.tcp,
                            udp_bytes: t.udp,
                        },
                    )
                    .collect();
            }
            _ => {
                let mut map = FxHashMap::<String, Target>::default();
                let mut networks = FxHashMap::<String, bool>::default();
                self.visit(Some(detail), |f| {
                    let key = match detail {
                        AuditDetail::IpMembers { prefix } if f.is_ip => {
                            if !networks.contains_key(f.root) {
                                let (key, class, _) = classify_ip_and_prefix(f.root)
                                    .unwrap_or_else(|| (f.root.to_owned(), "public".into(), false));
                                networks.insert(
                                    f.root.into(),
                                    key == *prefix
                                        && (!self.request.hide_private_ips || class != "private"),
                                );
                            }
                            if !networks[f.root] {
                                return;
                            }
                            f.root
                        }
                        AuditDetail::UnknownApp
                            if f.app_key.eq_ignore_ascii_case("unknown")
                                && f.matches(&self.needle) =>
                        {
                            f.root
                        }
                        AuditDetail::UnknownRouting
                            if f.unknown_route() && f.matches(&self.needle) =>
                        {
                            f.root
                        }
                        AuditDetail::SplitDomains { domain, side }
                            if !f.is_ip
                                && f.root == domain
                                && f.proxy == side.code()
                                && f.domain != f.root =>
                        {
                            f.domain
                        }
                        _ => return,
                    };
                    counter(&mut map, key).add(&f, true);
                })?;
                // Network and split thresholds apply to the parent row only.
                // Unknown sections instead use the target as their unit of filtering.
                if matches!(
                    detail,
                    AuditDetail::UnknownApp | AuditDetail::UnknownRouting
                ) {
                    map.retain(|_, v| self.request.accepts(v.traffic.total));
                }
                let (visible, total) = page(
                    map.into_iter().collect(),
                    self.request,
                    MAX_DETAIL_LIMIT,
                    |a, b| traffic_order((&a.0, a.1.traffic.total), (&b.0, b.1.traffic.total)),
                );
                result.total_count = total;
                for (key, v) in visible {
                    let t = &v.traffic;
                    if matches!(detail, AuditDetail::IpMembers { .. }) {
                        result.members.push(IpMemberDto {
                            ip: key,
                            total_bytes: t.total,
                            proxy_bytes: t.proxy,
                            direct_bytes: t.direct,
                            tcp_bytes: t.tcp,
                            udp_bytes: t.udp,
                            top_exit: v.top_exit(),
                        });
                    } else {
                        result.targets.push(UnknownTargetBriefDto {
                            domain: key,
                            total_bytes: t.total,
                            conn_count: t.connections,
                            top_exit: v.top_exit(),
                        });
                    }
                }
            }
        }
        Ok(result)
    }
}

pub fn query_routing_audit_with_plan(
    conn: &mut Connection,
    plan: &ResolvedTimePlan,
    request: &RoutingAuditRequest,
) -> Result<RoutingAuditResponse, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    Audit::new(plan, request, Source::History(&tx)).list()
}

pub fn query_audit_detail_with_plan(
    conn: &mut Connection,
    plan: &ResolvedTimePlan,
    request: &RoutingAuditRequest,
    detail: &AuditDetail,
) -> Result<AuditDetailResponse, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    Audit::new(plan, request, Source::History(&tx)).detail(detail)
}

pub fn routing_audit_from_ring(
    ring: &SecondRingBuffer,
    icons: &FxHashMap<u32, String>,
    plan: &ResolvedTimePlan,
    request: &RoutingAuditRequest,
) -> Result<RoutingAuditResponse, String> {
    Audit::new(plan, request, Source::Live(ring, icons)).list()
}

pub fn audit_detail_from_ring(
    ring: &SecondRingBuffer,
    icons: &FxHashMap<u32, String>,
    plan: &ResolvedTimePlan,
    request: &RoutingAuditRequest,
    detail: &AuditDetail,
) -> Result<AuditDetailResponse, String> {
    Audit::new(plan, request, Source::Live(ring, icons)).detail(detail)
}

#[cfg(test)]
mod tests;
