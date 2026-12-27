use crate::collector::normalizer::{PROXY_TYPE_DIRECT, PROXY_TYPE_PROXY, PROXY_TYPE_REJECT};
use crate::collector::second_ring::SecondRingBuffer;
use crate::db::coverage::{evaluate_coverage, BucketCoverageState, LiveCoverageSnapshot};
use crate::db::history::HistoryDimensionFilter;
use crate::db::query::{
    build_app_proc_source, build_fact_source, build_where, read_meta_i64, QueryTier,
};
use crate::db::time_range::{
    DataTier, ExplicitRange, RangeIntent, ResolvedRangeMeta, ResolvedTimePlan,
};
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, TransactionBehavior};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const MAX_DRIFT_SLOTS: usize = 48;
const MAX_PROFILE_ROUTES: usize = 15;
const MAX_PROFILE_RELATED: usize = 15;
const MAX_PROFILE_SUB_ITEMS: usize = 25;
const DEFAULT_AUDIT_LIMIT: u64 = 50;
const MAX_AUDIT_LIMIT: u64 = 100;
mod audit;
pub use audit::*;

fn default_true() -> bool {
    true
}

fn default_audit_limit() -> u64 {
    DEFAULT_AUDIT_LIMIT
}

fn to_query_tier(tier: DataTier) -> QueryTier {
    match tier {
        DataTier::Second | DataTier::Minute => QueryTier::Minute,
        DataTier::Hour => QueryTier::Hour,
        DataTier::Day => QueryTier::Day,
    }
}

pub fn classify_ip_and_prefix(raw: &str) -> Option<(String, String, bool)> {
    let ip: IpAddr = raw.trim().parse().ok()?;
    match ip {
        IpAddr::V4(v4) => Some(classify_v4(v4)),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                Some(classify_v4(v4))
            } else {
                Some(classify_v6(v6))
            }
        }
    }
}

fn classify_v4(v4: Ipv4Addr) -> (String, String, bool) {
    let o = v4.octets();
    // Clash / Mihomo Fake-IP pool: 198.18.0.0/15
    if o[0] == 198 && (o[1] & 0xfe) == 18 {
        return ("198.18.0.0/15".to_string(), "fake_ip".to_string(), false);
    }
    let is_cgnat = o[0] == 100 && (o[1] & 0xc0) == 64;
    let is_private_or_local = v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_multicast()
        || v4.is_broadcast()
        || v4.is_unspecified()
        || o[0] == 0
        || is_cgnat;
    let prefix = format!("{}.{}.{}.0/24", o[0], o[1], o[2]);
    let cls = if is_private_or_local {
        "private"
    } else {
        "public"
    };
    (prefix, cls.to_string(), false)
}

fn classify_v6(v6: Ipv6Addr) -> (String, String, bool) {
    let s = v6.segments();
    let is_ula = (s[0] & 0xfe00) == 0xfc00;
    let is_link_local = (s[0] & 0xffc0) == 0xfe80;
    let is_private_or_local =
        v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || is_ula || is_link_local;
    let prefix = format!("{:x}:{:x}:{:x}::/48", s[0], s[1], s[2]);
    let cls = if is_private_or_local {
        "private"
    } else {
        "public"
    };
    (prefix, cls.to_string(), true)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityProfileRequest {
    /// "app" | "domain"
    pub entity_type: String,
    #[serde(default)]
    pub app_id: Option<u32>,
    #[serde(default)]
    pub app_key: Option<String>,
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub domain: Option<String>,
    pub intent: RangeIntent,
    #[serde(default)]
    pub zoom: Option<ExplicitRange>,
    #[serde(default)]
    pub anchor_ts: Option<i64>,
    #[serde(default)]
    pub filter: HistoryDimensionFilter,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileTotalsDto {
    pub proxy_up: u64,
    pub proxy_down: u64,
    pub direct_up: u64,
    pub direct_down: u64,
    pub reject_up: u64,
    pub reject_down: u64,
    pub unknown_up: u64,
    pub unknown_down: u64,
    pub tcp_bytes: u64,
    pub udp_bytes: u64,
    pub total_bytes: u64,
    pub total_conns: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftSlotSegmentDto {
    pub exit_node: String,
    pub proxy_type: u8,
    pub bytes: u64,
    pub share: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftSlotDto {
    pub start_ts: i64,
    pub end_ts: i64,
    pub total_bytes: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub coverage_state: BucketCoverageState,
    pub dominant_exit: Option<String>,
    pub dominant_proxy_type: Option<u8>,
    pub mixed: bool,
    pub segments: Vec<DriftSlotSegmentDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftLegendItemDto {
    pub exit_node: String,
    pub proxy_type: u8,
    pub total_bytes: u64,
    pub share: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservedRouteDto {
    pub rule_full: String,
    pub rule_type: String,
    pub chain_full: String,
    pub entry_group: String,
    pub exit_node: String,
    pub proxy_type: u8,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub total_bytes: u64,
    pub tcp_bytes: u64,
    pub udp_bytes: u64,
    pub conn_count: u64,
    pub share: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedEntityDto {
    pub id: Option<u32>,
    pub key: String,
    pub name: String,
    pub icon_cache: Option<String>,
    pub is_ip: bool,
    pub ip_class: Option<String>,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub total_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub conn_count: u64,
    pub top_rule: Option<String>,
    pub top_exit: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSubItemDto {
    pub id: Option<u32>,
    pub name: String,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub total_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub conn_count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityProfileResponse {
    pub entity_type: String,
    pub app_id: Option<u32>,
    pub app_key: Option<String>,
    pub display_name: String,
    pub icon_cache: Option<String>,
    pub domain: Option<String>,
    pub is_ip: bool,
    pub ip_class: Option<String>,
    pub range: ResolvedRangeMeta,
    pub data_tier: String,
    pub semantics_v2_ts: Option<i64>,
    pub crosses_semantics_cutoff: bool,
    pub totals: ProfileTotalsDto,
    pub drift_slots: Vec<DriftSlotDto>,
    pub drift_legend: Vec<DriftLegendItemDto>,
    pub routes: Vec<ObservedRouteDto>,
    pub related_entities: Vec<RelatedEntityDto>,
    pub sub_items: Vec<ProfileSubItemDto>,
    pub sub_items_archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingAuditRequest {
    /// "split_route" | "match_fallback" | "ip_and_unknown"
    pub audit_tab: String,
    pub intent: RangeIntent,
    #[serde(default)]
    pub zoom: Option<ExplicitRange>,
    #[serde(default)]
    pub anchor_ts: Option<i64>,
    #[serde(default)]
    pub filter: HistoryDimensionFilter,
    #[serde(default = "default_true")]
    pub hide_private_ips: bool,
    #[serde(default)]
    pub group_by_network: bool,
    #[serde(default)]
    pub search: String,
    #[serde(default)]
    pub min_bytes: u64,
    #[serde(default)]
    pub min_mix_percent: u8,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "default_audit_limit")]
    pub limit: u64,
}

impl RoutingAuditRequest {
    fn ip_key(&self, ip: &str) -> (String, String, bool) {
        let (prefix, class, v6) =
            classify_ip_and_prefix(ip).unwrap_or_else(|| (ip.to_owned(), "public".into(), false));
        (
            if self.group_by_network {
                prefix
            } else {
                ip.to_owned()
            },
            class,
            v6,
        )
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditPathBriefDto {
    pub rule_full: String,
    pub chain_full: String,
    pub exit_node: String,
    pub total_bytes: u64,
    pub tcp_bytes: u64,
    pub udp_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitRouteAuditItemDto {
    pub domain: String,
    pub total_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub minor_bytes: u64,
    pub minor_share: f64,
    pub concurrent_split: bool,
    pub proxy_tcp_bytes: u64,
    pub proxy_udp_bytes: u64,
    pub direct_tcp_bytes: u64,
    pub direct_udp_bytes: u64,
    pub top_app_id: Option<u32>,
    pub top_app_name: String,
    pub top_app_key: String,
    pub top_app_icon: Option<String>,
    pub entry_groups: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchFallbackAuditItemDto {
    pub domain: String,
    pub is_ip: bool,
    pub ip_class: Option<String>,
    pub match_bytes: u64,
    pub domain_total_bytes: u64,
    pub match_share: f64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub tcp_bytes: u64,
    pub udp_bytes: u64,
    pub conn_count: u64,
    pub dominant_proxy_type: u8,
    pub top_app_id: Option<u32>,
    pub top_app_name: String,
    pub top_app_key: String,
    pub top_app_icon: Option<String>,
    pub top_app_share: f64,
    pub top_chain: String,
    pub top_exit: String,
    pub top_entry_group: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IpMemberDto {
    pub ip: String,
    pub total_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub tcp_bytes: u64,
    pub udp_bytes: u64,
    pub top_exit: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IpGroupAuditItemDto {
    pub prefix: String,
    pub ip_class: String,
    pub is_ipv6: bool,
    pub total_bytes: u64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub tcp_bytes: u64,
    pub udp_bytes: u64,
    pub conn_count: u64,
    pub ip_count: u64,
    pub top_exit: String,
    pub top_chain: String,
    pub top_app_id: Option<u32>,
    pub top_app_name: String,
    pub top_app_key: String,
    pub top_app_icon: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownTargetBriefDto {
    pub domain: String,
    pub total_bytes: u64,
    pub conn_count: u64,
    pub top_exit: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnknownAppSummaryDto {
    pub total_bytes: u64,
    pub total_share: f64,
    pub proxy_bytes: u64,
    pub direct_bytes: u64,
    pub conn_count: u64,
    pub target_count: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnknownRoutingSummaryDto {
    pub unknown_rule_bytes: u64,
    pub unknown_rule_conns: u64,
    pub unknown_exit_bytes: u64,
    pub unknown_exit_conns: u64,
    pub target_count: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct IpAndUnknownAuditDto {
    pub hidden_private_ip_count: u64,
    pub hidden_private_ip_bytes: u64,
    pub ip_groups: Vec<IpGroupAuditItemDto>,
    pub unknown_app: Option<UnknownAppSummaryDto>,
    pub unknown_routing: Option<UnknownRoutingSummaryDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingAuditResponse {
    pub audit_tab: String,
    pub range: ResolvedRangeMeta,
    pub semantics_v2_ts: Option<i64>,
    pub crosses_semantics_cutoff: bool,
    pub scope_ignored_for_audit: bool,
    pub total_count: u64,
    pub has_more: bool,
    pub split_items: Vec<SplitRouteAuditItemDto>,
    pub match_items: Vec<MatchFallbackAuditItemDto>,
    pub ip_unknown: Option<IpAndUnknownAuditDto>,
}

fn build_drift_slots(
    raw_buckets: &[(i64, i64)],
    bucket_states: &[BucketCoverageState],
    max_slots: usize,
) -> (Vec<(i64, i64, BucketCoverageState)>, Vec<usize>) {
    let n = raw_buckets.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }
    if n <= max_slots {
        let slots = raw_buckets
            .iter()
            .enumerate()
            .map(|(i, &(s, e))| {
                let st = bucket_states
                    .get(i)
                    .copied()
                    .unwrap_or(BucketCoverageState::Collected);
                (s, e, st)
            })
            .collect();
        let mapping = (0..n).collect();
        return (slots, mapping);
    }

    let group_size = n.div_ceil(max_slots).max(1);
    let mut slots = Vec::with_capacity(n.div_ceil(group_size));
    let mut mapping = vec![0usize; n];
    for (slot_idx, chunk) in raw_buckets.chunks(group_size).enumerate() {
        let start_ts = chunk[0].0;
        let end_ts = chunk[chunk.len() - 1].1;
        let base_i = slot_idx * group_size;
        let mut any_collected = false;
        let mut any_uncollected = false;
        for j in 0..chunk.len() {
            mapping[base_i + j] = slot_idx;
            match bucket_states
                .get(base_i + j)
                .copied()
                .unwrap_or(BucketCoverageState::Collected)
            {
                BucketCoverageState::Collected | BucketCoverageState::Estimated => {
                    any_collected = true;
                }
                BucketCoverageState::Partial => {
                    any_collected = true;
                    any_uncollected = true;
                }
                BucketCoverageState::Uncollected | BucketCoverageState::Unknown => {
                    any_uncollected = true;
                }
                BucketCoverageState::Future => {}
            }
        }
        let state = if any_collected && any_uncollected {
            BucketCoverageState::Partial
        } else if any_collected {
            BucketCoverageState::Collected
        } else if any_uncollected {
            BucketCoverageState::Uncollected
        } else {
            BucketCoverageState::Future
        };
        slots.push((start_ts, end_ts, state));
    }
    (slots, mapping)
}

fn find_slot_index(slots: &[(i64, i64, BucketCoverageState)], ts: i64) -> Option<usize> {
    if slots.is_empty() {
        return None;
    }
    let idx = slots.partition_point(|s| s.1 <= ts);
    if idx < slots.len() && ts >= slots[idx].0 && ts < slots[idx].1 {
        Some(idx)
    } else if idx > 0 && ts >= slots[idx - 1].0 && ts < slots[idx - 1].1 {
        Some(idx - 1)
    } else {
        None
    }
}

fn finalize_drift(
    slot_defs: &[(i64, i64, BucketCoverageState)],
    slot_exits: Vec<FxHashMap<(String, u8), (u64, u64)>>,
) -> (Vec<DriftSlotDto>, Vec<DriftLegendItemDto>) {
    let mut global_exits: FxHashMap<(String, u8), u64> = FxHashMap::default();
    let mut grand_total = 0u64;
    let mut drift_slots = Vec::with_capacity(slot_defs.len());

    for (idx, &(start_ts, end_ts, coverage_state)) in slot_defs.iter().enumerate() {
        let map = &slot_exits[idx];
        let mut up_bytes = 0u64;
        let mut down_bytes = 0u64;
        let mut entries: Vec<(String, u8, u64)> = Vec::with_capacity(map.len());
        let mut has_direct = false;
        let mut has_proxy = false;

        for ((exit, ptype), &(u, d)) in map {
            let tot = u + d;
            if tot == 0 {
                continue;
            }
            up_bytes += u;
            down_bytes += d;
            if *ptype == PROXY_TYPE_DIRECT {
                has_direct = true;
            } else if *ptype == PROXY_TYPE_PROXY {
                has_proxy = true;
            }
            entries.push((exit.clone(), *ptype, tot));
            *global_exits.entry((exit.clone(), *ptype)).or_default() += tot;
            grand_total += tot;
        }
        let total_bytes = up_bytes + down_bytes;
        entries.sort_unstable_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

        let (dominant_exit, dominant_proxy_type, mixed) = if total_bytes == 0 || entries.is_empty()
        {
            (None, None, false)
        } else {
            let dom_share = (entries[0].2 as f64) / (total_bytes as f64);
            let is_mixed = dom_share < 0.90 || (has_direct && has_proxy);
            (Some(entries[0].0.clone()), Some(entries[0].1), is_mixed)
        };

        let segments = entries
            .into_iter()
            .take(3)
            .map(|(exit_node, proxy_type, bytes)| DriftSlotSegmentDto {
                exit_node,
                proxy_type,
                bytes,
                share: if total_bytes > 0 {
                    (bytes as f64) / (total_bytes as f64)
                } else {
                    0.0
                },
            })
            .collect();

        drift_slots.push(DriftSlotDto {
            start_ts,
            end_ts,
            total_bytes,
            up_bytes,
            down_bytes,
            coverage_state,
            dominant_exit,
            dominant_proxy_type,
            mixed,
            segments,
        });
    }

    let mut legend_entries: Vec<(String, u8, u64)> = global_exits
        .into_iter()
        .map(|((exit, ptype), b)| (exit, ptype, b))
        .collect();
    legend_entries.sort_unstable_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    let denom = grand_total.max(1) as f64;
    let drift_legend = legend_entries
        .into_iter()
        .take(5)
        .map(|(exit_node, proxy_type, total_bytes)| DriftLegendItemDto {
            exit_node,
            proxy_type,
            total_bytes,
            share: (total_bytes as f64) / denom,
        })
        .collect();

    (drift_slots, drift_legend)
}

fn record_totals(
    totals: &mut ProfileTotalsDto,
    proxy_type: u8,
    protocol: u8,
    up: u64,
    down: u64,
    conns: u64,
) {
    match proxy_type {
        PROXY_TYPE_PROXY => {
            totals.proxy_up += up;
            totals.proxy_down += down;
        }
        PROXY_TYPE_DIRECT => {
            totals.direct_up += up;
            totals.direct_down += down;
        }
        PROXY_TYPE_REJECT => {
            totals.reject_up += up;
            totals.reject_down += down;
        }
        _ => {
            totals.unknown_up += up;
            totals.unknown_down += down;
        }
    }
    if protocol == 1 {
        totals.tcp_bytes += up + down;
    } else if protocol == 2 {
        totals.udp_bytes += up + down;
    }
    totals.total_bytes += up + down;
    totals.total_conns += conns;
}

fn normalize_domain_target(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.parse::<IpAddr>().is_ok() {
        return trimmed;
    }
    psl::domain_str(&trimmed)
        .map(ToString::to_string)
        .unwrap_or(trimmed)
}

type ResolvedAppMeta = (Option<u32>, Option<String>, String, Option<String>);
type SubItemAccMap = FxHashMap<String, (Option<u32>, u64, u64, u64, u64, u64)>;

fn resolve_app_row(
    conn: &Connection,
    app_id: Option<u32>,
    app_key: Option<&str>,
    app_name: Option<&str>,
) -> Result<ResolvedAppMeta, String> {
    if let Some(id) = app_id {
        if let Ok(row) = conn.query_row(
            "SELECT id, app_key, display_name, icon_cache FROM dim_apps WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    Some(r.get::<_, u32>(0)?),
                    Some(r.get::<_, String>(1)?),
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        ) {
            return Ok(row);
        }
    }
    if let Some(key) = app_key.filter(|s| !s.trim().is_empty()) {
        if let Ok(row) = conn.query_row(
            "SELECT id, app_key, display_name, icon_cache FROM dim_apps WHERE app_key = ?1",
            [key],
            |r| {
                Ok((
                    Some(r.get::<_, u32>(0)?),
                    Some(r.get::<_, String>(1)?),
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        ) {
            return Ok(row);
        }
    }
    if let Some(name) = app_name.filter(|s| !s.trim().is_empty()) {
        if let Ok(row) = conn.query_row(
            "SELECT id, app_key, display_name, icon_cache FROM dim_apps WHERE display_name = ?1 COLLATE NOCASE LIMIT 1",
            [name],
            |r| {
                Ok((
                    Some(r.get::<_, u32>(0)?),
                    Some(r.get::<_, String>(1)?),
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        ) {
            return Ok(row);
        }
    }
    let fallback = app_name.or(app_key).unwrap_or("Unknown").to_string();
    Ok((app_id, app_key.map(ToString::to_string), fallback, None))
}

#[allow(clippy::too_many_arguments)]
pub fn query_entity_profile_with_plan(
    conn: &mut Connection,
    plan: &ResolvedTimePlan,
    request: &EntityProfileRequest,
    live_coverage: &LiveCoverageSnapshot,
    live_active_last_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<EntityProfileResponse, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;

    let semantics_v2_raw = read_meta_i64(&tx, "routing_semantics_v2_ts");
    let semantics_v2_ts = (semantics_v2_raw > 0).then_some(semantics_v2_raw);
    let crosses_semantics_cutoff = semantics_v2_ts
        .map(|ts| plan.display_start_ts < ts)
        .unwrap_or(false);
    let last_hourly = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let last_daily = read_meta_i64(&tx, "last_daily_rollup_ts");

    let is_app = request.entity_type == "app";
    let (
        resolved_app_id,
        resolved_app_key,
        display_name,
        icon_cache,
        resolved_domain,
        is_ip,
        ip_class,
    ) = if is_app {
        let (aid, akey, dname, ic) = resolve_app_row(
            &tx,
            request.app_id,
            request.app_key.as_deref(),
            request.app_name.as_deref(),
        )?;
        (aid, akey, dname, ic, None, false, None)
    } else {
        let raw = request.domain.as_deref().unwrap_or("").trim();
        let root = normalize_domain_target(raw);
        let ip_meta = classify_ip_and_prefix(&root);
        let is_ip = ip_meta.is_some();
        let ip_class = ip_meta.map(|(_, c, _)| c);
        (None, None, root.clone(), None, Some(root), is_ip, ip_class)
    };

    // Build filter targeting this entity (clear conflicting same-dimension filters, keep protocol/other filters)
    let mut filter = request
        .filter
        .to_traffic_filter(plan.display_start_ts, plan.query_end_ts);
    filter.traffic_scope = Some("all".to_string());
    filter.only_proxy = false;
    if is_app {
        filter.include_apps = resolved_app_id.map(|id| vec![id]).unwrap_or_default();
        filter.exclude_apps.clear();
        filter.include_processes.clear();
        filter.exclude_processes.clear();
    } else if let Some(dom) = &resolved_domain {
        filter.include_domains = vec![dom.clone()];
        filter.exclude_domains.clear();
    }

    let raw_buckets = &plan.buckets;
    let empty_totals = vec![0u64; raw_buckets.len()];
    let eval_cov = evaluate_coverage(
        &tx,
        live_coverage,
        live_active_last_ts,
        plan.display_start_ts,
        plan.display_end_ts,
        plan.cutoff_ts,
        raw_buckets,
        &empty_totals,
        plan.data_tier,
        retention_minute_days,
        retention_hour_days,
    )?;
    let (slot_defs, _mapping) =
        build_drift_slots(raw_buckets, &eval_cov.bucket_states, MAX_DRIFT_SLOTS);
    let mut slot_exits: Vec<FxHashMap<(String, u8), (u64, u64)>> =
        vec![FxHashMap::default(); slot_defs.len()];

    let mut totals = ProfileTotalsDto::default();
    let mut routes: Vec<ObservedRouteDto> = Vec::new();
    let mut related_entities: Vec<RelatedEntityDto> = Vec::new();
    let mut sub_items: Vec<ProfileSubItemDto> = Vec::new();
    let sub_items_archived = if is_app {
        plan.data_tier == DataTier::Day
    } else {
        plan.data_tier > DataTier::Minute
    };

    // If app couldn't be resolved to an ID in DB, return empty profile cleanly
    let can_query = if is_app {
        resolved_app_id.is_some()
    } else {
        resolved_domain.as_deref().is_some_and(|s| !s.is_empty())
    };

    if can_query {
        let fact_source = build_fact_source(
            to_query_tier(plan.data_tier),
            filter.start_ts,
            filter.end_ts,
            last_hourly,
            last_daily,
            filter.has_process_filter(),
        );
        let base_joins = format!(
            "FROM {} JOIN dim_proxies p ON f.proxy_id=p.id {}",
            fact_source.sql,
            filter.domain_joins()
        );
        let related_domains = if filter.domain_joins().is_empty() {
            "JOIN dim_domains d ON f.domain_id=d.id JOIN dim_domains dr ON d.root_id=dr.id"
        } else {
            ""
        };
        let (where_sql, params_sql) = build_where(
            &filter,
            fact_source.effective_start_ts,
            fact_source.effective_end_ts,
            false,
        );

        // 1. Totals + Drift slots (grouped by bucket_ts, exit_node, proxy_type, protocol)
        let drift_sql = format!(
            "SELECT f.bucket_ts, p.exit_node, p.proxy_type, f.protocol,
                    SUM(f.up_bytes), SUM(f.down_bytes), SUM(f.conn_count)
             {base_joins}
             WHERE {where_sql}
             GROUP BY f.bucket_ts, p.exit_node, p.proxy_type, f.protocol"
        );
        {
            let mut stmt = tx.prepare_cached(&drift_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_sql.clone()), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)? as u8,
                        r.get::<_, i64>(3)? as u8,
                        r.get::<_, i64>(4)? as u64,
                        r.get::<_, i64>(5)? as u64,
                        r.get::<_, i64>(6)? as u64,
                    ))
                })
                .map_err(|e| e.to_string())?;

            for row in rows.flatten() {
                let (bts, exit, ptype, proto, up, dn, cc) = row;
                record_totals(&mut totals, ptype, proto, up, dn, cc);
                if let Some(sidx) = find_slot_index(&slot_defs, bts) {
                    let entry = slot_exits[sidx].entry((exit, ptype)).or_default();
                    entry.0 += up;
                    entry.1 += dn;
                }
            }
        }

        // 2. Observed routing paths (rule_full + chain_full + exit_node + entry_group + proxy_type)
        let routes_sql = format!(
            "SELECT r.rule_full, r.rule_type, p.chain_full, p.entry_group, p.exit_node, p.proxy_type,
                    SUM(f.up_bytes), SUM(f.down_bytes),
                    SUM(CASE WHEN f.protocol = 1 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                    SUM(CASE WHEN f.protocol = 2 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                    SUM(f.conn_count)
             {base_joins} JOIN dim_rules r ON f.rule_id=r.id
             WHERE {where_sql}
             GROUP BY r.rule_full, r.rule_type, p.chain_full, p.entry_group, p.exit_node, p.proxy_type
             ORDER BY (SUM(f.up_bytes) + SUM(f.down_bytes)) DESC, r.rule_full ASC
             LIMIT {MAX_PROFILE_ROUTES}"
        );
        {
            let denom = totals.total_bytes.max(1) as f64;
            let mut stmt = tx.prepare_cached(&routes_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_sql.clone()), |r| {
                    let up = r.get::<_, i64>(6)? as u64;
                    let dn = r.get::<_, i64>(7)? as u64;
                    let tot = up + dn;
                    Ok(ObservedRouteDto {
                        rule_full: r.get(0)?,
                        rule_type: r.get(1)?,
                        chain_full: r.get(2)?,
                        entry_group: r.get(3)?,
                        exit_node: r.get(4)?,
                        proxy_type: r.get::<_, i64>(5)? as u8,
                        up_bytes: up,
                        down_bytes: dn,
                        total_bytes: tot,
                        tcp_bytes: r.get::<_, i64>(8)? as u64,
                        udp_bytes: r.get::<_, i64>(9)? as u64,
                        conn_count: r.get::<_, i64>(10)? as u64,
                        share: (tot as f64) / denom,
                    })
                })
                .map_err(|e| e.to_string())?;
            routes = rows.filter_map(Result::ok).collect();
        }

        // 3. Related entities (App -> top root domains; Domain -> top source apps)
        if is_app {
            let rel_sql = format!(
                "SELECT dr.domain, dr.is_ip, r.rule_full, p.exit_node, p.proxy_type,
                        SUM(f.up_bytes), SUM(f.down_bytes), SUM(f.conn_count)
                 {base_joins} {related_domains} JOIN dim_rules r ON f.rule_id=r.id
                 WHERE {where_sql}
                 GROUP BY dr.domain, dr.is_ip, r.rule_full, p.exit_node, p.proxy_type"
            );
            type RelDomAcc = (
                bool,
                u64,
                u64,
                u64,
                u64,
                u64,
                FxHashMap<String, u64>,
                FxHashMap<String, u64>,
            );
            let mut acc: FxHashMap<String, RelDomAcc> = FxHashMap::default();
            let mut stmt = tx.prepare_cached(&rel_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_sql.clone()), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)? != 0,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)? as u8,
                        r.get::<_, i64>(5)? as u64,
                        r.get::<_, i64>(6)? as u64,
                        r.get::<_, i64>(7)? as u64,
                    ))
                })
                .map_err(|e| e.to_string())?;

            for row in rows.flatten() {
                let (dom, dom_is_ip, rfull, exit, ptype, up, dn, cc) = row;
                let tot = up + dn;
                let entry = acc.entry(dom).or_insert_with(|| {
                    (
                        dom_is_ip,
                        0,
                        0,
                        0,
                        0,
                        0,
                        FxHashMap::default(),
                        FxHashMap::default(),
                    )
                });
                entry.1 += up;
                entry.2 += dn;
                if ptype == PROXY_TYPE_PROXY {
                    entry.3 += tot;
                } else if ptype == PROXY_TYPE_DIRECT {
                    entry.4 += tot;
                }
                entry.5 += cc;
                *entry.6.entry(rfull).or_default() += tot;
                *entry.7.entry(exit).or_default() += tot;
            }

            let mut list: Vec<RelatedEntityDto> = acc
                .into_iter()
                .map(|(dom, (dom_is_ip, up, dn, pb, db, cc, rmap, emap))| {
                    let top_rule = rmap.into_iter().max_by_key(|x| x.1).map(|x| x.0);
                    let top_exit = emap.into_iter().max_by_key(|x| x.1).map(|x| x.0);
                    let ip_cls = if dom_is_ip {
                        classify_ip_and_prefix(&dom).map(|(_, c, _)| c)
                    } else {
                        None
                    };
                    RelatedEntityDto {
                        id: None,
                        key: dom.clone(),
                        name: dom,
                        icon_cache: None,
                        is_ip: dom_is_ip,
                        ip_class: ip_cls,
                        up_bytes: up,
                        down_bytes: dn,
                        total_bytes: up + dn,
                        proxy_bytes: pb,
                        direct_bytes: db,
                        conn_count: cc,
                        top_rule,
                        top_exit,
                    }
                })
                .collect();
            list.sort_unstable_by(|a, b| {
                b.total_bytes
                    .cmp(&a.total_bytes)
                    .then_with(|| a.name.cmp(&b.name))
            });
            list.truncate(MAX_PROFILE_RELATED);
            related_entities = list;
        } else {
            let rel_sql = format!(
                "SELECT a.id, a.app_key, a.display_name, a.icon_cache, r.rule_full, p.exit_node, p.proxy_type,
                        SUM(f.up_bytes), SUM(f.down_bytes), SUM(f.conn_count)
                 {base_joins} JOIN dim_apps a ON f.app_id=a.id JOIN dim_rules r ON f.rule_id=r.id
                 WHERE {where_sql}
                 GROUP BY a.id, a.app_key, a.display_name, a.icon_cache, r.rule_full, p.exit_node, p.proxy_type"
            );
            type RelAppAcc = (
                String,
                String,
                Option<String>,
                u64,
                u64,
                u64,
                u64,
                u64,
                FxHashMap<String, u64>,
                FxHashMap<String, u64>,
            );
            let mut acc: FxHashMap<u32, RelAppAcc> = FxHashMap::default();
            let mut stmt = tx.prepare_cached(&rel_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_sql.clone()), |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)? as u8,
                        r.get::<_, i64>(7)? as u64,
                        r.get::<_, i64>(8)? as u64,
                        r.get::<_, i64>(9)? as u64,
                    ))
                })
                .map_err(|e| e.to_string())?;

            for row in rows.flatten() {
                let (aid, akey, dname, ic, rfull, exit, ptype, up, dn, cc) = row;
                let tot = up + dn;
                let entry = acc.entry(aid).or_insert_with(|| {
                    (
                        akey,
                        dname,
                        ic,
                        0,
                        0,
                        0,
                        0,
                        0,
                        FxHashMap::default(),
                        FxHashMap::default(),
                    )
                });
                entry.3 += up;
                entry.4 += dn;
                if ptype == PROXY_TYPE_PROXY {
                    entry.5 += tot;
                } else if ptype == PROXY_TYPE_DIRECT {
                    entry.6 += tot;
                }
                entry.7 += cc;
                *entry.8.entry(rfull).or_default() += tot;
                *entry.9.entry(exit).or_default() += tot;
            }

            let mut list: Vec<RelatedEntityDto> = acc
                .into_iter()
                .map(|(aid, (akey, dname, ic, up, dn, pb, db, cc, rmap, emap))| {
                    let top_rule = rmap.into_iter().max_by_key(|x| x.1).map(|x| x.0);
                    let top_exit = emap.into_iter().max_by_key(|x| x.1).map(|x| x.0);
                    RelatedEntityDto {
                        id: Some(aid),
                        key: akey,
                        name: dname,
                        icon_cache: ic,
                        is_ip: false,
                        ip_class: None,
                        up_bytes: up,
                        down_bytes: dn,
                        total_bytes: up + dn,
                        proxy_bytes: pb,
                        direct_bytes: db,
                        conn_count: cc,
                        top_rule,
                        top_exit,
                    }
                })
                .collect();
            list.sort_unstable_by(|a, b| {
                b.total_bytes
                    .cmp(&a.total_bytes)
                    .then_with(|| a.name.cmp(&b.name))
            });
            list.truncate(MAX_PROFILE_RELATED);
            related_entities = list;
        }

        // 4. Sub-items (real processes for App when tier != Day; full subdomains for Domain when tier <= Minute)
        if is_app && !sub_items_archived {
            if let Some(aid) = resolved_app_id {
                if filter.has_non_app_dim_filter() {
                    let proc_source = build_fact_source(
                        to_query_tier(plan.data_tier),
                        filter.start_ts,
                        filter.end_ts,
                        last_hourly,
                        0,
                        true,
                    );
                    let (proc_where, proc_params) = build_where(
                        &filter,
                        proc_source.effective_start_ts,
                        proc_source.effective_end_ts,
                        false,
                    );
                    let proc_sql = format!(
                        "SELECT dp.id, dp.process_name,
                                SUM(f.up_bytes), SUM(f.down_bytes),
                                SUM(CASE WHEN p.proxy_type = 1 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                                SUM(CASE WHEN p.proxy_type = 0 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                                SUM(f.conn_count)
                         FROM {}
                         JOIN dim_domains d ON f.domain_id = d.id
                         JOIN dim_domains dr ON d.root_id = dr.id
                         JOIN dim_proxies p ON f.proxy_id = p.id
                         JOIN dim_processes dp ON f.process_id = dp.id
                         WHERE {proc_where}
                         GROUP BY dp.id, dp.process_name
                         ORDER BY (SUM(f.up_bytes) + SUM(f.down_bytes)) DESC, dp.process_name ASC
                         LIMIT {MAX_PROFILE_SUB_ITEMS}",
                        proc_source.sql
                    );
                    let mut stmt = tx.prepare_cached(&proc_sql).map_err(|e| e.to_string())?;
                    let rows = stmt
                        .query_map(params_from_iter(proc_params), |r| {
                            let up = r.get::<_, i64>(2)? as u64;
                            let dn = r.get::<_, i64>(3)? as u64;
                            Ok(ProfileSubItemDto {
                                id: Some(r.get::<_, u32>(0)?),
                                name: r.get(1)?,
                                up_bytes: up,
                                down_bytes: dn,
                                total_bytes: up + dn,
                                proxy_bytes: r.get::<_, i64>(4)? as u64,
                                direct_bytes: r.get::<_, i64>(5)? as u64,
                                conn_count: r.get::<_, i64>(6)? as u64,
                            })
                        })
                        .map_err(|e| e.to_string())?;
                    sub_items = rows.filter_map(Result::ok).collect();
                } else {
                    const PCOLS: &str =
                        "bucket_ts, app_id, process_id, proxy_type, up_bytes, down_bytes, conn_count";
                    let proc_source = build_app_proc_source(
                        to_query_tier(plan.data_tier),
                        filter.start_ts,
                        filter.end_ts,
                        last_hourly,
                        Some(aid),
                        "f",
                        PCOLS,
                    );
                    let proc_sql = format!(
                        "SELECT dp.id, dp.process_name,
                                SUM(f.up_bytes), SUM(f.down_bytes),
                                SUM(CASE WHEN f.proxy_type = 1 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                                SUM(CASE WHEN f.proxy_type = 0 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                                SUM(f.conn_count)
                         FROM {}
                         JOIN dim_processes dp ON f.process_id = dp.id
                         WHERE f.app_id = ?1 AND f.bucket_ts >= ?2 AND f.bucket_ts < ?3
                         GROUP BY dp.id, dp.process_name
                         ORDER BY (SUM(f.up_bytes) + SUM(f.down_bytes)) DESC, dp.process_name ASC
                         LIMIT {MAX_PROFILE_SUB_ITEMS}",
                        proc_source.sql
                    );
                    let mut stmt = tx.prepare_cached(&proc_sql).map_err(|e| e.to_string())?;
                    let rows = stmt
                        .query_map(
                            [
                                SqlValue::Integer(i64::from(aid)),
                                SqlValue::Integer(proc_source.effective_start_ts),
                                SqlValue::Integer(proc_source.effective_end_ts),
                            ],
                            |r| {
                                let up = r.get::<_, i64>(2)? as u64;
                                let dn = r.get::<_, i64>(3)? as u64;
                                Ok(ProfileSubItemDto {
                                    id: Some(r.get::<_, u32>(0)?),
                                    name: r.get(1)?,
                                    up_bytes: up,
                                    down_bytes: dn,
                                    total_bytes: up + dn,
                                    proxy_bytes: r.get::<_, i64>(4)? as u64,
                                    direct_bytes: r.get::<_, i64>(5)? as u64,
                                    conn_count: r.get::<_, i64>(6)? as u64,
                                })
                            },
                        )
                        .map_err(|e| e.to_string())?;
                    sub_items = rows.filter_map(Result::ok).collect();
                }
            }
        } else if !is_app && !sub_items_archived && !is_ip {
            let sub_sql = format!(
                "SELECT d.domain,
                        SUM(f.up_bytes), SUM(f.down_bytes),
                        SUM(CASE WHEN p.proxy_type = 1 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                        SUM(CASE WHEN p.proxy_type = 0 THEN f.up_bytes + f.down_bytes ELSE 0 END),
                        SUM(f.conn_count)
                 {base_joins}
                 WHERE {where_sql}
                 GROUP BY d.domain
                 ORDER BY (SUM(f.up_bytes) + SUM(f.down_bytes)) DESC, d.domain ASC
                 LIMIT {MAX_PROFILE_SUB_ITEMS}"
            );
            let mut stmt = tx.prepare_cached(&sub_sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_sql), |r| {
                    let up = r.get::<_, i64>(1)? as u64;
                    let dn = r.get::<_, i64>(2)? as u64;
                    Ok(ProfileSubItemDto {
                        id: None,
                        name: r.get(0)?,
                        up_bytes: up,
                        down_bytes: dn,
                        total_bytes: up + dn,
                        proxy_bytes: r.get::<_, i64>(3)? as u64,
                        direct_bytes: r.get::<_, i64>(4)? as u64,
                        conn_count: r.get::<_, i64>(5)? as u64,
                    })
                })
                .map_err(|e| e.to_string())?;
            sub_items = rows.filter_map(Result::ok).collect();
        }
    }

    let (drift_slots, drift_legend) = finalize_drift(&slot_defs, slot_exits);

    Ok(EntityProfileResponse {
        entity_type: request.entity_type.clone(),
        app_id: resolved_app_id,
        app_key: resolved_app_key,
        display_name,
        icon_cache,
        domain: resolved_domain,
        is_ip,
        ip_class,
        range: plan.to_range_meta(),
        data_tier: plan.data_tier.as_str().to_string(),
        semantics_v2_ts,
        crosses_semantics_cutoff,
        totals,
        drift_slots,
        drift_legend,
        routes,
        related_entities,
        sub_items,
        sub_items_archived,
    })
}

pub fn entity_profile_from_ring(
    ring: &SecondRingBuffer,
    app_icons: &FxHashMap<u32, String>,
    plan: &ResolvedTimePlan,
    request: &EntityProfileRequest,
) -> EntityProfileResponse {
    let is_app = request.entity_type == "app";
    let target_domain = if !is_app {
        Some(normalize_domain_target(
            request.domain.as_deref().unwrap_or(""),
        ))
    } else {
        None
    };

    let mut filter = request
        .filter
        .to_traffic_filter(plan.display_start_ts, plan.query_end_ts);
    filter.traffic_scope = Some("all".to_string());
    filter.only_proxy = false;
    if is_app {
        filter.include_apps.clear();
        filter.exclude_apps.clear();
        filter.include_processes.clear();
        filter.exclude_processes.clear();
    } else {
        filter.include_domains.clear();
        filter.exclude_domains.clear();
    }

    let raw_buckets = &plan.buckets;
    let bucket_states = vec![BucketCoverageState::Collected; raw_buckets.len()];
    let (slot_defs, _) = build_drift_slots(raw_buckets, &bucket_states, MAX_DRIFT_SLOTS);
    let mut slot_exits: Vec<FxHashMap<(String, u8), (u64, u64)>> =
        vec![FxHashMap::default(); slot_defs.len()];

    let mut totals = ProfileTotalsDto::default();
    let mut resolved_app_id = request.app_id;
    let mut resolved_app_key = request.app_key.clone();
    let mut display_name = if is_app {
        request
            .app_name
            .clone()
            .or_else(|| request.app_key.clone())
            .unwrap_or_else(|| "Unknown".to_string())
    } else {
        target_domain.clone().unwrap_or_default()
    };
    let mut icon_cache = resolved_app_id.and_then(|id| app_icons.get(&id).cloned());

    type RouteKey = (String, String, String, String, String, u8);
    let mut route_acc: FxHashMap<RouteKey, (u64, u64, u64, u64, u64)> = FxHashMap::default();
    type RelAcc = (
        Option<u32>,
        String,
        String,
        Option<String>,
        bool,
        u64,
        u64,
        u64,
        u64,
        u64,
        FxHashMap<String, u64>,
        FxHashMap<String, u64>,
    );
    let mut rel_acc: FxHashMap<String, RelAcc> = FxHashMap::default();
    let mut sub_acc: SubItemAccMap = FxHashMap::default();

    for frame in ring.frames() {
        if frame.ts < plan.display_start_ts || frame.ts >= plan.query_end_ts {
            continue;
        }
        let sidx = find_slot_index(&slot_defs, frame.ts);
        for d in &frame.deltas {
            let Some(meta) = ring.meta(d.meta_id) else {
                continue;
            };
            if !SecondRingBuffer::matches_filters(meta, &filter, false) {
                continue;
            }
            let matched = if is_app {
                if let Some(aid) = request.app_id {
                    meta.app_id == aid
                } else if let Some(ref akey) = request.app_key {
                    meta.app_key == *akey
                } else if let Some(ref aname) = request.app_name {
                    meta.app_name.eq_ignore_ascii_case(aname)
                } else {
                    false
                }
            } else {
                target_domain
                    .as_deref()
                    .is_some_and(|td| meta.root_domain == td || meta.domain == td)
            };
            if !matched {
                continue;
            }
            if is_app {
                resolved_app_id = Some(meta.app_id);
                resolved_app_key = Some(meta.app_key.clone());
                display_name = meta.app_name.clone();
                if icon_cache.is_none() {
                    icon_cache = app_icons.get(&meta.app_id).cloned();
                }
            }

            let tot = d.up_bytes + d.down_bytes;
            let conn_count = u64::from(d.conn_count);
            record_totals(
                &mut totals,
                meta.proxy_type,
                meta.protocol,
                d.up_bytes,
                d.down_bytes,
                conn_count,
            );
            if let Some(idx) = sidx {
                let e = slot_exits[idx]
                    .entry((meta.exit_node.clone(), meta.proxy_type))
                    .or_default();
                e.0 += d.up_bytes;
                e.1 += d.down_bytes;
            }
            let re = route_acc
                .entry((
                    meta.rule_full.clone(),
                    meta.rule_type.clone(),
                    meta.chain_full.clone(),
                    meta.entry_group.clone(),
                    meta.exit_node.clone(),
                    meta.proxy_type,
                ))
                .or_default();
            re.0 += d.up_bytes;
            re.1 += d.down_bytes;
            if meta.protocol == 1 {
                re.2 += tot;
            } else if meta.protocol == 2 {
                re.3 += tot;
            }
            re.4 += conn_count;

            if is_app {
                let rel = rel_acc.entry(meta.root_domain.clone()).or_insert_with(|| {
                    (
                        None,
                        meta.root_domain.clone(),
                        meta.root_domain.clone(),
                        None,
                        meta.is_ip,
                        0,
                        0,
                        0,
                        0,
                        0,
                        FxHashMap::default(),
                        FxHashMap::default(),
                    )
                });
                rel.5 += d.up_bytes;
                rel.6 += d.down_bytes;
                if meta.proxy_type == PROXY_TYPE_PROXY {
                    rel.7 += tot;
                } else if meta.proxy_type == PROXY_TYPE_DIRECT {
                    rel.8 += tot;
                }
                rel.9 += conn_count;
                *rel.10.entry(meta.rule_full.clone()).or_default() += tot;
                *rel.11.entry(meta.exit_node.clone()).or_default() += tot;

                let se = sub_acc.entry(meta.process_name.clone()).or_insert((
                    Some(meta.process_id),
                    0,
                    0,
                    0,
                    0,
                    0,
                ));
                se.1 += d.up_bytes;
                se.2 += d.down_bytes;
                if meta.proxy_type == PROXY_TYPE_PROXY {
                    se.3 += tot;
                } else if meta.proxy_type == PROXY_TYPE_DIRECT {
                    se.4 += tot;
                }
                se.5 += conn_count;
            } else {
                let rel = rel_acc.entry(meta.app_key.clone()).or_insert_with(|| {
                    (
                        Some(meta.app_id),
                        meta.app_key.clone(),
                        meta.app_name.clone(),
                        app_icons.get(&meta.app_id).cloned(),
                        false,
                        0,
                        0,
                        0,
                        0,
                        0,
                        FxHashMap::default(),
                        FxHashMap::default(),
                    )
                });
                rel.5 += d.up_bytes;
                rel.6 += d.down_bytes;
                if meta.proxy_type == PROXY_TYPE_PROXY {
                    rel.7 += tot;
                } else if meta.proxy_type == PROXY_TYPE_DIRECT {
                    rel.8 += tot;
                }
                rel.9 += conn_count;
                *rel.10.entry(meta.rule_full.clone()).or_default() += tot;
                *rel.11.entry(meta.exit_node.clone()).or_default() += tot;

                if !meta.is_ip {
                    let se = sub_acc
                        .entry(meta.domain.clone())
                        .or_insert((None, 0, 0, 0, 0, 0));
                    se.1 += d.up_bytes;
                    se.2 += d.down_bytes;
                    if meta.proxy_type == PROXY_TYPE_PROXY {
                        se.3 += tot;
                    } else if meta.proxy_type == PROXY_TYPE_DIRECT {
                        se.4 += tot;
                    }
                    se.5 += conn_count;
                }
            }
        }
    }

    let denom = totals.total_bytes.max(1) as f64;
    let mut routes: Vec<ObservedRouteDto> = route_acc
        .into_iter()
        .map(
            |(
                (rule_full, rule_type, chain_full, entry_group, exit_node, proxy_type),
                (up, dn, tcp, udp, cc),
            )| {
                let tot = up + dn;
                ObservedRouteDto {
                    rule_full,
                    rule_type,
                    chain_full,
                    entry_group,
                    exit_node,
                    proxy_type,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    tcp_bytes: tcp,
                    udp_bytes: udp,
                    conn_count: cc,
                    share: (tot as f64) / denom,
                }
            },
        )
        .collect();
    routes.sort_unstable_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.rule_full.cmp(&b.rule_full))
    });
    routes.truncate(MAX_PROFILE_ROUTES);

    let mut related_entities: Vec<RelatedEntityDto> = rel_acc
        .into_values()
        .map(
            |(id, key, name, ic, dom_is_ip, up, dn, pb, db, cc, rmap, emap)| {
                let ip_cls = if dom_is_ip {
                    classify_ip_and_prefix(&key).map(|(_, c, _)| c)
                } else {
                    None
                };
                RelatedEntityDto {
                    id,
                    key,
                    name,
                    icon_cache: ic,
                    is_ip: dom_is_ip,
                    ip_class: ip_cls,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: up + dn,
                    proxy_bytes: pb,
                    direct_bytes: db,
                    conn_count: cc,
                    top_rule: rmap.into_iter().max_by_key(|x| x.1).map(|x| x.0),
                    top_exit: emap.into_iter().max_by_key(|x| x.1).map(|x| x.0),
                }
            },
        )
        .collect();
    related_entities.sort_unstable_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    related_entities.truncate(MAX_PROFILE_RELATED);

    let mut sub_items: Vec<ProfileSubItemDto> = sub_acc
        .into_iter()
        .map(|(name, (id, up, dn, pb, db, cc))| ProfileSubItemDto {
            id,
            name,
            up_bytes: up,
            down_bytes: dn,
            total_bytes: up + dn,
            proxy_bytes: pb,
            direct_bytes: db,
            conn_count: cc,
        })
        .collect();
    sub_items.sort_unstable_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    sub_items.truncate(MAX_PROFILE_SUB_ITEMS);

    let (drift_slots, drift_legend) = finalize_drift(&slot_defs, slot_exits);
    let ip_meta = target_domain.as_deref().and_then(classify_ip_and_prefix);

    EntityProfileResponse {
        entity_type: request.entity_type.clone(),
        app_id: resolved_app_id,
        app_key: resolved_app_key,
        display_name,
        icon_cache,
        domain: target_domain,
        is_ip: ip_meta.is_some(),
        ip_class: ip_meta.map(|(_, c, _)| c),
        range: plan.to_range_meta(),
        data_tier: "second".to_string(),
        semantics_v2_ts: None,
        crosses_semantics_cutoff: false,
        totals,
        drift_slots,
        drift_legend,
        routes,
        related_entities,
        sub_items,
        sub_items_archived: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        classify_ip_and_prefix, query_entity_profile_with_plan, query_routing_audit_with_plan,
        EntityProfileRequest, RoutingAuditRequest,
    };
    use crate::collector::normalizer::{PROXY_TYPE_UNKNOWN, UNKNOWN_PROXY, UNKNOWN_RULE};
    use crate::db::coverage::LiveCoverageSnapshot;
    use crate::db::dict_cache::{DictCache, LazyDictTx};
    use crate::db::history::HistoryDimensionFilter;
    use crate::db::migrations::run_migrations;
    use crate::db::time_range::{resolve_time_plan, CompareConfig, RangeIntent};
    use rusqlite::Connection;

    fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        // Set semantics_v2_ts far in the past for test fixtures
        conn.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('routing_semantics_v2_ts', '1700000000')
             ON CONFLICT(key) DO UPDATE SET value = '1700000000'",
            [],
        )
        .unwrap();
        conn
    }

    #[test]
    fn classifies_fake_ip_private_and_public_ips() {
        assert_eq!(
            classify_ip_and_prefix("198.18.0.5"),
            Some(("198.18.0.0/15".to_string(), "fake_ip".to_string(), false))
        );
        assert_eq!(
            classify_ip_and_prefix("198.19.255.1"),
            Some(("198.18.0.0/15".to_string(), "fake_ip".to_string(), false))
        );
        assert_eq!(
            classify_ip_and_prefix("192.168.1.42"),
            Some(("192.168.1.0/24".to_string(), "private".to_string(), false))
        );
        assert_eq!(
            classify_ip_and_prefix("100.64.10.2"),
            Some(("100.64.10.0/24".to_string(), "private".to_string(), false))
        );
        assert_eq!(
            classify_ip_and_prefix("1.1.1.1"),
            Some(("1.1.1.0/24".to_string(), "public".to_string(), false))
        );
        assert_eq!(
            classify_ip_and_prefix("2606:4700:4700::1111"),
            Some((
                "2606:4700:4700::/48".to_string(),
                "public".to_string(),
                true
            ))
        );
        assert_eq!(
            classify_ip_and_prefix("fe80::1"),
            Some(("fe80:0:0::/48".to_string(), "private".to_string(), true))
        );
    }

    #[test]
    fn entity_profile_and_routing_audit_cover_split_match_and_ip_unknown() {
        let mut conn = setup_db();
        let mut dict = DictCache::load(&conn).unwrap();
        let t0 = 1_750_000_020i64;
        let bucket0 = t0 - (t0 % 60);
        let bucket1 = bucket0 + 60;

        {
            let mut ltx = LazyDictTx::new(&conn);
            let app = dict
                .get_or_insert_app(&mut ltx, "browser", "Browser", None, None, None)
                .unwrap();
            let unk_app = dict
                .get_or_insert_app(&mut ltx, "unknown", "Unknown", None, None, None)
                .unwrap();
            let proc_id = dict
                .get_or_insert_process(&mut ltx, app.id, "Browser Helper")
                .unwrap();

            let dom_split_a = dict
                .get_or_insert_domain(&mut ltx, "api.split.com", "split.com", false)
                .unwrap();
            let dom_split_b = dict
                .get_or_insert_domain(&mut ltx, "cdn.split.com", "split.com", false)
                .unwrap();
            let dom_match = dict
                .get_or_insert_domain(&mut ltx, "dl.bigfile.org", "bigfile.org", false)
                .unwrap();
            let dom_fake_ip = dict
                .get_or_insert_domain(&mut ltx, "198.18.0.42", "198.18.0.42", true)
                .unwrap();
            let dom_lan_ip = dict
                .get_or_insert_domain(&mut ltx, "192.168.1.50", "192.168.1.50", true)
                .unwrap();

            let p_proxy = dict
                .get_or_insert_proxy(&mut ltx, "Proxy > Auto > HK-01", "HK-01", "Proxy", 1)
                .unwrap();
            let p_direct = dict
                .get_or_insert_proxy(&mut ltx, "DIRECT", "DIRECT", "DIRECT", 0)
                .unwrap();
            let p_unk = dict
                .get_or_insert_proxy(
                    &mut ltx,
                    UNKNOWN_PROXY,
                    UNKNOWN_PROXY,
                    UNKNOWN_PROXY,
                    PROXY_TYPE_UNKNOWN,
                )
                .unwrap();

            let r_match = dict
                .get_or_insert_rule(&mut ltx, "MATCH", "MATCH", "")
                .unwrap();
            let r_direct = dict
                .get_or_insert_rule(&mut ltx, "GEOIP,CN", "GEOIP", "CN")
                .unwrap();
            let r_unk = dict
                .get_or_insert_rule(&mut ltx, UNKNOWN_RULE, UNKNOWN_RULE, "")
                .unwrap();
            ltx.commit().unwrap();

            let tx = conn.transaction().unwrap();

            // Concurrent TCP proxy + UDP direct split on split.com
            tx.execute(
                "INSERT INTO stats_minute VALUES (?1,?2,?3,?4,?5,1,1,100000,900000,10)",
                rusqlite::params![bucket0, app.id, dom_split_a, p_proxy, r_match],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO stats_minute VALUES (?1,?2,?3,?4,?5,1,2,50000,450000,5)",
                rusqlite::params![bucket0, app.id, dom_split_b, p_direct, r_direct],
            )
            .unwrap();
            // High-traffic MATCH on bigfile.org
            tx.execute(
                "INSERT INTO stats_minute VALUES (?1,?2,?3,?4,?5,1,1,200000,2000000,20)",
                rusqlite::params![bucket1, app.id, dom_match, p_proxy, r_match],
            )
            .unwrap();
            // Fake-IP + LAN IP + Unknown app + Unknown rule/exit
            tx.execute(
                "INSERT INTO stats_minute VALUES (?1,?2,?3,?4,?5,1,2,10000,200000,4)",
                rusqlite::params![bucket1, unk_app.id, dom_fake_ip, p_proxy, r_match],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO stats_minute VALUES (?1,?2,?3,?4,?5,1,1,10000,200000,4)",
                rusqlite::params![bucket1, app.id, dom_lan_ip, p_direct, r_direct],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO stats_minute VALUES (?1,?2,?3,?4,?5,1,1,5000,100000,2)",
                rusqlite::params![bucket1, app.id, dom_match, p_unk, r_unk],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO stats_app_process_minute VALUES (?1,?2,?3,1,300000,2900000,30)",
                rusqlite::params![bucket0, app.id, proc_id],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO stats_process_minute VALUES (?1,?2,?3,?4,?5,?6,1,1,100000,900000,10)",
                rusqlite::params![bucket0, app.id, proc_id, dom_split_a, p_proxy, r_match],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO stats_process_minute VALUES (?1,?2,?3,?4,?5,?6,1,2,50000,450000,5)",
                rusqlite::params![bucket0, app.id, proc_id, dom_split_b, p_direct, r_direct],
            )
            .unwrap();
            tx.commit().unwrap();
        }

        let plan = resolve_time_plan(
            &RangeIntent::Explicit {
                start_ts: bucket0,
                end_ts: bucket1 + 60,
            },
            None,
            &CompareConfig::default(),
            Some(bucket1 + 60),
            7,
            30,
        )
        .unwrap();

        // 1. App entity profile
        let prof = query_entity_profile_with_plan(
            &mut conn,
            &plan,
            &EntityProfileRequest {
                entity_type: "app".to_string(),
                app_id: None,
                app_key: Some("browser".to_string()),
                app_name: None,
                domain: None,
                intent: RangeIntent::Explicit {
                    start_ts: bucket0,
                    end_ts: bucket1 + 60,
                },
                zoom: None,
                anchor_ts: Some(bucket1 + 60),
                filter: HistoryDimensionFilter::default(),
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            30,
        )
        .unwrap();
        assert_eq!(prof.display_name, "Browser");
        assert!(prof
            .routes
            .iter()
            .any(|r| r.chain_full == "Proxy > Auto > HK-01"));
        assert!(prof.sub_items.iter().any(|s| s.name == "Browser Helper"));

        // 1b. App entity profile with protocol filter queries full-dimension process table
        let prof_udp = query_entity_profile_with_plan(
            &mut conn,
            &plan,
            &EntityProfileRequest {
                entity_type: "app".to_string(),
                app_id: None,
                app_key: Some("browser".to_string()),
                app_name: None,
                domain: None,
                intent: RangeIntent::Explicit {
                    start_ts: bucket0,
                    end_ts: bucket1 + 60,
                },
                zoom: None,
                anchor_ts: Some(bucket1 + 60),
                filter: HistoryDimensionFilter {
                    protocol: Some("udp".to_string()),
                    ..Default::default()
                },
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            30,
        )
        .unwrap();
        assert_eq!(prof_udp.sub_items.len(), 1);
        assert_eq!(prof_udp.sub_items[0].name, "Browser Helper");
        assert_eq!(prof_udp.sub_items[0].total_bytes, 500_000);
        assert_eq!(prof_udp.sub_items[0].direct_bytes, 500_000);

        // 2. Split-route audit even when top bar requests Proxy-only scope
        let split = query_routing_audit_with_plan(
            &mut conn,
            &plan,
            &RoutingAuditRequest {
                audit_tab: "split_route".to_string(),
                intent: RangeIntent::Explicit {
                    start_ts: bucket0,
                    end_ts: bucket1 + 60,
                },
                zoom: None,
                anchor_ts: Some(bucket1 + 60),
                filter: HistoryDimensionFilter {
                    traffic_scope: Some("proxy".to_string()),
                    ..Default::default()
                },
                hide_private_ips: true,
                group_by_network: false,
                search: String::new(),
                min_bytes: 0,
                min_mix_percent: 0,
                offset: 0,
                limit: 50,
            },
        )
        .unwrap();
        assert!(split.scope_ignored_for_audit);
        assert_eq!(split.split_items.len(), 1);
        assert_eq!(split.split_items[0].domain, "split.com");
        assert!(split.split_items[0].concurrent_split);
        assert!(split.split_items[0].proxy_tcp_bytes > 0);
        assert!(split.split_items[0].direct_udp_bytes > 0);

        // 3. Match fallback excludes __UNKNOWN__
        let m = query_routing_audit_with_plan(
            &mut conn,
            &plan,
            &RoutingAuditRequest {
                audit_tab: "match_fallback".to_string(),
                intent: RangeIntent::Explicit {
                    start_ts: bucket0,
                    end_ts: bucket1 + 60,
                },
                zoom: None,
                anchor_ts: Some(bucket1 + 60),
                filter: HistoryDimensionFilter::default(),
                hide_private_ips: true,
                group_by_network: false,
                search: String::new(),
                min_bytes: 0,
                min_mix_percent: 0,
                offset: 0,
                limit: 50,
            },
        )
        .unwrap();
        assert!(m
            .match_items
            .iter()
            .any(|it| it.domain == "bigfile.org" && it.match_bytes == 2_200_000));

        // 4. IP & Unknown hides private IP by default, flags Fake-IP, and exposes unknown routing
        let ipu = query_routing_audit_with_plan(
            &mut conn,
            &plan,
            &RoutingAuditRequest {
                audit_tab: "ip_and_unknown".to_string(),
                intent: RangeIntent::Explicit {
                    start_ts: bucket0,
                    end_ts: bucket1 + 60,
                },
                zoom: None,
                anchor_ts: Some(bucket1 + 60),
                filter: HistoryDimensionFilter {
                    traffic_scope: Some("proxy".to_string()),
                    ..Default::default()
                },
                hide_private_ips: true,
                group_by_network: false,
                search: String::new(),
                min_bytes: 0,
                min_mix_percent: 0,
                offset: 0,
                limit: 50,
            },
        )
        .unwrap();
        assert_eq!(ipu.total_count, 1);
        assert!(!ipu.has_more);
        let ipu_data = ipu.ip_unknown.unwrap();
        assert_eq!(ipu_data.ip_groups.len(), 1);
        assert_eq!(ipu_data.ip_groups[0].ip_class, "fake_ip");
        assert_eq!(ipu_data.ip_groups[0].prefix, "198.18.0.42");
        assert!(ipu_data.unknown_app.is_some());
        let ur = ipu_data.unknown_routing.unwrap();
        assert_eq!(ur.unknown_rule_bytes, 105_000);
        assert_eq!(ur.unknown_exit_bytes, 105_000);

        // Both prefixes have the same byte count. Fake-IP stays first, even with a one-row page.
        let mut request = RoutingAuditRequest {
            audit_tab: "ip_and_unknown".into(),
            intent: RangeIntent::Explicit {
                start_ts: bucket0,
                end_ts: bucket1 + 60,
            },
            zoom: None,
            anchor_ts: Some(bucket1 + 60),
            filter: HistoryDimensionFilter {
                traffic_scope: Some("all".into()),
                ..Default::default()
            },
            hide_private_ips: false,
            group_by_network: true,
            search: String::new(),
            min_bytes: 0,
            min_mix_percent: 0,
            offset: 0,
            limit: 1,
        };
        let first = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert_eq!(first.total_count, 2);
        assert!(first.has_more);
        let groups = first.ip_unknown.unwrap().ip_groups;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].ip_class, "fake_ip");
        request.offset = 1;
        let second = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert!(!second.has_more);
        assert_eq!(second.ip_unknown.unwrap().ip_groups[0].ip_class, "private");
        request.hide_private_ips = true;
        let past_end = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert_eq!(past_end.total_count, 1);
        assert!(!past_end.has_more);
        assert!(past_end.ip_unknown.unwrap().ip_groups.is_empty());

        request.offset = 0;
        request.search = "198.18.0.42".into();
        let net = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert_eq!(net.ip_unknown.unwrap().ip_groups[0].prefix, "198.18.0.0/15");
        request.audit_tab = "split_route".into();
        for term in ["hk-01", "API.SPLIT", "Browser"] {
            request.search = term.into();
            let split = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
            assert_eq!(split.total_count, 1);
            assert_eq!(split.split_items[0].direct_bytes, 500_000);
        }
        request.filter.protocol = Some("tcp".into());
        let tcp = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert_eq!(tcp.total_count, 0);
        request.audit_tab = "match_fallback".into();
        request.search = "  DL.BIGFILE  ".into();
        let matched = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert_eq!(matched.total_count, 1);
        assert_eq!(matched.match_items[0].domain, "bigfile.org");
        request.search = "%".into();
        let empty = query_routing_audit_with_plan(&mut conn, &plan, &request).unwrap();
        assert_eq!(empty.total_count, 0);
    }
}
