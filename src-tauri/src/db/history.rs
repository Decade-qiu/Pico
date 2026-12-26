use crate::collector::second_ring::SecondRingBuffer;
use crate::db::coverage::{
    evaluate_coverage, BucketCoverageState, CoverageSummaryDto, LiveCoverageSnapshot,
};
use crate::db::query::{
    build_app_proc_source, build_fact_source, build_where, read_meta_i64, QueryTier, RankItem,
    TrafficFilter, TrafficScope,
};
use crate::db::time_range::{
    build_chart_buckets_with_tz, select_chart_step, CompareConfig, DataTier, ExplicitRange,
    RangeIntent, ResolvedCompareMeta, ResolvedRangeMeta, ResolvedTimePlan, SystemLocalTz,
};
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, TransactionBehavior};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_HISTORY_PAGE_SIZE: u64 = 100;
pub const MAX_HISTORY_PAGE_SIZE: u64 = 100;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDimensionFilter {
    #[serde(default)]
    pub only_proxy: bool,
    #[serde(default)]
    pub traffic_scope: Option<String>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub include_apps: Vec<u32>,
    #[serde(default)]
    pub exclude_apps: Vec<u32>,
    #[serde(default)]
    pub include_processes: Vec<u32>,
    #[serde(default)]
    pub exclude_processes: Vec<u32>,
    #[serde(default)]
    pub include_domains: Vec<String>,
    #[serde(default)]
    pub exclude_domains: Vec<String>,
    #[serde(default)]
    pub include_exit_nodes: Vec<String>,
    #[serde(default)]
    pub exclude_exit_nodes: Vec<String>,
    #[serde(default)]
    pub include_entry_groups: Vec<String>,
    #[serde(default)]
    pub include_rules: Vec<u32>,
}

impl HistoryDimensionFilter {
    pub fn to_traffic_filter(&self, start_ts: i64, end_ts: i64) -> TrafficFilter {
        TrafficFilter {
            sorts: Default::default(),
            start_ts,
            end_ts,
            only_proxy: self.only_proxy,
            traffic_scope: self.traffic_scope.clone(),
            protocol: self.protocol.clone(),
            include_apps: self.include_apps.clone(),
            exclude_apps: self.exclude_apps.clone(),
            include_processes: self.include_processes.clone(),
            exclude_processes: self.exclude_processes.clone(),
            include_domains: self.include_domains.clone(),
            exclude_domains: self.exclude_domains.clone(),
            include_exit_nodes: self.include_exit_nodes.clone(),
            exclude_exit_nodes: self.exclude_exit_nodes.clone(),
            include_entry_groups: self.include_entry_groups.clone(),
            include_rules: self.include_rules.clone(),
        }
    }

    pub fn has_process_filter(&self) -> bool {
        !self.include_processes.is_empty() || !self.exclude_processes.is_empty()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryOverviewRequest {
    pub intent: RangeIntent,
    #[serde(default)]
    pub zoom: Option<ExplicitRange>,
    #[serde(default)]
    pub compare: CompareConfig,
    #[serde(default)]
    pub anchor_ts: Option<i64>,
    #[serde(default)]
    pub filter: HistoryDimensionFilter,
    #[serde(default = "default_domain_mode")]
    pub domain_mode: String,
    #[serde(default = "default_proxy_mode")]
    pub proxy_mode: String,
    #[serde(default)]
    pub page_size: Option<u64>,
    #[serde(default)]
    pub app_sort: Option<String>,
    #[serde(default)]
    pub domain_sort: Option<String>,
    #[serde(default)]
    pub proxy_sort: Option<String>,
    #[serde(default)]
    pub rule_sort: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDimensionPageRequest {
    pub intent: RangeIntent,
    #[serde(default)]
    pub zoom: Option<ExplicitRange>,
    #[serde(default)]
    pub compare: CompareConfig,
    #[serde(default)]
    pub anchor_ts: Option<i64>,
    #[serde(default)]
    pub filter: HistoryDimensionFilter,
    /// "app" | "domain" | "proxy" | "rule"
    pub dimension: String,
    #[serde(default = "default_domain_mode")]
    pub domain_mode: String,
    #[serde(default = "default_proxy_mode")]
    pub proxy_mode: String,
    #[serde(default = "default_sort")]
    pub sort: String,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "default_page_limit")]
    pub limit: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketInspectRequest {
    pub start_ts: i64,
    pub end_ts: i64,
    #[serde(default)]
    pub parent_start_ts: Option<i64>,
    #[serde(default)]
    pub parent_end_ts: Option<i64>,
    #[serde(default)]
    pub filter: HistoryDimensionFilter,
    #[serde(default = "default_domain_mode")]
    pub domain_mode: String,
    #[serde(default = "default_proxy_mode")]
    pub proxy_mode: String,
    #[serde(default)]
    pub prefer_live_ring: bool,
    #[serde(default)]
    pub anchor_ts: Option<i64>,
}

fn default_domain_mode() -> String {
    "root".to_string()
}

fn default_proxy_mode() -> String {
    "exit".to_string()
}

fn default_sort() -> String {
    "total".to_string()
}

fn default_page_limit() -> u64 {
    DEFAULT_HISTORY_PAGE_SIZE
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodTotalsDto {
    pub proxy_up: u64,
    pub proxy_down: u64,
    pub direct_up: u64,
    pub direct_down: u64,
    pub reject_up: u64,
    pub reject_down: u64,
    pub total_conns: u64,
    pub active_total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricDeltaDto {
    pub current: u64,
    pub compare: Option<u64>,
    pub delta: Option<i64>,
    pub delta_pct: Option<f64>,
    /// "off" | "comparable" | "new" | "unchanged" | "limited" | "uncomparable"
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyShareDeltaDto {
    pub current_pct: f64,
    pub compare_pct: Option<f64>,
    pub delta_pp: Option<f64>,
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeltaRankItem {
    pub id: u32,
    pub stable_key: String,
    pub key: String,
    pub name: String,
    pub sub_label: Option<String>,
    pub target_group: Option<String>,
    pub icon_cache: Option<String>,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub total_bytes: u64,
    pub conn_count: u64,
    pub child_count: u64,
    pub share: f64,
    pub comparable_current_bytes: Option<u64>,
    pub compare_total_bytes: Option<u64>,
    pub compare_up_bytes: Option<u64>,
    pub compare_down_bytes: Option<u64>,
    pub delta_bytes: Option<i64>,
    pub delta_pct: Option<f64>,
    pub delta_status: String,
    pub delta_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherSummaryDto {
    pub item_count: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub total_bytes: u64,
    pub conn_count: u64,
    pub share: f64,
    pub comparable_current_bytes: Option<u64>,
    pub compare_total_bytes: Option<u64>,
    pub delta_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankedDimensionPage {
    pub items: Vec<DeltaRankItem>,
    pub total_count: u64,
    pub offset: u64,
    pub limit: u64,
    pub has_more: bool,
    pub other: Option<OtherSummaryDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSeriesDto {
    pub timestamps: Vec<Option<i64>>,
    pub down: Vec<Option<u64>>,
    pub up: Vec<Option<u64>>,
    pub bucket_states: Vec<BucketCoverageState>,
    pub bucket_reasons: Vec<Option<String>>,
    pub comparable_mask: Vec<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSummaryDto {
    pub meta: ResolvedCompareMeta,
    pub coverage: CoverageSummaryDto,
    pub comparable_current: PeriodTotalsDto,
    pub compare_totals: PeriodTotalsDto,
    pub proxy_delta: MetricDeltaDto,
    pub direct_delta: MetricDeltaDto,
    pub active_delta: MetricDeltaDto,
    pub proxy_share_delta: ProxyShareDeltaDto,
    pub conns_delta: MetricDeltaDto,
    pub series: Option<CompareSeriesDto>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryOverviewSnapshot {
    pub range: ResolvedRangeMeta,
    pub stale_flush_timeout: bool,
    pub totals: PeriodTotalsDto,
    pub earliest_ts: Option<i64>,
    pub series: (Vec<i64>, Vec<u64>, Vec<u64>),
    pub bucket_ends: Vec<i64>,
    pub bucket_states: Vec<BucketCoverageState>,
    pub bucket_reasons: Vec<Option<String>>,
    pub coverage: CoverageSummaryDto,
    pub compare: Option<CompareSummaryDto>,
    pub apps: RankedDimensionPage,
    pub domains: RankedDimensionPage,
    pub proxies: RankedDimensionPage,
    pub rules: RankedDimensionPage,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketInspectionDto {
    pub start_ts: i64,
    pub end_ts: i64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub total_bytes: u64,
    pub conn_count: u64,
    pub data_tier: String,
    pub coverage_state: BucketCoverageState,
    pub coverage_reason: Option<String>,
    pub covered_sec: u64,
    pub duration_sec: u64,
    pub top_apps: Vec<RankItem>,
    pub top_domains: Vec<RankItem>,
    pub can_zoom_directly: bool,
    pub suggested_zoom_start_ts: i64,
    pub suggested_zoom_end_ts: i64,
}

fn to_query_tier(tier: DataTier) -> QueryTier {
    match tier {
        DataTier::Second | DataTier::Minute => QueryTier::Minute,
        DataTier::Hour => QueryTier::Hour,
        DataTier::Day => QueryTier::Day,
    }
}

fn validate_tier_filters(
    conn: &Connection,
    filter: &HistoryDimensionFilter,
    tier: DataTier,
    domain_mode: &str,
) -> Result<(), String> {
    if filter.has_process_filter() && tier == DataTier::Day {
        return Err("unsupported_filter_for_tier:process_day".to_string());
    }
    if tier > DataTier::Minute {
        // Hourly rollups retain only root IDs, even when the UI groups by root.
        if domain_mode == "full" {
            return Err("unsupported_filter_for_tier:subdomain_archived".into());
        }
        for domain in filter.include_domains.iter().chain(&filter.exclude_domains) {
            let is_subdomain: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM dim_domains WHERE domain = ?1 AND id != root_id)",
                    [domain],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if is_subdomain {
                return Err("unsupported_filter_for_tier:subdomain_archived".into());
            }
        }
    }
    Ok(())
}

fn query_period_totals(
    conn: &Connection,
    filter: &TrafficFilter,
    tier: DataTier,
    last_hourly: i64,
    last_daily: i64,
) -> Result<PeriodTotalsDto, String> {
    let fact_source = build_fact_source(
        to_query_tier(tier),
        filter.start_ts,
        filter.end_ts,
        last_hourly,
        last_daily,
        filter.has_process_filter(),
    );
    let base_joins = format!(
        "FROM {}
         JOIN dim_proxies p ON f.proxy_id = p.id
         JOIN dim_domains d ON f.domain_id = d.id
         JOIN dim_domains dr ON d.root_id = dr.id",
        fact_source.sql
    );
    let scope = filter.effective_scope();
    let scope_code: i64 = match scope {
        TrafficScope::All => 0,
        TrafficScope::Proxy => 1,
        TrafficScope::Direct => 2,
        TrafficScope::ProxyAndDirect => 3,
    };
    let (where_summary, params_summary) = build_where(
        filter,
        fact_source.effective_start_ts,
        fact_source.effective_end_ts,
        false,
    );
    let sql = format!(
        "SELECT
           COALESCE(SUM(CASE WHEN p.proxy_type = 1 THEN f.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 1 THEN f.down_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 0 THEN f.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 0 THEN f.down_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 2 THEN f.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 2 THEN f.down_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN (? = 0 OR (? = 1 AND p.proxy_type = 1) OR (? = 2 AND p.proxy_type = 0) OR (? = 3 AND p.proxy_type IN (0, 1))) THEN f.conn_count ELSE 0 END), 0),
           COALESCE(SUM(f.up_bytes + f.down_bytes), 0)
         {base_joins}
         WHERE {where_summary}"
    );
    let mut all_params = vec![
        SqlValue::Integer(scope_code),
        SqlValue::Integer(scope_code),
        SqlValue::Integer(scope_code),
        SqlValue::Integer(scope_code),
    ];
    all_params.extend(params_summary);

    let (
        proxy_up,
        proxy_down,
        direct_up,
        direct_down,
        reject_up,
        reject_down,
        total_conns,
        all_bytes,
    ) = conn
        .query_row(&sql, params_from_iter(all_params), |r| {
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
                r.get::<_, i64>(3)? as u64,
                r.get::<_, i64>(4)? as u64,
                r.get::<_, i64>(5)? as u64,
                r.get::<_, i64>(6)? as u64,
                r.get::<_, i64>(7)? as u64,
            ))
        })
        .map_err(|e| e.to_string())?;

    let active_total_bytes = match scope {
        TrafficScope::Proxy => proxy_up + proxy_down,
        TrafficScope::Direct => direct_up + direct_down,
        TrafficScope::ProxyAndDirect => proxy_up + proxy_down + direct_up + direct_down,
        TrafficScope::All => all_bytes,
    };

    Ok(PeriodTotalsDto {
        proxy_up,
        proxy_down,
        direct_up,
        direct_down,
        reject_up,
        reject_down,
        total_conns,
        active_total_bytes,
    })
}

fn query_series_points(
    conn: &Connection,
    filter: &TrafficFilter,
    tier: DataTier,
    last_hourly: i64,
    last_daily: i64,
) -> Result<BTreeMap<i64, (u64, u64)>, String> {
    let fact_source = build_fact_source(
        to_query_tier(tier),
        filter.start_ts,
        filter.end_ts,
        last_hourly,
        last_daily,
        filter.has_process_filter(),
    );
    let base_joins = format!(
        "FROM {}
         JOIN dim_proxies p ON f.proxy_id = p.id
         JOIN dim_domains d ON f.domain_id = d.id
         JOIN dim_domains dr ON d.root_id = dr.id",
        fact_source.sql
    );
    let (where_filtered, params_filtered) = build_where(
        filter,
        fact_source.effective_start_ts,
        fact_source.effective_end_ts,
        true,
    );

    let sql = format!(
        "SELECT f.bucket_ts, SUM(f.down_bytes), SUM(f.up_bytes)
         {base_joins}
         WHERE {where_filtered}
         GROUP BY f.bucket_ts
         ORDER BY f.bucket_ts ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(params_filtered), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut raw_points: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
    for pt in rows.flatten() {
        let entry = raw_points.entry(pt.0).or_insert((0, 0));
        entry.0 += pt.1;
        entry.1 += pt.2;
    }

    Ok(raw_points)
}

fn sum_points_in_bucket(
    raw_points: &BTreeMap<i64, (u64, u64)>,
    b_start: i64,
    b_end: i64,
) -> (u64, u64) {
    let mut dn = 0u64;
    let mut up = 0u64;
    for (_, &(d, u)) in raw_points.range(b_start..b_end) {
        dn += d;
        up += u;
    }
    (dn, up)
}

#[derive(Debug, Clone)]
struct DimAggRow {
    id: u32,
    stable_key: String,
    key: String,
    name: String,
    sub_label: Option<String>,
    target_group: Option<String>,
    icon_cache: Option<String>,
    up_bytes: u64,
    down_bytes: u64,
    conn_count: u64,
    child_count: u64,
}

impl DimAggRow {
    fn total(&self) -> u64 {
        self.up_bytes + self.down_bytes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DimensionKind {
    App,
    Domain,
    Proxy,
    Rule,
}

impl DimensionKind {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "app" => Ok(Self::App),
            "domain" => Ok(Self::Domain),
            "proxy" => Ok(Self::Proxy),
            "rule" => Ok(Self::Rule),
            other => Err(format!("invalid_dimension:{other}")),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn query_dimension_agg_all(
    conn: &Connection,
    filter: &TrafficFilter,
    tier: DataTier,
    dim: DimensionKind,
    domain_mode: &str,
    proxy_mode: &str,
    last_hourly: i64,
    last_daily: i64,
    include_child_counts: bool,
) -> Result<FxHashMap<String, DimAggRow>, String> {
    let q_tier = to_query_tier(tier);
    let fact_source = build_fact_source(
        q_tier,
        filter.start_ts,
        filter.end_ts,
        last_hourly,
        last_daily,
        filter.has_process_filter(),
    );
    let base_joins = format!(
        "FROM {}
         JOIN dim_proxies p ON f.proxy_id = p.id
         JOIN dim_domains d ON f.domain_id = d.id
         JOIN dim_domains dr ON d.root_id = dr.id",
        fact_source.sql
    );
    let (where_filtered, params_filtered) = build_where(
        filter,
        fact_source.effective_start_ts,
        fact_source.effective_end_ts,
        true,
    );

    let mut map: FxHashMap<String, DimAggRow> = FxHashMap::default();

    match dim {
        DimensionKind::App => {
            let mut app_proc_meta: FxHashMap<u32, (u64, Option<String>)> = FxHashMap::default();
            if include_child_counts && tier != DataTier::Day {
                if filter.has_non_app_dim_filter() {
                    let pfact = build_fact_source(
                        q_tier,
                        filter.start_ts,
                        filter.end_ts,
                        last_hourly,
                        0,
                        true,
                    );
                    let (p_where, p_params) = build_where(
                        filter,
                        pfact.effective_start_ts,
                        pfact.effective_end_ts,
                        true,
                    );
                    let proc_cnt_sql = format!(
                        "SELECT f.app_id, COUNT(DISTINCT f.process_id), MIN(dp.process_name)
                         FROM {}
                         JOIN dim_proxies p ON f.proxy_id = p.id
                         JOIN dim_domains d ON f.domain_id = d.id
                         JOIN dim_domains dr ON d.root_id = dr.id
                         JOIN dim_processes dp ON f.process_id = dp.id
                         WHERE {p_where}
                         GROUP BY f.app_id",
                        pfact.sql
                    );
                    if let Ok(mut stmt) = conn.prepare(&proc_cnt_sql) {
                        if let Ok(rows) = stmt.query_map(params_from_iter(p_params), |r| {
                            Ok((
                                r.get::<_, u32>(0)?,
                                r.get::<_, i64>(1)? as u64,
                                r.get::<_, Option<String>>(2)?,
                            ))
                        }) {
                            for row in rows.flatten() {
                                app_proc_meta.insert(row.0, (row.1, row.2));
                            }
                        }
                    }
                } else {
                    const PCOLS: &str = "bucket_ts, app_id, process_id, proxy_type";
                    let proc_source = build_app_proc_source(
                        q_tier,
                        filter.start_ts,
                        filter.end_ts,
                        last_hourly,
                        None,
                        "pf",
                        PCOLS,
                    );
                    let proc_scope_clause = match filter.effective_scope() {
                        TrafficScope::Proxy => "AND pf.proxy_type = 1",
                        TrafficScope::Direct => "AND pf.proxy_type = 0",
                        TrafficScope::ProxyAndDirect => "AND pf.proxy_type IN (0, 1)",
                        TrafficScope::All => "",
                    };
                    let proc_cnt_sql = format!(
                        "SELECT pf.app_id, COUNT(DISTINCT pf.process_id), MIN(dp.process_name)
                         FROM {}
                         JOIN dim_processes dp ON pf.process_id = dp.id
                         WHERE pf.bucket_ts >= ?1 AND pf.bucket_ts < ?2 {proc_scope_clause}
                         GROUP BY pf.app_id",
                        proc_source.sql
                    );
                    if let Ok(mut stmt) = conn.prepare(&proc_cnt_sql) {
                        if let Ok(rows) = stmt.query_map(
                            [proc_source.effective_start_ts, proc_source.effective_end_ts],
                            |r| {
                                Ok((
                                    r.get::<_, u32>(0)?,
                                    r.get::<_, i64>(1)? as u64,
                                    r.get::<_, Option<String>>(2)?,
                                ))
                            },
                        ) {
                            for row in rows.flatten() {
                                app_proc_meta.insert(row.0, (row.1, row.2));
                            }
                        }
                    }
                }
            }

            let sql = format!(
                "SELECT a.id, a.app_key, a.display_name, a.icon_cache,
                        SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
                 {base_joins}
                 JOIN dim_apps a ON f.app_id = a.id
                 WHERE {where_filtered}
                 GROUP BY a.id"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_filtered), |r| {
                    let id: u32 = r.get(0)?;
                    let app_key: String = r.get(1)?;
                    let name: String = r.get(2)?;
                    let child_count = match app_proc_meta.get(&id) {
                        Some((cnt, _)) if *cnt > 1 => *cnt,
                        Some((1, Some(pname))) if !pname.eq_ignore_ascii_case(&name) => 1,
                        _ => 0,
                    };
                    Ok(DimAggRow {
                        id,
                        stable_key: app_key.clone(),
                        key: app_key,
                        name,
                        sub_label: None,
                        target_group: None,
                        icon_cache: r.get(3)?,
                        up_bytes: r.get::<_, i64>(4)? as u64,
                        down_bytes: r.get::<_, i64>(5)? as u64,
                        conn_count: r.get::<_, i64>(6)? as u64,
                        child_count,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                map.insert(row.stable_key.clone(), row);
            }
        }
        DimensionKind::Domain => {
            let dom_target = if domain_mode == "full" { "d" } else { "dr" };
            let sql = format!(
                "SELECT {dom_target}.id, {dom_target}.domain,
                        SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc,
                        COUNT(DISTINCT d.id) AS sub_cnt,
                        MAX(CASE WHEN d.domain != dr.domain THEN 1 ELSE 0 END) AS has_diff_sub
                 {base_joins}
                 WHERE {where_filtered}
                 GROUP BY {dom_target}.id"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_filtered), |r| {
                    let dom: String = r.get(1)?;
                    let sub_cnt = r.get::<_, i64>(5)? as u64;
                    let has_diff_sub = r.get::<_, i64>(6)?;
                    let child_count = if !include_child_counts || domain_mode == "full" {
                        0
                    } else if sub_cnt > 1 || has_diff_sub == 1 {
                        sub_cnt
                    } else {
                        0
                    };
                    Ok(DimAggRow {
                        id: r.get(0)?,
                        stable_key: dom.clone(),
                        key: dom.clone(),
                        name: dom,
                        sub_label: None,
                        target_group: None,
                        icon_cache: None,
                        up_bytes: r.get::<_, i64>(2)? as u64,
                        down_bytes: r.get::<_, i64>(3)? as u64,
                        conn_count: r.get::<_, i64>(4)? as u64,
                        child_count,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                map.insert(row.stable_key.clone(), row);
            }
        }
        DimensionKind::Proxy => {
            let proxy_col = if proxy_mode == "group" {
                "p.entry_group"
            } else {
                "p.exit_node"
            };
            let sql = format!(
                "SELECT MIN(p.id), {proxy_col}, MIN(p.proxy_type), MAX(p.proxy_type),
                        SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
                 {base_joins}
                 WHERE {where_filtered}
                 GROUP BY {proxy_col}"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_filtered), |r| {
                    let name: String = r.get(1)?;
                    let min_ptype: i32 = r.get(2)?;
                    let max_ptype: i32 = r.get(3)?;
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
                    Ok(DimAggRow {
                        id: r.get(0)?,
                        stable_key: name.clone(),
                        key: name.clone(),
                        name,
                        sub_label: badge,
                        target_group: None,
                        icon_cache: None,
                        up_bytes: r.get::<_, i64>(4)? as u64,
                        down_bytes: r.get::<_, i64>(5)? as u64,
                        conn_count: r.get::<_, i64>(6)? as u64,
                        child_count: 0,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                map.insert(row.stable_key.clone(), row);
            }
        }
        DimensionKind::Rule => {
            let sql = format!(
                "SELECT r.id, r.rule_full, r.rule_type,
                        SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc,
                        GROUP_CONCAT(DISTINCT p.entry_group) AS target_groups
                 {base_joins}
                 JOIN dim_rules r ON f.rule_id = r.id
                 WHERE {where_filtered}
                 GROUP BY r.id"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(params_filtered), |r| {
                    let full: String = r.get(1)?;
                    let rtype: String = r.get(2)?;
                    let groups_raw: Option<String> = r.get(6)?;
                    let target_group = groups_raw.and_then(|s| {
                        let parts: Vec<&str> = s
                            .split(',')
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .collect();
                        if parts.is_empty() {
                            None
                        } else {
                            Some(parts.join(" · "))
                        }
                    });
                    Ok(DimAggRow {
                        id: r.get(0)?,
                        stable_key: full.clone(),
                        key: full.clone(),
                        name: full,
                        sub_label: Some(rtype),
                        target_group,
                        icon_cache: None,
                        up_bytes: r.get::<_, i64>(3)? as u64,
                        down_bytes: r.get::<_, i64>(4)? as u64,
                        conn_count: r.get::<_, i64>(5)? as u64,
                        child_count: 0,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                map.insert(row.stable_key.clone(), row);
            }
        }
    }

    Ok(map)
}

fn build_metric_delta(
    current: u64,
    compare: Option<u64>,
    comparable: bool,
    both_credible: bool,
    suspend_reason: Option<&str>,
) -> MetricDeltaDto {
    if !comparable {
        return MetricDeltaDto {
            current,
            compare: None,
            delta: None,
            delta_pct: None,
            status: "uncomparable".to_string(),
            reason: suspend_reason.map(str::to_string),
        };
    }
    let Some(ref_val) = compare else {
        return MetricDeltaDto {
            current,
            compare: None,
            delta: None,
            delta_pct: None,
            status: "uncomparable".to_string(),
            reason: Some("missing_reference".to_string()),
        };
    };

    let delta = current as i64 - ref_val as i64;
    // Coverage affects confidence, but a nonzero reference still defines a percentage.
    let status = if !both_credible {
        "limited"
    } else if ref_val > 0 {
        "comparable"
    } else if current == 0 {
        "unchanged"
    } else {
        "new"
    };
    MetricDeltaDto {
        current,
        compare: Some(ref_val),
        delta: Some(delta),
        delta_pct: if ref_val > 0 {
            Some(delta as f64 / ref_val as f64 * 100.0)
        } else {
            None
        },
        status: status.to_string(),
        reason: (!both_credible).then(|| "coverage_incomplete".to_string()),
    }
}

fn build_share_delta(
    cur_proxy: u64,
    cur_direct: u64,
    ref_proxy: u64,
    ref_direct: u64,
    comparable: bool,
    both_credible: bool,
    suspend_reason: Option<&str>,
) -> ProxyShareDeltaDto {
    let cur_sum = cur_proxy + cur_direct;
    let current_pct = if cur_sum > 0 {
        (cur_proxy as f64 / cur_sum as f64) * 100.0
    } else {
        0.0
    };
    if !comparable {
        return ProxyShareDeltaDto {
            current_pct,
            compare_pct: None,
            delta_pp: None,
            status: "uncomparable".to_string(),
            reason: suspend_reason.map(str::to_string),
        };
    }
    let ref_sum = ref_proxy + ref_direct;
    if ref_sum == 0 {
        return ProxyShareDeltaDto {
            current_pct,
            compare_pct: None,
            delta_pp: None,
            status: if !both_credible {
                "limited".to_string()
            } else if cur_sum == 0 {
                "unchanged".to_string()
            } else {
                "uncomparable".to_string()
            },
            reason: Some(if !both_credible {
                "coverage_incomplete".to_string()
            } else {
                "zero_reference_total".to_string()
            }),
        };
    }
    let compare_pct = (ref_proxy as f64 / ref_sum as f64) * 100.0;
    ProxyShareDeltaDto {
        current_pct,
        compare_pct: Some(compare_pct),
        delta_pp: Some(current_pct - compare_pct),
        status: if both_credible {
            "comparable"
        } else {
            "limited"
        }
        .to_string(),
        reason: (!both_credible).then(|| "coverage_incomplete".to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_ranked_dimension_page(
    cur_full: &FxHashMap<String, DimAggRow>,
    cur_comp: Option<&FxHashMap<String, DimAggRow>>,
    ref_comp: Option<&FxHashMap<String, DimAggRow>>,
    active_total_bytes: u64,
    compare_enabled: bool,
    comparable: bool,
    both_credible: bool,
    suspend_reason: Option<&str>,
    sort: &str,
    search: Option<&str>,
    offset: u64,
    limit: u64,
) -> RankedDimensionPage {
    let denom = active_total_bytes.max(1) as f64;
    let needle = search
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    // Union of all stable keys across current full, current comparable, and reference comparable
    let mut keys: HashSet<&str> =
        HashSet::with_capacity(cur_full.len() + ref_comp.map_or(0, FxHashMap::len));
    for k in cur_full.keys() {
        keys.insert(k.as_str());
    }
    if let Some(m) = cur_comp {
        for k in m.keys() {
            keys.insert(k.as_str());
        }
    }
    if compare_enabled && comparable {
        if let Some(m) = ref_comp {
            for k in m.keys() {
                keys.insert(k.as_str());
            }
        }
    }

    let mut all_items: Vec<DeltaRankItem> = Vec::with_capacity(keys.len());
    for key in keys {
        let cur_row = cur_full.get(key);
        let cur_comp_row = cur_comp.and_then(|m| m.get(key));
        let ref_row = if compare_enabled && comparable {
            ref_comp.and_then(|m| m.get(key))
        } else {
            None
        };

        let meta_row = cur_row
            .or(cur_comp_row)
            .or(ref_row)
            .expect("key came from one of the maps");

        if let Some(ref q) = needle {
            let name_match = meta_row.name.to_ascii_lowercase().contains(q);
            let group_match = meta_row
                .target_group
                .as_deref()
                .is_some_and(|g| g.to_ascii_lowercase().contains(q));
            if !name_match && !group_match {
                continue;
            }
        }

        let up_bytes = cur_row.map_or(0, |r| r.up_bytes);
        let down_bytes = cur_row.map_or(0, |r| r.down_bytes);
        let total_bytes = up_bytes + down_bytes;
        let conn_count = cur_row.map_or(0, |r| r.conn_count);
        let child_count = cur_row.map_or(0, |r| r.child_count);

        let (
            comparable_current_bytes,
            compare_total_bytes,
            compare_up_bytes,
            compare_down_bytes,
            delta_bytes,
            delta_pct,
            delta_status,
            delta_reason,
        ) = if !compare_enabled {
            (None, None, None, None, None, None, "off".to_string(), None)
        } else if !comparable {
            (
                None,
                None,
                None,
                None,
                None,
                None,
                "uncomparable".to_string(),
                suspend_reason.map(str::to_string),
            )
        } else {
            let c_cur = cur_comp_row.map_or(0, DimAggRow::total);
            let r_up = ref_row.map_or(0, |r| r.up_bytes);
            let r_dn = ref_row.map_or(0, |r| r.down_bytes);
            let r_tot = r_up + r_dn;
            let md = build_metric_delta(c_cur, Some(r_tot), true, both_credible, None);
            (
                Some(c_cur),
                Some(r_tot),
                Some(r_up),
                Some(r_dn),
                md.delta,
                md.delta_pct,
                md.status,
                md.reason,
            )
        };

        all_items.push(DeltaRankItem {
            id: meta_row.id,
            stable_key: meta_row.stable_key.clone(),
            key: meta_row.key.clone(),
            name: meta_row.name.clone(),
            sub_label: meta_row.sub_label.clone(),
            target_group: meta_row.target_group.clone(),
            icon_cache: meta_row.icon_cache.clone(),
            up_bytes,
            down_bytes,
            total_bytes,
            conn_count,
            child_count,
            share: (total_bytes as f64) / denom,
            comparable_current_bytes,
            compare_total_bytes,
            compare_up_bytes,
            compare_down_bytes,
            delta_bytes,
            delta_pct,
            delta_status,
            delta_reason,
        });
    }

    // Only the requested page needs to be ordered. Keep the rest for exact tail totals.
    let order = |a: &DeltaRankItem, b: &DeltaRankItem| {
        match sort {
            "down" => b
                .down_bytes
                .cmp(&a.down_bytes)
                .then_with(|| b.total_bytes.cmp(&a.total_bytes)),
            "up" => b
                .up_bytes
                .cmp(&a.up_bytes)
                .then_with(|| b.total_bytes.cmp(&a.total_bytes)),
            "delta_desc" if compare_enabled && comparable => b
                .delta_bytes
                .unwrap_or(i64::MIN)
                .cmp(&a.delta_bytes.unwrap_or(i64::MIN))
                .then_with(|| b.total_bytes.cmp(&a.total_bytes)),
            "delta_asc" if compare_enabled && comparable => a
                .delta_bytes
                .unwrap_or(i64::MAX)
                .cmp(&b.delta_bytes.unwrap_or(i64::MAX))
                .then_with(|| {
                    b.compare_total_bytes
                        .unwrap_or(0)
                        .cmp(&a.compare_total_bytes.unwrap_or(0))
                }),
            _ => b
                .total_bytes
                .cmp(&a.total_bytes)
                .then_with(|| b.delta_bytes.unwrap_or(0).cmp(&a.delta_bytes.unwrap_or(0))),
        }
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.stable_key.cmp(&b.stable_key))
    };

    let total_count = all_items.len() as u64;
    let clamped_limit = limit.clamp(1, MAX_HISTORY_PAGE_SIZE);
    let start_idx = (offset as usize).min(all_items.len());
    let end_idx = (start_idx + clamped_limit as usize).min(all_items.len());
    let has_more = end_idx < all_items.len();
    if has_more {
        all_items.select_nth_unstable_by(end_idx, order);
    }
    if start_idx > 0 && start_idx < end_idx {
        all_items[..end_idx].select_nth_unstable_by(start_idx, order);
    }
    all_items[start_idx..end_idx].sort_unstable_by(order);

    // Compute "Other" over all remaining tail items beyond `end_idx` so:
    // sum(items[0..end_idx].delta) + other.delta == exact total dimension delta!
    let other = if has_more {
        let tail = &all_items[end_idx..];
        let mut up_sum = 0u64;
        let mut dn_sum = 0u64;
        let mut cc_sum = 0u64;
        let mut cur_comp_sum = 0u64;
        let mut ref_comp_sum = 0u64;
        let mut delta_sum = 0i64;
        for it in tail {
            up_sum += it.up_bytes;
            dn_sum += it.down_bytes;
            cc_sum += it.conn_count;
            if let Some(v) = it.comparable_current_bytes {
                cur_comp_sum += v;
            }
            if let Some(v) = it.compare_total_bytes {
                ref_comp_sum += v;
            }
            if let Some(d) = it.delta_bytes {
                delta_sum += d;
            }
        }
        let tot = up_sum + dn_sum;
        Some(OtherSummaryDto {
            item_count: tail.len() as u64,
            up_bytes: up_sum,
            down_bytes: dn_sum,
            total_bytes: tot,
            conn_count: cc_sum,
            share: (tot as f64) / denom,
            comparable_current_bytes: (compare_enabled && comparable).then_some(cur_comp_sum),
            compare_total_bytes: (compare_enabled && comparable).then_some(ref_comp_sum),
            delta_bytes: (compare_enabled && comparable).then_some(delta_sum),
        })
    } else {
        None
    };

    let items = all_items
        .into_iter()
        .skip(start_idx)
        .take(end_idx - start_idx)
        .collect();

    RankedDimensionPage {
        items,
        total_count,
        offset,
        limit: clamped_limit,
        has_more,
        other,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn query_history_overview_with_plan(
    conn: &mut Connection,
    plan: &ResolvedTimePlan,
    req: &HistoryOverviewRequest,
    live_coverage: &LiveCoverageSnapshot,
    live_active_last_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
    stale_flush_timeout: bool,
) -> Result<HistoryOverviewSnapshot, String> {
    validate_tier_filters(conn, &req.filter, plan.native_data_tier, &req.domain_mode)?;
    let cmp_tier_err = plan.compare.as_ref().and_then(|cmp| {
        if cmp.comparable {
            validate_tier_filters(conn, &req.filter, cmp.common_tier, &req.domain_mode).err()
        } else {
            None
        }
    });

    // If comparison's common_tier is incompatible with the active filter, isolate the failure
    // to comparison and serve the current period on its own native tier.
    let mut range_meta = plan.to_range_meta();
    let (effective_tier, owned_buckets) =
        if cmp_tier_err.is_some() && plan.data_tier != plan.native_data_tier {
            let (native_step, coarsened) = select_chart_step(
                plan.native_data_tier,
                plan.display_end_ts - plan.display_start_ts,
            );
            let native_buckets = build_chart_buckets_with_tz(
                &SystemLocalTz,
                plan.query_start_ts,
                plan.query_end_ts,
                native_step,
            );
            range_meta.data_tier = plan.native_data_tier.as_str().to_string();
            range_meta.bucket_sec = native_step;
            range_meta.coarsened_for_bucket_cap = coarsened;
            range_meta.degraded_reason = coarsened.then(|| "coarsened_for_bucket_cap".to_string());
            (plan.native_data_tier, Some(native_buckets))
        } else {
            (plan.data_tier, None)
        };
    let effective_buckets: &[(i64, i64)] = owned_buckets.as_deref().unwrap_or(&plan.buckets);

    // Single DEFERRED read transaction for consistent snapshot across totals, series, coverage,
    // comparison, and all 4 leaderboards.
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    let last_hourly = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let last_daily = read_meta_i64(&tx, "last_daily_rollup_ts");

    let cur_filter = req
        .filter
        .to_traffic_filter(plan.query_start_ts, plan.query_end_ts);
    let totals = query_period_totals(&tx, &cur_filter, effective_tier, last_hourly, last_daily)?;

    // 1. Current series & coverage
    let raw_points =
        query_series_points(&tx, &cur_filter, effective_tier, last_hourly, last_daily)?;

    let mut ts_col = Vec::with_capacity(effective_buckets.len());
    let mut bucket_ends = Vec::with_capacity(effective_buckets.len());
    let mut down_col = Vec::with_capacity(effective_buckets.len());
    let mut up_col = Vec::with_capacity(effective_buckets.len());
    let mut bucket_totals = Vec::with_capacity(effective_buckets.len());
    let mut earliest_ts: Option<i64> = None;

    for &(bs, be) in effective_buckets {
        let (dn, up) = sum_points_in_bucket(&raw_points, bs, be);
        if earliest_ts.is_none() && (dn > 0 || up > 0) {
            earliest_ts = Some(bs);
        }
        ts_col.push(bs);
        bucket_ends.push(be);
        down_col.push(dn);
        up_col.push(up);
        bucket_totals.push(dn + up);
    }

    let cur_cov = evaluate_coverage(
        &tx,
        live_coverage,
        live_active_last_ts,
        plan.display_start_ts,
        plan.display_end_ts,
        plan.cutoff_ts,
        effective_buckets,
        &bucket_totals,
        effective_tier,
        retention_minute_days,
        retention_hour_days,
    )?;

    // 2. Optional comparison period (isolated error capture so current data always survives)
    let mut compare_summary: Option<CompareSummaryDto> = None;
    let mut cur_comp_same_as_full = true;
    let mut cmp_comparable = false;
    let mut both_credible = false;
    let mut cmp_suspend_reason: Option<String> = None;

    if let Some(ref cmp) = plan.compare {
        cmp_suspend_reason = cmp_tier_err.clone().or_else(|| cmp.suspend_reason.clone());
        if cmp.comparable && cmp_tier_err.is_none() {
            cmp_comparable = true;
            cur_comp_same_as_full = cmp.current_comparable_start_ts == plan.query_start_ts
                && cmp.current_comparable_end_ts == plan.query_end_ts
                && cmp.common_tier == effective_tier;

            let cur_comp_filter = req.filter.to_traffic_filter(
                cmp.current_comparable_start_ts,
                cmp.current_comparable_end_ts,
            );
            let ref_filter = req
                .filter
                .to_traffic_filter(cmp.compare_start_ts, cmp.compare_end_ts);

            let cmp_eval_res = (|| -> Result<(CompareSummaryDto, bool), String> {
                let comp_cur_totals = if cur_comp_same_as_full {
                    totals.clone()
                } else {
                    query_period_totals(
                        &tx,
                        &cur_comp_filter,
                        cmp.common_tier,
                        last_hourly,
                        last_daily,
                    )?
                };
                let ref_totals = query_period_totals(
                    &tx,
                    &ref_filter,
                    cmp.common_tier,
                    last_hourly,
                    last_daily,
                )?;

                // Evaluate coverage on the comparable slices of BOTH periods
                let cur_comp_cov = if cmp.current_comparable_start_ts == plan.display_start_ts
                    && cmp.current_comparable_end_ts == plan.display_end_ts
                {
                    cur_cov.summary.clone()
                } else {
                    evaluate_coverage(
                        &tx,
                        live_coverage,
                        live_active_last_ts,
                        cmp.current_comparable_start_ts,
                        cmp.current_comparable_end_ts,
                        plan.cutoff_ts,
                        &[],
                        &[],
                        cmp.common_tier,
                        retention_minute_days,
                        retention_hour_days,
                    )?
                    .summary
                };

                // Build reference series aligned to current buckets
                let ref_raw_points = query_series_points(
                    &tx,
                    &ref_filter,
                    cmp.common_tier,
                    last_hourly,
                    last_daily,
                )?;

                let mut ref_concrete_buckets: Vec<(i64, i64)> = Vec::new();
                let mut ref_concrete_totals: Vec<u64> = Vec::new();
                let mut ref_slot_indices: Vec<Option<usize>> =
                    Vec::with_capacity(plan.buckets.len());

                let mut cmp_ts_col: Vec<Option<i64>> = Vec::with_capacity(plan.buckets.len());
                let mut cmp_dn_col: Vec<Option<u64>> = Vec::with_capacity(plan.buckets.len());
                let mut cmp_up_col: Vec<Option<u64>> = Vec::with_capacity(plan.buckets.len());
                let mut comparable_mask: Vec<bool> = Vec::with_capacity(plan.buckets.len());

                for slot in &plan.compare_buckets {
                    if let Some((rs, re)) = *slot {
                        let (dn, up) = sum_points_in_bucket(&ref_raw_points, rs, re);
                        let cidx = ref_concrete_buckets.len();
                        ref_concrete_buckets.push((rs, re));
                        ref_concrete_totals.push(dn + up);
                        ref_slot_indices.push(Some(cidx));
                        cmp_ts_col.push(Some(rs));
                        cmp_dn_col.push(Some(dn));
                        cmp_up_col.push(Some(up));
                        comparable_mask.push(true);
                    } else {
                        ref_slot_indices.push(None);
                        cmp_ts_col.push(None);
                        cmp_dn_col.push(None);
                        cmp_up_col.push(None);
                        comparable_mask.push(false);
                    }
                }

                let ref_cov_eval = evaluate_coverage(
                    &tx,
                    live_coverage,
                    live_active_last_ts,
                    cmp.compare_start_ts,
                    cmp.compare_end_ts,
                    plan.cutoff_ts,
                    &ref_concrete_buckets,
                    &ref_concrete_totals,
                    cmp.common_tier,
                    retention_minute_days,
                    retention_hour_days,
                )?;

                let mut cmp_bucket_states = Vec::with_capacity(plan.buckets.len());
                let mut cmp_bucket_reasons = Vec::with_capacity(plan.buckets.len());
                for (i, slot_idx) in ref_slot_indices.into_iter().enumerate() {
                    if let Some(ci) = slot_idx {
                        let st = ref_cov_eval.bucket_states[ci];
                        let rs = ref_cov_eval.bucket_reasons[ci].clone();
                        if matches!(
                            st,
                            BucketCoverageState::Uncollected | BucketCoverageState::Unknown
                        ) && ref_concrete_totals[ci] == 0
                        {
                            cmp_dn_col[i] = None;
                            cmp_up_col[i] = None;
                        }
                        cmp_bucket_states.push(st);
                        cmp_bucket_reasons.push(rs);
                    } else {
                        cmp_bucket_states.push(BucketCoverageState::Unknown);
                        cmp_bucket_reasons.push(Some("no_matching_period".to_string()));
                    }
                }

                let credible =
                    cur_comp_cov.credible_for_compare && ref_cov_eval.summary.credible_for_compare;

                let cur_proxy = comp_cur_totals.proxy_up + comp_cur_totals.proxy_down;
                let ref_proxy = ref_totals.proxy_up + ref_totals.proxy_down;
                let cur_direct = comp_cur_totals.direct_up + comp_cur_totals.direct_down;
                let ref_direct = ref_totals.direct_up + ref_totals.direct_down;

                let proxy_delta =
                    build_metric_delta(cur_proxy, Some(ref_proxy), true, credible, None);
                let direct_delta =
                    build_metric_delta(cur_direct, Some(ref_direct), true, credible, None);
                let active_delta = build_metric_delta(
                    comp_cur_totals.active_total_bytes,
                    Some(ref_totals.active_total_bytes),
                    true,
                    credible,
                    None,
                );
                let proxy_share_delta = build_share_delta(
                    cur_proxy, cur_direct, ref_proxy, ref_direct, true, credible, None,
                );
                let conns_delta = build_metric_delta(
                    comp_cur_totals.total_conns,
                    Some(ref_totals.total_conns),
                    true,
                    credible,
                    None,
                );

                Ok((
                    CompareSummaryDto {
                        meta: plan.to_compare_meta().unwrap(),
                        coverage: ref_cov_eval.summary,
                        comparable_current: comp_cur_totals,
                        compare_totals: ref_totals,
                        proxy_delta,
                        direct_delta,
                        active_delta,
                        proxy_share_delta,
                        conns_delta,
                        series: Some(CompareSeriesDto {
                            timestamps: cmp_ts_col,
                            down: cmp_dn_col,
                            up: cmp_up_col,
                            bucket_states: cmp_bucket_states,
                            bucket_reasons: cmp_bucket_reasons,
                            comparable_mask,
                        }),
                        error: None,
                    },
                    credible,
                ))
            })();

            match cmp_eval_res {
                Ok((summary, credible)) => {
                    both_credible = credible;
                    compare_summary = Some(summary);
                }
                Err(err) => {
                    cmp_comparable = false;
                    cmp_suspend_reason = Some("compare_query_failed".to_string());
                    let mut cmp_meta = plan.to_compare_meta().unwrap();
                    cmp_meta.comparable = false;
                    cmp_meta.suspend_reason = cmp_suspend_reason.clone();
                    compare_summary = Some(CompareSummaryDto {
                        meta: cmp_meta,
                        coverage: CoverageSummaryDto {
                            total_sec: 0,
                            active_sec: 0,
                            estimated_sec: 0,
                            partial_sec: 0,
                            paused_sec: 0,
                            disconnected_sec: 0,
                            missing_sec: 0,
                            unknown_sec: 0,
                            credible_for_compare: false,
                            archived_precision: "exact".to_string(),
                            quality: "unknown".to_string(),
                            segments: Vec::new(),
                            segments_truncated: false,
                            gap_details: None,
                        },
                        comparable_current: PeriodTotalsDto::default(),
                        compare_totals: PeriodTotalsDto::default(),
                        proxy_delta: build_metric_delta(
                            totals.proxy_up + totals.proxy_down,
                            None,
                            false,
                            false,
                            Some("compare_query_failed"),
                        ),
                        direct_delta: build_metric_delta(
                            totals.direct_up + totals.direct_down,
                            None,
                            false,
                            false,
                            Some("compare_query_failed"),
                        ),
                        active_delta: build_metric_delta(
                            totals.active_total_bytes,
                            None,
                            false,
                            false,
                            Some("compare_query_failed"),
                        ),
                        proxy_share_delta: build_share_delta(
                            totals.proxy_up + totals.proxy_down,
                            totals.direct_up + totals.direct_down,
                            0,
                            0,
                            false,
                            false,
                            Some("compare_query_failed"),
                        ),
                        conns_delta: build_metric_delta(
                            totals.total_conns,
                            None,
                            false,
                            false,
                            Some("compare_query_failed"),
                        ),
                        series: None,
                        error: Some(err),
                    });
                }
            }
        } else {
            // Comparison requested but suspended (e.g. zoom outside compare period, empty comparable window,
            // or filter unsupported on comparison's archived tier)
            let reason = cmp_suspend_reason.as_deref();
            let mut cmp_meta = plan.to_compare_meta().unwrap();
            cmp_meta.comparable = false;
            cmp_meta.suspend_reason = cmp_suspend_reason.clone();
            compare_summary = Some(CompareSummaryDto {
                meta: cmp_meta,
                coverage: CoverageSummaryDto {
                    total_sec: 0,
                    active_sec: 0,
                    estimated_sec: 0,
                    partial_sec: 0,
                    paused_sec: 0,
                    disconnected_sec: 0,
                    missing_sec: 0,
                    unknown_sec: 0,
                    credible_for_compare: false,
                    archived_precision: "exact".to_string(),
                    quality: "unknown".to_string(),
                    segments: Vec::new(),
                    segments_truncated: false,
                    gap_details: None,
                },
                comparable_current: PeriodTotalsDto::default(),
                compare_totals: PeriodTotalsDto::default(),
                proxy_delta: build_metric_delta(
                    totals.proxy_up + totals.proxy_down,
                    None,
                    false,
                    false,
                    reason,
                ),
                direct_delta: build_metric_delta(
                    totals.direct_up + totals.direct_down,
                    None,
                    false,
                    false,
                    reason,
                ),
                active_delta: build_metric_delta(
                    totals.active_total_bytes,
                    None,
                    false,
                    false,
                    reason,
                ),
                proxy_share_delta: build_share_delta(
                    totals.proxy_up + totals.proxy_down,
                    totals.direct_up + totals.direct_down,
                    0,
                    0,
                    false,
                    false,
                    reason,
                ),
                conns_delta: build_metric_delta(totals.total_conns, None, false, false, reason),
                series: None,
                error: None,
            });
        }
    }

    // 3. Build all 4 ranked dimension pages (union-before-truncate!)
    let page_limit = req
        .page_size
        .unwrap_or(DEFAULT_HISTORY_PAGE_SIZE)
        .clamp(1, MAX_HISTORY_PAGE_SIZE);
    let compare_enabled = plan.compare.is_some();

    let build_dim = |dim: DimensionKind, sort: &str| -> Result<RankedDimensionPage, String> {
        let cur_full = query_dimension_agg_all(
            &tx,
            &cur_filter,
            effective_tier,
            dim,
            &req.domain_mode,
            &req.proxy_mode,
            last_hourly,
            last_daily,
            true,
        )?;

        let (cur_comp_owned, ref_comp_owned) = if let Some(ref cmp) = plan.compare {
            if cmp_comparable {
                let cur_c = if cur_comp_same_as_full {
                    None
                } else {
                    let cf = req.filter.to_traffic_filter(
                        cmp.current_comparable_start_ts,
                        cmp.current_comparable_end_ts,
                    );
                    Some(query_dimension_agg_all(
                        &tx,
                        &cf,
                        cmp.common_tier,
                        dim,
                        &req.domain_mode,
                        &req.proxy_mode,
                        last_hourly,
                        last_daily,
                        false,
                    )?)
                };
                let rf = req
                    .filter
                    .to_traffic_filter(cmp.compare_start_ts, cmp.compare_end_ts);
                let ref_c = Some(query_dimension_agg_all(
                    &tx,
                    &rf,
                    cmp.common_tier,
                    dim,
                    &req.domain_mode,
                    &req.proxy_mode,
                    last_hourly,
                    last_daily,
                    false,
                )?);
                (cur_c, ref_c)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let cur_comp_ref = if compare_enabled && cmp_comparable {
            Some(cur_comp_owned.as_ref().unwrap_or(&cur_full))
        } else {
            None
        };

        Ok(build_ranked_dimension_page(
            &cur_full,
            cur_comp_ref,
            ref_comp_owned.as_ref(),
            totals.active_total_bytes,
            compare_enabled,
            cmp_comparable,
            both_credible,
            cmp_suspend_reason.as_deref(),
            sort,
            None,
            0,
            page_limit,
        ))
    };

    let apps = build_dim(
        DimensionKind::App,
        req.app_sort.as_deref().unwrap_or("total"),
    )?;
    let domains = build_dim(
        DimensionKind::Domain,
        req.domain_sort.as_deref().unwrap_or("total"),
    )?;
    let proxies = build_dim(
        DimensionKind::Proxy,
        req.proxy_sort.as_deref().unwrap_or("total"),
    )?;
    let rules = build_dim(
        DimensionKind::Rule,
        req.rule_sort.as_deref().unwrap_or("total"),
    )?;

    drop(tx);

    Ok(HistoryOverviewSnapshot {
        range: range_meta,
        stale_flush_timeout,
        totals,
        earliest_ts,
        series: (ts_col, down_col, up_col),
        bucket_ends,
        bucket_states: cur_cov.bucket_states,
        bucket_reasons: cur_cov.bucket_reasons,
        coverage: cur_cov.summary,
        compare: compare_summary,
        apps,
        domains,
        proxies,
        rules,
    })
}

pub fn query_history_dimension_page_with_plan(
    conn: &mut Connection,
    plan: &ResolvedTimePlan,
    req: &HistoryDimensionPageRequest,
    live_coverage: &LiveCoverageSnapshot,
    live_active_last_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<RankedDimensionPage, String> {
    let dim = DimensionKind::parse(&req.dimension)?;
    validate_tier_filters(conn, &req.filter, plan.native_data_tier, &req.domain_mode)?;
    let cmp_tier_err = plan.compare.as_ref().and_then(|cmp| {
        if cmp.comparable {
            validate_tier_filters(conn, &req.filter, cmp.common_tier, &req.domain_mode).err()
        } else {
            None
        }
    });
    let effective_tier = if cmp_tier_err.is_some() {
        plan.native_data_tier
    } else {
        plan.data_tier
    };

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    let last_hourly = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let last_daily = read_meta_i64(&tx, "last_daily_rollup_ts");

    let cur_filter = req
        .filter
        .to_traffic_filter(plan.query_start_ts, plan.query_end_ts);
    let totals = query_period_totals(&tx, &cur_filter, effective_tier, last_hourly, last_daily)?;

    let cur_full = query_dimension_agg_all(
        &tx,
        &cur_filter,
        effective_tier,
        dim,
        &req.domain_mode,
        &req.proxy_mode,
        last_hourly,
        last_daily,
        true,
    )?;

    let compare_enabled = plan.compare.is_some();
    let mut comparable = false;
    let mut both_credible = false;
    let mut suspend_reason: Option<String> = None;
    let mut cur_comp_owned: Option<FxHashMap<String, DimAggRow>> = None;
    let mut ref_comp_owned: Option<FxHashMap<String, DimAggRow>> = None;

    if let Some(ref cmp) = plan.compare {
        suspend_reason = cmp_tier_err.clone().or_else(|| cmp.suspend_reason.clone());
        if cmp.comparable && cmp_tier_err.is_none() {
            type DimAggMap = FxHashMap<String, DimAggRow>;
            let cmp_res = (|| -> Result<(Option<DimAggMap>, DimAggMap, bool), String> {
                let same_as_full = cmp.current_comparable_start_ts == plan.query_start_ts
                    && cmp.current_comparable_end_ts == plan.query_end_ts
                    && cmp.common_tier == effective_tier;
                let cur_c = if same_as_full {
                    None
                } else {
                    let cf = req.filter.to_traffic_filter(
                        cmp.current_comparable_start_ts,
                        cmp.current_comparable_end_ts,
                    );
                    Some(query_dimension_agg_all(
                        &tx,
                        &cf,
                        cmp.common_tier,
                        dim,
                        &req.domain_mode,
                        &req.proxy_mode,
                        last_hourly,
                        last_daily,
                        false,
                    )?)
                };
                let rf = req
                    .filter
                    .to_traffic_filter(cmp.compare_start_ts, cmp.compare_end_ts);
                let ref_c = query_dimension_agg_all(
                    &tx,
                    &rf,
                    cmp.common_tier,
                    dim,
                    &req.domain_mode,
                    &req.proxy_mode,
                    last_hourly,
                    last_daily,
                    false,
                )?;

                let cur_cov = evaluate_coverage(
                    &tx,
                    live_coverage,
                    live_active_last_ts,
                    cmp.current_comparable_start_ts,
                    cmp.current_comparable_end_ts,
                    plan.cutoff_ts,
                    &[],
                    &[],
                    cmp.common_tier,
                    retention_minute_days,
                    retention_hour_days,
                )?;
                let ref_cov = evaluate_coverage(
                    &tx,
                    live_coverage,
                    live_active_last_ts,
                    cmp.compare_start_ts,
                    cmp.compare_end_ts,
                    plan.cutoff_ts,
                    &[],
                    &[],
                    cmp.common_tier,
                    retention_minute_days,
                    retention_hour_days,
                )?;
                Ok((
                    cur_c,
                    ref_c,
                    cur_cov.summary.credible_for_compare && ref_cov.summary.credible_for_compare,
                ))
            })();
            match cmp_res {
                Ok((cur_c, ref_c, credible)) => {
                    comparable = true;
                    both_credible = credible;
                    cur_comp_owned = cur_c;
                    ref_comp_owned = Some(ref_c);
                }
                Err(_) => {
                    suspend_reason = Some("compare_query_failed".to_string());
                }
            }
        }
    }

    let cur_comp_ref = if compare_enabled && comparable {
        Some(cur_comp_owned.as_ref().unwrap_or(&cur_full))
    } else {
        None
    };

    let page = build_ranked_dimension_page(
        &cur_full,
        cur_comp_ref,
        ref_comp_owned.as_ref(),
        totals.active_total_bytes,
        compare_enabled,
        comparable,
        both_credible,
        suspend_reason.as_deref(),
        &req.sort,
        req.search.as_deref(),
        req.offset,
        req.limit,
    );
    drop(tx);
    Ok(page)
}

fn compute_suggested_zoom(
    start_ts: i64,
    end_ts: i64,
    parent_start: Option<i64>,
    parent_end: Option<i64>,
) -> (bool, i64, i64) {
    let dur = (end_ts - start_ts).max(1);
    if dur >= 15 {
        return (true, start_ts, end_ts);
    }
    let mid = start_ts + dur / 2;
    let mut zs = mid - 7;
    let mut ze = zs + 15;
    if let Some(pe) = parent_end {
        if ze > pe {
            ze = pe;
            zs = ze - 15;
        }
    }
    if let Some(ps) = parent_start {
        if zs < ps {
            zs = ps;
            ze = (zs + 15).min(parent_end.unwrap_or(zs + 15));
        }
    }
    (false, zs, ze.max(zs + 1))
}

fn wrap_ring_dimension_page(
    items: Vec<RankItem>,
    active_total_bytes: u64,
    search: Option<&str>,
    offset: u64,
    limit: u64,
) -> RankedDimensionPage {
    let needle = search
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let filtered: Vec<RankItem> = if let Some(ref q) = needle {
        items
            .into_iter()
            .filter(|r| {
                r.name.to_ascii_lowercase().contains(q)
                    || r.target_group
                        .as_deref()
                        .is_some_and(|g| g.to_ascii_lowercase().contains(q))
            })
            .collect()
    } else {
        items
    };

    let total_count = filtered.len() as u64;
    let clamped_limit = limit.clamp(1, MAX_HISTORY_PAGE_SIZE);
    let start_idx = (offset as usize).min(filtered.len());
    let end_idx = (start_idx + clamped_limit as usize).min(filtered.len());
    let has_more = end_idx < filtered.len();
    let other = if has_more {
        let tail = &filtered[end_idx..];
        let up: u64 = tail.iter().map(|i| i.up_bytes).sum();
        let dn: u64 = tail.iter().map(|i| i.down_bytes).sum();
        let cc: u64 = tail.iter().map(|i| i.conn_count).sum();
        let tot = up + dn;
        Some(OtherSummaryDto {
            item_count: tail.len() as u64,
            up_bytes: up,
            down_bytes: dn,
            total_bytes: tot,
            conn_count: cc,
            share: (tot as f64) / (active_total_bytes.max(1) as f64),
            comparable_current_bytes: None,
            compare_total_bytes: None,
            delta_bytes: None,
        })
    } else {
        None
    };
    let mapped: Vec<DeltaRankItem> = filtered
        .into_iter()
        .skip(start_idx)
        .take(end_idx - start_idx)
        .map(|r| DeltaRankItem {
            id: r.id,
            stable_key: r.key.clone(),
            key: r.key,
            name: r.name,
            sub_label: r.sub_label,
            target_group: r.target_group,
            icon_cache: r.icon_cache,
            up_bytes: r.up_bytes,
            down_bytes: r.down_bytes,
            total_bytes: r.total_bytes,
            conn_count: r.conn_count,
            child_count: r.child_count,
            share: r.share,
            comparable_current_bytes: None,
            compare_total_bytes: None,
            compare_up_bytes: None,
            compare_down_bytes: None,
            delta_bytes: None,
            delta_pct: None,
            delta_status: "off".to_string(),
            delta_reason: None,
        })
        .collect();
    RankedDimensionPage {
        items: mapped,
        total_count,
        offset,
        limit: clamped_limit,
        has_more,
        other,
    }
}

pub fn history_dimension_page_from_ring(
    ring: &SecondRingBuffer,
    app_icons: &FxHashMap<u32, String>,
    plan: &ResolvedTimePlan,
    req: &HistoryDimensionPageRequest,
) -> Result<RankedDimensionPage, String> {
    let dim = DimensionKind::parse(&req.dimension)?;
    let inclusive_end = (plan.display_end_ts - 1).max(plan.display_start_ts);
    let mut filter = req
        .filter
        .to_traffic_filter(plan.display_start_ts, inclusive_end);
    match dim {
        DimensionKind::App => filter.sorts.app = Some(req.sort.clone()),
        DimensionKind::Domain => filter.sorts.domain = Some(req.sort.clone()),
        DimensionKind::Proxy => filter.sorts.proxy = Some(req.sort.clone()),
        DimensionKind::Rule => filter.sorts.rule = Some(req.sort.clone()),
    }
    let snap = ring.query_ranked_overview(
        &filter,
        &req.domain_mode,
        &req.proxy_mode,
        app_icons,
        usize::MAX,
    );
    let active_total_bytes = match filter.effective_scope() {
        TrafficScope::Proxy => snap.proxy_up + snap.proxy_down,
        TrafficScope::Direct => snap.direct_up + snap.direct_down,
        TrafficScope::ProxyAndDirect => {
            snap.proxy_up + snap.proxy_down + snap.direct_up + snap.direct_down
        }
        TrafficScope::All => snap.series.1.iter().sum::<u64>() + snap.series.2.iter().sum::<u64>(),
    };
    let items = match dim {
        DimensionKind::App => snap.top_apps,
        DimensionKind::Domain => snap.top_domains,
        DimensionKind::Proxy => snap.top_proxies,
        DimensionKind::Rule => snap.top_rules,
    };
    Ok(wrap_ring_dimension_page(
        items,
        active_total_bytes,
        req.search.as_deref(),
        req.offset,
        req.limit,
    ))
}

pub fn history_overview_from_ring(
    ring: &SecondRingBuffer,
    app_icons: &FxHashMap<u32, String>,
    plan: &ResolvedTimePlan,
    req: &HistoryOverviewRequest,
) -> HistoryOverviewSnapshot {
    let inclusive_end = (plan.display_end_ts - 1).max(plan.display_start_ts);
    let mut filter = req
        .filter
        .to_traffic_filter(plan.display_start_ts, inclusive_end);
    filter.sorts.app.clone_from(&req.app_sort);
    filter.sorts.domain.clone_from(&req.domain_sort);
    filter.sorts.proxy.clone_from(&req.proxy_sort);
    filter.sorts.rule.clone_from(&req.rule_sort);
    let snap = ring.query_ranked_overview(
        &filter,
        &req.domain_mode,
        &req.proxy_mode,
        app_icons,
        usize::MAX,
    );
    let step = snap.bucket_sec.max(1);
    let n = snap.series.0.len();
    let bucket_ends: Vec<i64> = snap.series.0.iter().map(|&ts| ts + step).collect();
    let bucket_states = vec![BucketCoverageState::Collected; n];
    let bucket_reasons = vec![None; n];
    let dur = (plan.display_end_ts - plan.display_start_ts).max(1) as u64;

    let scope = filter.effective_scope();
    let active_total_bytes = match scope {
        TrafficScope::Proxy => snap.proxy_up + snap.proxy_down,
        TrafficScope::Direct => snap.direct_up + snap.direct_down,
        TrafficScope::ProxyAndDirect => {
            snap.proxy_up + snap.proxy_down + snap.direct_up + snap.direct_down
        }
        TrafficScope::All => snap.series.1.iter().sum::<u64>() + snap.series.2.iter().sum::<u64>(),
    };

    let page_limit = req
        .page_size
        .unwrap_or(DEFAULT_HISTORY_PAGE_SIZE)
        .clamp(1, MAX_HISTORY_PAGE_SIZE);
    let wrap_page = |items: Vec<RankItem>| -> RankedDimensionPage {
        wrap_ring_dimension_page(items, active_total_bytes, None, 0, page_limit)
    };

    let mut range_meta = plan.to_range_meta();
    range_meta.data_tier = "second".to_string();
    range_meta.bucket_sec = step;

    HistoryOverviewSnapshot {
        range: range_meta,
        stale_flush_timeout: false,
        totals: PeriodTotalsDto {
            proxy_up: snap.proxy_up,
            proxy_down: snap.proxy_down,
            direct_up: snap.direct_up,
            direct_down: snap.direct_down,
            reject_up: 0,
            reject_down: 0,
            total_conns: snap.total_conns,
            active_total_bytes,
        },
        earliest_ts: snap.earliest_ts,
        series: snap.series,
        bucket_ends,
        bucket_states,
        bucket_reasons,
        coverage: CoverageSummaryDto {
            total_sec: dur,
            active_sec: dur,
            estimated_sec: 0,
            partial_sec: 0,
            paused_sec: 0,
            disconnected_sec: 0,
            missing_sec: 0,
            unknown_sec: 0,
            credible_for_compare: true,
            archived_precision: "exact".to_string(),
            quality: "complete".to_string(),
            segments: Vec::new(),
            segments_truncated: false,
            gap_details: None,
        },
        compare: None,
        apps: wrap_page(snap.top_apps),
        domains: wrap_page(snap.top_domains),
        proxies: wrap_page(snap.top_proxies),
        rules: wrap_page(snap.top_rules),
    }
}

pub fn inspect_bucket_from_ring(
    ring: &SecondRingBuffer,
    app_icons: &FxHashMap<u32, String>,
    req: &BucketInspectRequest,
) -> BucketInspectionDto {
    let inclusive_end = (req.end_ts - 1).max(req.start_ts);
    let filter = req.filter.to_traffic_filter(req.start_ts, inclusive_end);
    let snap = ring.query_overview(&filter, &req.domain_mode, &req.proxy_mode, app_icons);
    let (up_bytes, down_bytes) = match filter.effective_scope() {
        TrafficScope::Proxy => (snap.proxy_up, snap.proxy_down),
        TrafficScope::Direct => (snap.direct_up, snap.direct_down),
        TrafficScope::ProxyAndDirect => (
            snap.proxy_up + snap.direct_up,
            snap.proxy_down + snap.direct_down,
        ),
        TrafficScope::All => (snap.series.2.iter().sum(), snap.series.1.iter().sum()),
    };
    let dur = (req.end_ts - req.start_ts).max(1) as u64;
    let (can_zoom_directly, zs, ze) = compute_suggested_zoom(
        req.start_ts,
        req.end_ts,
        req.parent_start_ts,
        req.parent_end_ts,
    );
    let top_apps = snap.top_apps.into_iter().take(5).collect();
    let top_domains = snap.top_domains.into_iter().take(5).collect();

    BucketInspectionDto {
        start_ts: req.start_ts,
        end_ts: req.end_ts,
        up_bytes,
        down_bytes,
        total_bytes: up_bytes + down_bytes,
        conn_count: snap.total_conns,
        data_tier: "second".to_string(),
        coverage_state: BucketCoverageState::Collected,
        coverage_reason: None,
        covered_sec: dur,
        duration_sec: dur,
        top_apps,
        top_domains,
        can_zoom_directly,
        suggested_zoom_start_ts: zs,
        suggested_zoom_end_ts: ze,
    }
}

pub fn inspect_bucket_from_sqlite(
    conn: &mut Connection,
    req: &BucketInspectRequest,
    live_coverage: &LiveCoverageSnapshot,
    live_active_last_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<BucketInspectionDto, String> {
    if req.end_ts <= req.start_ts {
        return Err("inverted_or_empty_bucket".to_string());
    }
    let now_ts = req
        .anchor_ts
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    let tier = crate::db::time_range::select_data_tier(
        req.start_ts,
        req.end_ts,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    validate_tier_filters(conn, &req.filter, tier, &req.domain_mode)?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    let last_hourly = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let last_daily = read_meta_i64(&tx, "last_daily_rollup_ts");

    let filter = req.filter.to_traffic_filter(req.start_ts, req.end_ts);
    let totals = query_period_totals(&tx, &filter, tier, last_hourly, last_daily)?;

    let (up_bytes, down_bytes) = match filter.effective_scope() {
        TrafficScope::Proxy => (totals.proxy_up, totals.proxy_down),
        TrafficScope::Direct => (totals.direct_up, totals.direct_down),
        TrafficScope::ProxyAndDirect => (
            totals.proxy_up + totals.direct_up,
            totals.proxy_down + totals.direct_down,
        ),
        TrafficScope::All => (
            totals.proxy_up + totals.direct_up + totals.reject_up,
            totals.proxy_down + totals.direct_down + totals.reject_down,
        ),
    };
    let total_bytes = up_bytes + down_bytes;
    let denom = total_bytes.max(1) as f64;

    let apps_map = query_dimension_agg_all(
        &tx,
        &filter,
        tier,
        DimensionKind::App,
        &req.domain_mode,
        &req.proxy_mode,
        last_hourly,
        last_daily,
        false,
    )?;
    let mut top_apps: Vec<RankItem> = apps_map
        .into_values()
        .map(|r| {
            let tot = r.total();
            RankItem {
                id: r.id,
                key: r.key,
                name: r.name,
                sub_label: r.sub_label,
                target_group: r.target_group,
                icon_cache: r.icon_cache,
                up_bytes: r.up_bytes,
                down_bytes: r.down_bytes,
                total_bytes: tot,
                conn_count: r.conn_count,
                child_count: 0,
                share: (tot as f64) / denom,
            }
        })
        .collect();
    top_apps.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
    top_apps.truncate(5);

    let dom_map = query_dimension_agg_all(
        &tx,
        &filter,
        tier,
        DimensionKind::Domain,
        &req.domain_mode,
        &req.proxy_mode,
        last_hourly,
        last_daily,
        false,
    )?;
    let mut top_domains: Vec<RankItem> = dom_map
        .into_values()
        .map(|r| {
            let tot = r.total();
            RankItem {
                id: r.id,
                key: r.key,
                name: r.name,
                sub_label: r.sub_label,
                target_group: r.target_group,
                icon_cache: r.icon_cache,
                up_bytes: r.up_bytes,
                down_bytes: r.down_bytes,
                total_bytes: tot,
                conn_count: r.conn_count,
                child_count: 0,
                share: (tot as f64) / denom,
            }
        })
        .collect();
    top_domains.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));
    top_domains.truncate(5);

    let cov = evaluate_coverage(
        &tx,
        live_coverage,
        live_active_last_ts,
        req.start_ts,
        req.end_ts,
        now_ts,
        &[(req.start_ts, req.end_ts)],
        &[total_bytes],
        tier,
        retention_minute_days,
        retention_hour_days,
    )?;
    drop(tx);

    let covered_sec = cov.summary.active_sec + cov.summary.estimated_sec + cov.summary.partial_sec;
    let duration_sec = (req.end_ts - req.start_ts).max(1) as u64;
    let (can_zoom_directly, zs, ze) = compute_suggested_zoom(
        req.start_ts,
        req.end_ts,
        req.parent_start_ts,
        req.parent_end_ts,
    );

    Ok(BucketInspectionDto {
        start_ts: req.start_ts,
        end_ts: req.end_ts,
        up_bytes,
        down_bytes,
        total_bytes,
        conn_count: totals.total_conns,
        data_tier: tier.as_str().to_string(),
        coverage_state: cov
            .bucket_states
            .first()
            .copied()
            .unwrap_or(BucketCoverageState::Unknown),
        coverage_reason: cov.bucket_reasons.into_iter().next().flatten(),
        covered_sec,
        duration_sec,
        top_apps,
        top_domains,
        can_zoom_directly,
        suggested_zoom_start_ts: zs,
        suggested_zoom_end_ts: ze,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::dict_cache::{DictCache, LazyDictTx};
    use crate::db::migrations::run_migrations;
    use crate::db::time_range::{resolve_time_plan_with_tz, FixedTz};
    use rusqlite::params;

    #[test]
    fn rank_pages_sort_before_limiting_and_preserve_the_tail_total() {
        let rows = (1..=123)
            .map(|id| {
                let key = format!("app-{id:03}");
                (
                    key.clone(),
                    DimAggRow {
                        id,
                        stable_key: key.clone(),
                        key,
                        name: "Browser".into(),
                        sub_label: None,
                        target_group: None,
                        icon_cache: None,
                        up_bytes: u64::from(id),
                        down_bytes: 124 - u64::from(id),
                        conn_count: 1,
                        child_count: 0,
                    },
                )
            })
            .collect();
        for sort in ["total", "up", "down"] {
            let mut ids = Vec::new();
            for offset in [0, 50, 100] {
                let page = build_ranked_dimension_page(
                    &rows,
                    None,
                    None,
                    123 * 124,
                    false,
                    false,
                    true,
                    None,
                    sort,
                    None,
                    offset,
                    50,
                );
                assert_eq!(page.total_count, 123);
                assert_eq!(page.items.len(), if offset == 100 { 23 } else { 50 });
                ids.extend(page.items.iter().map(|row| row.id));
                let remaining = page.other.map_or(0, |other| other.total_bytes);
                assert_eq!(ids.len() as u64 * 124 + remaining, 123 * 124);
            }
            let mut expected = (1..=123).collect::<Vec<u32>>();
            if sort == "up" {
                expected.reverse();
            }
            assert_eq!(ids, expected);
        }
    }

    #[test]
    fn limited_coverage_retains_numeric_deltas_and_quality_flags() {
        let metric = build_metric_delta(75, Some(100), true, false, None);
        assert_eq!(metric.status, "limited");
        assert_eq!(metric.reason.as_deref(), Some("coverage_incomplete"));
        assert_eq!(metric.delta, Some(-25));
        assert_eq!(metric.delta_pct, Some(-25.0));

        let share = build_share_delta(3, 1, 1, 1, true, false, None);
        assert_eq!(share.status, "limited");
        assert_eq!(share.reason.as_deref(), Some("coverage_incomplete"));
        assert_eq!(share.delta_pp, Some(25.0));
        let flat = build_share_delta(1, 1, 2, 2, true, false, None);
        assert_eq!(flat.delta_pp, Some(0.0));
    }

    #[test]
    fn zero_or_unavailable_references_do_not_produce_percentages() {
        for credible in [true, false] {
            let metric = build_metric_delta(5, Some(0), true, credible, None);
            assert_eq!(metric.delta, Some(5));
            assert_eq!(metric.delta_pct, None);
            assert_eq!(metric.status, if credible { "new" } else { "limited" });
            let share = build_share_delta(3, 1, 0, 0, true, credible, None);
            assert_eq!(share.compare_pct, None);
            assert_eq!(share.delta_pp, None);
        }
        assert_eq!(
            build_metric_delta(5, None, true, false, None).delta_pct,
            None
        );
        let suspended = build_share_delta(3, 1, 1, 1, false, false, Some("suspended"));
        assert_eq!(suspended.status, "uncomparable");
        assert_eq!(suspended.delta_pp, None);
    }

    #[test]
    fn union_delta_ranking_zero_baseline_drop_and_other_conservation() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_drop, app_new, app_grow, app_small, dom_id, p_proxy, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a1 = cache
                .get_or_insert_app(&mut tx, "OldHeavy", "OldHeavy", None, None, None)
                .unwrap();
            let a2 = cache
                .get_or_insert_app(&mut tx, "BrandNew", "BrandNew", None, None, None)
                .unwrap();
            let a3 = cache
                .get_or_insert_app(&mut tx, "Grower", "Grower", None, None, None)
                .unwrap();
            let a4 = cache
                .get_or_insert_app(&mut tx, "TailApp", "TailApp", None, None, None)
                .unwrap();
            let dom = cache
                .get_or_insert_domain(&mut tx, "example.org", "example.org", false)
                .unwrap();
            let p = cache
                .get_or_insert_proxy(&mut tx, "Proxy > HK", "HK", "Proxy", 1)
                .unwrap();
            let r = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let c = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a1.id, a2.id, a3.id, a4.id, dom, p, r, c)
        };

        // Fixed 1-hour windows: compare [t0, t1), current [t1, t2)
        let t0 = 1_750_003_200i64; // aligned hour
        let t1 = t0 + 3600;
        let t2 = t1 + 3600;
        let now_ts = t2 + 300;
        let gb2: i64 = 2 * 1024 * 1024 * 1024;

        // Verified full coverage across both windows
        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason) VALUES (?1, ?2, 1, '')",
            params![t0, t2],
        )
        .unwrap();

        // Reference period [t0, t1): OldHeavy = 2 GB, Grower = 100 MB, TailApp = 50 MB
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?6, ?7, ?8, ?9, 1, 0, ?10, 10),
                    (?1, ?4, ?6, ?7, ?8, ?9, 1, 0, 100000000, 5),
                    (?1, ?5, ?6, ?7, ?8, ?9, 1, 0, 50000000, 2)",
            params![t0, app_drop, app_new, app_grow, app_small, dom_id, p_proxy, rule_id, client_id, gb2],
        )
        .unwrap();

        // Current period [t1, t2): BrandNew = 500 MB (zero baseline -> "new"), Grower = 300 MB (+200 MB), TailApp = 60 MB (+10 MB), OldHeavy = 0 (-2 GB!)
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?3, ?6, ?7, ?8, ?9, 1, 0, 500000000, 8),
                    (?1, ?4, ?6, ?7, ?8, ?9, 1, 0, 300000000, 6),
                    (?1, ?5, ?6, ?7, ?8, ?9, 1, 0, 60000000, 3)",
            params![t1, app_drop, app_new, app_grow, app_small, dom_id, p_proxy, rule_id, client_id],
        )
        .unwrap();

        let tz = FixedTz(0);
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Explicit {
                start_ts: t1,
                end_ts: t2,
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

        // Test descending delta with page_size = 2 -> verifies "new" status & "other" delta conservation!
        let req = HistoryOverviewRequest {
            intent: RangeIntent::Explicit {
                start_ts: t1,
                end_ts: t2,
            },
            zoom: None,
            compare: CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            anchor_ts: Some(now_ts),
            filter: HistoryDimensionFilter {
                traffic_scope: Some("proxy".to_string()),
                ..Default::default()
            },
            domain_mode: "root".to_string(),
            proxy_mode: "exit".to_string(),
            page_size: Some(2),
            app_sort: Some("delta_desc".to_string()),
            domain_sort: None,
            proxy_sort: None,
            rule_sort: None,
        };

        let snap = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &req,
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();

        assert_eq!(snap.apps.items.len(), 2);
        assert_eq!(snap.apps.total_count, 4);
        assert!(snap.apps.has_more);
        // #1 grower is BrandNew (+500 MB, status = "new", NO infinite percentage!)
        assert_eq!(snap.apps.items[0].name, "BrandNew");
        assert_eq!(snap.apps.items[0].delta_status, "new");
        assert_eq!(snap.apps.items[0].delta_pct, None);
        assert_eq!(snap.apps.items[0].delta_bytes, Some(500_000_000));
        // #2 is Grower (+200 MB, +200%)
        assert_eq!(snap.apps.items[1].name, "Grower");
        assert_eq!(snap.apps.items[1].delta_bytes, Some(200_000_000));
        assert!((snap.apps.items[1].delta_pct.unwrap() - 200.0).abs() < 1e-6);

        // Conservation: sum(displayed deltas) + other.delta == exact total proxy delta!
        let visible_delta_sum: i64 = snap.apps.items.iter().filter_map(|i| i.delta_bytes).sum();
        let other_delta = snap.apps.other.as_ref().unwrap().delta_bytes.unwrap();
        let total_proxy_delta = snap.compare.as_ref().unwrap().proxy_delta.delta.unwrap();
        assert_eq!(visible_delta_sum + other_delta, total_proxy_delta);

        // Now test ascending delta ("delta_asc" = biggest drop) -> OldHeavy (-2 GB) must be #1!
        let mut req_drop = req.clone();
        req_drop.app_sort = Some("delta_asc".to_string());
        let snap_drop = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &req_drop,
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();
        assert_eq!(snap_drop.apps.items[0].name, "OldHeavy");
        assert_eq!(snap_drop.apps.items[0].total_bytes, 0);
        assert_eq!(
            snap_drop.apps.items[0].compare_total_bytes,
            Some(gb2 as u64)
        );
        assert_eq!(snap_drop.apps.items[0].delta_bytes, Some(-gb2));
    }

    #[test]
    fn proxy_and_direct_scope_matches_section_4_1_reconciliation_example() {
        // Section 4.1 example: Proxy 8 GB, Direct 2 GB, Reject 1 MB
        // Under proxy_and_direct -> active total = 10 GB; under all -> 10 GB + 1 MB, reject separated!
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_id, dom_id, p_proxy, p_direct, p_reject, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a = cache
                .get_or_insert_app(&mut tx, "App", "App", None, None, None)
                .unwrap();
            let d = cache
                .get_or_insert_domain(&mut tx, "example.org", "example.org", false)
                .unwrap();
            let pp = cache
                .get_or_insert_proxy(&mut tx, "HK", "HK", "Proxy", 1)
                .unwrap();
            let pd = cache
                .get_or_insert_proxy(&mut tx, "DIRECT", "DIRECT", "DIRECT", 0)
                .unwrap();
            let pr = cache
                .get_or_insert_proxy(&mut tx, "REJECT", "REJECT", "Ads", 2)
                .unwrap();
            let r = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let c = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a.id, d, pp, pd, pr, r, c)
        };

        let t0 = 1_750_003_200i64;
        let t1 = t0 + 3600;
        let gb: i64 = 1024 * 1024 * 1024;
        let mb: i64 = 1024 * 1024;

        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?7, ?8, 1, 0, ?9, 10),
                    (?1, ?2, ?3, ?5, ?7, ?8, 1, 0, ?10, 5),
                    (?1, ?2, ?3, ?6, ?7, ?8, 1, 0, ?11, 2)",
            params![t0, app_id, dom_id, p_proxy, p_direct, p_reject, rule_id, client_id, 8 * gb, 2 * gb, mb],
        )
        .unwrap();

        let tz = FixedTz(0);
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Explicit {
                start_ts: t0,
                end_ts: t1,
            },
            None,
            &CompareConfig::default(),
            t1 + 60,
            7,
            90,
        )
        .unwrap();

        let req_pd = HistoryOverviewRequest {
            intent: RangeIntent::Explicit {
                start_ts: t0,
                end_ts: t1,
            },
            zoom: None,
            compare: CompareConfig::default(),
            anchor_ts: Some(t1 + 60),
            filter: HistoryDimensionFilter {
                traffic_scope: Some("proxy_and_direct".to_string()),
                ..Default::default()
            },
            domain_mode: "root".to_string(),
            proxy_mode: "exit".to_string(),
            page_size: Some(100),
            app_sort: None,
            domain_sort: None,
            proxy_sort: None,
            rule_sort: None,
        };
        let snap_pd = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &req_pd,
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();
        assert_eq!(snap_pd.totals.active_total_bytes, (10 * gb) as u64);
        assert_eq!(snap_pd.series.1.iter().sum::<u64>(), (10 * gb) as u64);
        assert_eq!(snap_pd.apps.items[0].total_bytes, (10 * gb) as u64);

        let mut req_all = req_pd.clone();
        req_all.filter.traffic_scope = Some("all".to_string());
        let snap_all = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &req_all,
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();
        assert_eq!(snap_all.totals.active_total_bytes, (10 * gb + mb) as u64);
        assert_eq!(snap_all.totals.proxy_down, (8 * gb) as u64);
        assert_eq!(snap_all.totals.direct_down, (2 * gb) as u64);
        assert_eq!(snap_all.totals.reject_down, mb as u64);
        assert_eq!(snap_all.apps.items[0].total_bytes, (10 * gb + mb) as u64);
    }

    #[test]
    fn bucket_inspection_and_unsupported_day_process_filter_error() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_id, dom_id, p_proxy, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a = cache
                .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
                .unwrap();
            let d = cache
                .get_or_insert_domain(&mut tx, "cdn.example.org", "example.org", false)
                .unwrap();
            let p = cache
                .get_or_insert_proxy(&mut tx, "HK", "HK", "Proxy", 1)
                .unwrap();
            let r = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let c = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a.id, d, p, r, c)
        };

        let t0 = 1_750_003_200i64;
        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason) VALUES (?1, ?2, 1, '')",
            params![t0, t0 + 3600],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1000, 9000, 4)",
            params![t0, app_id, dom_id, p_proxy, rule_id, client_id],
        )
        .unwrap();

        // 1. Inspect 5-second bucket -> can_zoom_directly = false, suggested zoom expands to 15s!
        let inspect = inspect_bucket_from_sqlite(
            &mut conn,
            &BucketInspectRequest {
                start_ts: t0,
                end_ts: t0 + 5,
                parent_start_ts: Some(t0 - 60),
                parent_end_ts: Some(t0 + 300),
                filter: HistoryDimensionFilter {
                    traffic_scope: Some("proxy".to_string()),
                    ..Default::default()
                },
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                prefer_live_ring: false,
                anchor_ts: Some(t0 + 300),
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
        )
        .unwrap();
        assert!(!inspect.can_zoom_directly);
        assert_eq!(
            inspect.suggested_zoom_end_ts - inspect.suggested_zoom_start_ts,
            15
        );
        assert_eq!(inspect.conn_count, 4);
        assert_eq!(inspect.top_apps[0].name, "Chrome");
        assert_eq!(inspect.top_domains[0].name, "example.org");

        // 2. Process filter on Day tier must explicitly fail (never silently drop filter!)
        let tz = FixedTz(0);
        let far_now = t0 + 200 * 86400;
        let day_plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Explicit {
                start_ts: t0,
                end_ts: t0 + 86400,
            },
            None,
            &CompareConfig::default(),
            far_now,
            7,
            90,
        )
        .unwrap();
        assert_eq!(day_plan.data_tier, DataTier::Day);
        let err = query_history_overview_with_plan(
            &mut conn,
            &day_plan,
            &HistoryOverviewRequest {
                intent: RangeIntent::Explicit {
                    start_ts: t0,
                    end_ts: t0 + 86400,
                },
                zoom: None,
                compare: CompareConfig::default(),
                anchor_ts: Some(far_now),
                filter: HistoryDimensionFilter {
                    traffic_scope: Some("proxy".to_string()),
                    include_processes: vec![1],
                    ..Default::default()
                },
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                page_size: Some(100),
                app_sort: None,
                domain_sort: None,
                proxy_sort: None,
                rule_sort: None,
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap_err();
        assert_eq!(err, "unsupported_filter_for_tier:process_day");
    }

    #[test]
    fn unaligned_fixed_shift_compare_series_preserves_non_zero_points() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_id, dom_id, p_proxy, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a = cache
                .get_or_insert_app(&mut tx, "Safari", "Safari", None, None, None)
                .unwrap();
            let d = cache
                .get_or_insert_domain(&mut tx, "apple.com", "apple.com", false)
                .unwrap();
            let p = cache
                .get_or_insert_proxy(&mut tx, "HK", "HK", "Proxy", 1)
                .unwrap();
            let r = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let c = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a.id, d, p, r, c)
        };

        // 10h 20m = 37200s -> step_sec = 900s, shift % 900 = 300 != 0!
        let cur_start = 1_750_032_000i64; // aligned to 900s
        let span = 10 * 3600 + 20 * 60;
        let cur_end = cur_start + span;
        let ref_start = cur_start - span;
        let now_ts = cur_end + 600;

        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason) VALUES (?1, ?2, 1, '')",
            params![ref_start, cur_end],
        )
        .unwrap();

        // Insert reference data at 3 minutes inside [ref_start, cur_start)
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?4, ?5, ?6, ?7, ?8, 1, 1000, 4000, 1),
                    (?2, ?4, ?5, ?6, ?7, ?8, 1, 2000, 8000, 2),
                    (?3, ?4, ?5, ?6, ?7, ?8, 1, 500, 1500, 1)",
            params![
                ref_start + 60,
                ref_start + 1800,
                cur_start - 120,
                app_id,
                dom_id,
                p_proxy,
                rule_id,
                client_id
            ],
        )
        .unwrap();

        let tz = FixedTz(0);
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Explicit {
                start_ts: cur_start,
                end_ts: cur_end,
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
        assert_eq!(plan.step_sec, 900);

        let req = HistoryOverviewRequest {
            intent: RangeIntent::Explicit {
                start_ts: cur_start,
                end_ts: cur_end,
            },
            zoom: None,
            compare: CompareConfig {
                mode: "previous_period".to_string(),
                ..Default::default()
            },
            anchor_ts: Some(now_ts),
            filter: HistoryDimensionFilter {
                traffic_scope: Some("proxy".to_string()),
                ..Default::default()
            },
            domain_mode: "root".to_string(),
            proxy_mode: "exit".to_string(),
            page_size: Some(100),
            app_sort: None,
            domain_sort: None,
            proxy_sort: None,
            rule_sort: None,
        };
        let snap = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &req,
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();

        let cmp_series = snap.compare.as_ref().unwrap().series.as_ref().unwrap();
        let down_sum: u64 = cmp_series.down.iter().flatten().sum();
        let up_sum: u64 = cmp_series.up.iter().flatten().sum();
        assert_eq!(down_sum, 13_500);
        assert_eq!(up_sum, 3_500);
    }

    #[test]
    fn compare_credibility_consistent_across_kpi_leaderboard_and_pagination() {
        use crate::db::time_range::{day_start_ts_with_tz, CalendarTz};
        use chrono::{LocalResult, NaiveDate};

        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_id, dom_id, p_proxy, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a = cache
                .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
                .unwrap();
            let d = cache
                .get_or_insert_domain(&mut tx, "example.com", "example.com", false)
                .unwrap();
            let p = cache
                .get_or_insert_proxy(&mut tx, "HK", "HK", "Proxy", 1)
                .unwrap();
            let r = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let c = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a.id, d, p, r, c)
        };

        let tz = FixedTz(8 * 3600);
        let LocalResult::Single((now_ts, _)) = tz.resolve_local_datetime(
            NaiveDate::from_ymd_opt(2025, 3, 31)
                .unwrap()
                .and_hms_opt(14, 0, 0)
                .unwrap(),
        ) else {
            panic!();
        };
        let feb_1 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 2, 1).unwrap()).unwrap();
        let mar_1 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 3, 1).unwrap()).unwrap();
        let mar_29 =
            day_start_ts_with_tz(&tz, NaiveDate::from_ymd_opt(2025, 3, 29).unwrap()).unwrap();

        // Full verified coverage across Feb 1..Mar 29 (entire comparable window!),
        // and paused gap ONLY on Mar 29..Mar 31 (non-comparable tail -> full cur_cov is NOT credible!)
        conn.execute(
            "INSERT INTO coverage_segments (start_ts, end_ts, state, reason)
             VALUES (?1, ?2, 1, ''),
                    (?2, ?3, 2, 'paused')",
            params![feb_1, mar_29, now_ts],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?3, ?4, ?5, ?6, ?7, 1, 0, 1000, 1),
                    (?2, ?3, ?4, ?5, ?6, ?7, 1, 0, 2000, 1)",
            params![feb_1, mar_1, app_id, dom_id, p_proxy, rule_id, client_id],
        )
        .unwrap();

        let intent = RangeIntent::Calendar {
            preset: "this_month".to_string(),
        };
        let compare = CompareConfig {
            mode: "previous_period".to_string(),
            ..Default::default()
        };
        let plan = resolve_time_plan_with_tz(&tz, &intent, None, &compare, now_ts, 7, 90).unwrap();

        let req = HistoryOverviewRequest {
            intent: intent.clone(),
            zoom: None,
            compare: compare.clone(),
            anchor_ts: Some(now_ts),
            filter: HistoryDimensionFilter {
                traffic_scope: Some("proxy".to_string()),
                ..Default::default()
            },
            domain_mode: "root".to_string(),
            proxy_mode: "exit".to_string(),
            page_size: Some(100),
            app_sort: None,
            domain_sort: None,
            proxy_sort: None,
            rule_sort: None,
        };
        let snap = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &req,
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();

        assert!(!snap.coverage.credible_for_compare);
        assert_eq!(
            snap.compare.as_ref().unwrap().proxy_delta.status,
            "comparable"
        );
        assert_eq!(snap.apps.items[0].delta_status, "comparable");
        assert!(snap.apps.items[0].delta_pct.is_some());

        let page = query_history_dimension_page_with_plan(
            &mut conn,
            &plan,
            &HistoryDimensionPageRequest {
                intent,
                zoom: None,
                compare,
                anchor_ts: Some(now_ts),
                filter: req.filter,
                dimension: "app".to_string(),
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                sort: "total".to_string(),
                search: None,
                offset: 0,
                limit: 100,
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
        )
        .unwrap();
        assert_eq!(page.items[0].delta_status, "comparable");
        assert!(page.items[0].delta_pct.is_some());
    }

    #[test]
    fn archived_domains_and_process_filters_keep_their_precision() {
        use crate::db::query::query_app_processes;
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let now = chrono::Utc::now().timestamp();
        let ts = now - now % 3600 - 3600;
        conn.execute_batch(&format!(
            "INSERT INTO dim_apps (id, app_key, display_name) VALUES (1,'org.test','Browser');
             INSERT INTO dim_processes VALUES (1,1,'worker'),(2,1,'helper');
             INSERT INTO dim_domains VALUES (1,'example.com',1,0),(2,'api.example.com',1,0);
             INSERT INTO dim_proxies VALUES (1,'Group > Node','Node','Group',1);
             INSERT INTO dim_rules VALUES (1,'MATCH','MATCH','');
             INSERT INTO stats_minute VALUES ({ts},1,2,1,1,1,1,100,0,2);
             INSERT INTO stats_process_minute VALUES ({ts},1,1,2,1,1,1,1,60,0,1),({ts},1,2,2,1,1,1,1,40,0,1);"
        )).unwrap();
        crate::db::rollup::run_periodic_rollup_and_gc(&mut conn, now, 7, 90, &Default::default())
            .unwrap();
        let mut req: HistoryOverviewRequest = serde_json::from_value(serde_json::json!({
            "intent": {"kind":"rolling", "preset":"24h"},
            "filter": {"includeDomains":["api.example.com"], "trafficScope":"proxy"}
        }))
        .unwrap();
        let query = |conn: &mut Connection, req: &HistoryOverviewRequest| {
            let plan =
                resolve_time_plan_with_tz(&FixedTz(0), &req.intent, None, &req.compare, now, 7, 90)
                    .unwrap();
            query_history_overview_with_plan(conn, &plan, req, &Default::default(), 0, 7, 90, false)
        };
        assert_eq!(
            query(&mut conn, &req).unwrap().totals.active_total_bytes,
            100
        );
        req.compare = CompareConfig {
            mode: "custom".into(),
            custom_start_ts: Some(now - 15 * 86400),
            ..Default::default()
        };
        let snap = query(&mut conn, &req).unwrap();
        assert_eq!(snap.totals.active_total_bytes, 100);
        let err = "unsupported_filter_for_tier:subdomain_archived";
        assert_eq!(
            snap.compare.unwrap().meta.suspend_reason.as_deref(),
            Some(err)
        );
        req.compare = Default::default();
        req.intent = RangeIntent::Rolling {
            preset: "30d".into(),
        };
        assert_eq!(query(&mut conn, &req).unwrap_err(), err);
        req.filter.exclude_domains = std::mem::take(&mut req.filter.include_domains);
        assert_eq!(query(&mut conn, &req).unwrap_err(), err);
        req.filter.exclude_domains.clear();
        req.filter.include_domains = vec!["example.com".into()];
        assert_eq!(
            query(&mut conn, &req).unwrap().totals.active_total_bytes,
            100
        );

        req.filter.include_domains.clear();
        req.filter.include_processes = vec![1];
        for protocol in [Some("tcp".into()), None] {
            req.filter.protocol = protocol;
            let snap = query(&mut conn, &req).unwrap();
            assert_eq!(snap.apps.items[0].child_count, 1);
            let children = query_app_processes(
                &mut conn,
                &req.filter.to_traffic_filter(ts, ts + 60),
                1,
                7,
                90,
            )
            .unwrap();
            assert_eq!(children.len(), 1);
            assert_eq!(children[0].total_bytes, 60);
            assert_eq!(snap.totals.active_total_bytes, children[0].total_bytes);
        }
        req.filter.include_processes.clear();
        req.filter.exclude_processes = vec![1];
        assert_eq!(
            query(&mut conn, &req).unwrap().totals.active_total_bytes,
            40
        );
    }

    #[test]
    fn compare_tier_filter_failure_is_isolated_from_current_period() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_id, proc_id, dom_id, p_proxy, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a = cache
                .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
                .unwrap();
            let pr = cache
                .get_or_insert_process(&mut tx, a.id, "Chrome Helper")
                .unwrap();
            let d = cache
                .get_or_insert_domain(&mut tx, "example.com", "example.com", false)
                .unwrap();
            let p = cache
                .get_or_insert_proxy(&mut tx, "HK", "HK", "Proxy", 1)
                .unwrap();
            let r = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let c = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a.id, pr, d, p, r, c)
        };

        let now_ts = 1_750_032_000i64;
        let cur_start = now_ts - 2 * 86400; // within 7d -> native Minute tier
        let cur_end = now_ts - 3600;
        let old_compare_start = now_ts - 120 * 86400; // > 90d -> Day tier

        conn.execute(
            "INSERT INTO stats_process_minute
             (bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1000, 9000, 3)",
            params![cur_start + 60, app_id, proc_id, dom_id, p_proxy, rule_id, client_id],
        )
        .unwrap();

        let tz = FixedTz(0);
        let intent = RangeIntent::Explicit {
            start_ts: cur_start,
            end_ts: cur_end,
        };
        let compare = CompareConfig {
            mode: "custom".to_string(),
            custom_start_ts: Some(old_compare_start),
            ..Default::default()
        };
        let plan = resolve_time_plan_with_tz(&tz, &intent, None, &compare, now_ts, 7, 90).unwrap();
        assert_eq!(plan.native_data_tier, DataTier::Minute);
        assert_eq!(plan.compare.as_ref().unwrap().common_tier, DataTier::Day);

        let filter = HistoryDimensionFilter {
            traffic_scope: Some("proxy".to_string()),
            include_processes: vec![proc_id],
            ..Default::default()
        };
        let snap = query_history_overview_with_plan(
            &mut conn,
            &plan,
            &HistoryOverviewRequest {
                intent: intent.clone(),
                zoom: None,
                compare: compare.clone(),
                anchor_ts: Some(now_ts),
                filter: filter.clone(),
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                page_size: Some(100),
                app_sort: None,
                domain_sort: None,
                proxy_sort: None,
                rule_sort: None,
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
            false,
        )
        .unwrap();

        // Current period must succeed on its native Minute tier!
        assert_eq!(snap.range.data_tier, "minute");
        assert_eq!(snap.totals.active_total_bytes, 10_000);
        assert_eq!(snap.apps.items.len(), 1);
        assert_eq!(snap.apps.items[0].delta_status, "uncomparable");
        let cmp = snap.compare.as_ref().unwrap();
        assert!(!cmp.meta.comparable);
        assert_eq!(
            cmp.meta.suspend_reason.as_deref(),
            Some("unsupported_filter_for_tier:process_day")
        );

        // Dimension page must also isolate compare failure and return current period items
        let page = query_history_dimension_page_with_plan(
            &mut conn,
            &plan,
            &HistoryDimensionPageRequest {
                intent,
                zoom: None,
                compare,
                anchor_ts: Some(now_ts),
                filter,
                dimension: "app".to_string(),
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                sort: "total".to_string(),
                search: None,
                offset: 0,
                limit: 100,
            },
            &LiveCoverageSnapshot::default(),
            0,
            7,
            90,
        )
        .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].total_bytes, 10_000);
        assert_eq!(page.items[0].delta_status, "uncomparable");
    }

    #[test]
    fn short_zoom_ring_dimension_page_matches_ring_overview() {
        use crate::collector::second_ring::{SecondDelta, SecondMeta};
        use std::sync::Arc;

        let mut ring = SecondRingBuffer::default();
        let t0 = 1_750_000_000i64;
        let make_meta = |id: u32, dom: &str| {
            Arc::new(SecondMeta {
                app_id: 1,
                app_key: "Chrome".to_string(),
                app_name: "Chrome".to_string(),
                process_id: 1,
                process_name: "Chrome".to_string(),
                domain_id: id,
                domain: dom.to_string(),
                root_domain: dom.to_string(),
                is_ip: false,
                proxy_id: 1,
                exit_node: "HK".to_string(),
                entry_group: "Proxy".to_string(),
                chain_full: "Proxy > HK".to_string(),
                proxy_type: 1,
                rule_id: 1,
                rule_full: "MATCH".to_string(),
                rule_type: "MATCH".to_string(),
                protocol: 1,
            })
        };
        for s in 0..30i64 {
            ring.push_frame(
                t0 + s,
                vec![
                    SecondDelta {
                        meta: make_meta(1, "alpha.com"),
                        up_bytes: 10,
                        down_bytes: 90,
                        conn_count: 1,
                    },
                    SecondDelta {
                        meta: make_meta(2, "github.com"),
                        up_bytes: 5,
                        down_bytes: 45,
                        conn_count: 1,
                    },
                    SecondDelta {
                        meta: make_meta(3, "zeta.org"),
                        up_bytes: 2,
                        down_bytes: 8,
                        conn_count: 1,
                    },
                ],
            );
        }

        let tz = FixedTz(0);
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Rolling {
                preset: "5m".to_string(),
            },
            Some(ExplicitRange {
                start_ts: t0 + 5,
                end_ts: t0 + 25,
            }),
            &CompareConfig::default(),
            t0 + 29,
            7,
            90,
        )
        .unwrap();

        let page = history_dimension_page_from_ring(
            &ring,
            &FxHashMap::default(),
            &plan,
            &HistoryDimensionPageRequest {
                intent: RangeIntent::Rolling {
                    preset: "5m".to_string(),
                },
                zoom: Some(ExplicitRange {
                    start_ts: t0 + 5,
                    end_ts: t0 + 25,
                }),
                compare: CompareConfig::default(),
                anchor_ts: Some(t0 + 29),
                filter: HistoryDimensionFilter {
                    traffic_scope: Some("proxy".to_string()),
                    ..Default::default()
                },
                dimension: "domain".to_string(),
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                sort: "total".to_string(),
                search: Some("github".to_string()),
                offset: 0,
                limit: 100,
            },
        )
        .unwrap();
        assert_eq!(page.total_count, 1);
        assert_eq!(page.items[0].name, "github.com");
        let point = inspect_bucket_from_ring(
            &ring,
            &Default::default(),
            &BucketInspectRequest {
                start_ts: t0,
                end_ts: t0 + 1,
                parent_start_ts: None,
                parent_end_ts: None,
                filter: HistoryDimensionFilter::default(),
                domain_mode: "root".into(),
                proxy_mode: "exit".into(),
                prefer_live_ring: true,
                anchor_ts: None,
            },
        );
        assert_eq!((point.total_bytes, point.conn_count), (160, 3));
        // Exact 20 seconds [t0+5..=t0+24] * 50 bytes/s = 1000 bytes!
        assert_eq!(page.items[0].total_bytes, 1000);

        // Sort by upload descending in ring path: alpha (10/s) > github (5/s) > zeta (2/s)
        let up_page = history_dimension_page_from_ring(
            &ring,
            &FxHashMap::default(),
            &plan,
            &HistoryDimensionPageRequest {
                intent: RangeIntent::Rolling {
                    preset: "5m".to_string(),
                },
                zoom: Some(ExplicitRange {
                    start_ts: t0 + 5,
                    end_ts: t0 + 25,
                }),
                compare: CompareConfig::default(),
                anchor_ts: Some(t0 + 29),
                filter: HistoryDimensionFilter {
                    traffic_scope: Some("proxy".to_string()),
                    ..Default::default()
                },
                dimension: "domain".to_string(),
                domain_mode: "root".to_string(),
                proxy_mode: "exit".to_string(),
                sort: "up".to_string(),
                search: None,
                offset: 0,
                limit: 100,
            },
        )
        .unwrap();
        assert_eq!(up_page.items[0].name, "alpha.com");
        assert_eq!(up_page.items[1].name, "github.com");
        assert_eq!(up_page.items[2].name, "zeta.org");
    }

    #[test]
    fn history_dimension_page_sorts_by_upload_download_and_filters_protocol() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_up, app_down, dom_id, proxy_id, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let a1 = cache
                .get_or_insert_app(&mut tx, "Uploader", "Uploader", None, None, None)
                .unwrap();
            let a2 = cache
                .get_or_insert_app(&mut tx, "Downloader", "Downloader", None, None, None)
                .unwrap();
            let dom = cache
                .get_or_insert_domain(&mut tx, "example.com", "example.com", false)
                .unwrap();
            let proxy = cache
                .get_or_insert_proxy(&mut tx, "Proxy > HK-01", "HK-01", "Proxy", 1)
                .unwrap();
            let rule = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let client = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (a1.id, a2.id, dom, proxy, rule, client)
        };

        let t0 = 1_750_003_200i64;
        let t1 = t0 + 3600;
        // Uploader: TCP up=900, down=100 (total=1000)
        // Downloader: UDP up=50, down=1500 (total=1550)
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?4, ?5, ?6, ?7, 1, 900, 100, 2),
                    (?1, ?3, ?4, ?5, ?6, ?7, 2, 50, 1500, 3)",
            params![t0, app_up, app_down, dom_id, proxy_id, rule_id, client_id],
        )
        .unwrap();

        let tz = FixedTz(0);
        let plan = resolve_time_plan_with_tz(
            &tz,
            &RangeIntent::Explicit {
                start_ts: t0,
                end_ts: t1,
            },
            None,
            &CompareConfig::default(),
            t1 + 60,
            7,
            90,
        )
        .unwrap();

        let base_req = |sort: &str, proto: Option<&str>| HistoryDimensionPageRequest {
            intent: RangeIntent::Explicit {
                start_ts: t0,
                end_ts: t1,
            },
            zoom: None,
            compare: CompareConfig::default(),
            anchor_ts: Some(t1 + 60),
            filter: HistoryDimensionFilter {
                traffic_scope: Some("proxy".to_string()),
                protocol: proto.map(str::to_string),
                ..Default::default()
            },
            dimension: "app".to_string(),
            domain_mode: "root".to_string(),
            proxy_mode: "exit".to_string(),
            sort: sort.to_string(),
            search: None,
            offset: 0,
            limit: 100,
        };

        let live_cov = LiveCoverageSnapshot::default();
        let by_up = query_history_dimension_page_with_plan(
            &mut conn,
            &plan,
            &base_req("up", None),
            &live_cov,
            0,
            7,
            90,
        )
        .unwrap();
        assert_eq!(by_up.items[0].name, "Uploader");
        assert_eq!(by_up.items[1].name, "Downloader");

        let by_down = query_history_dimension_page_with_plan(
            &mut conn,
            &plan,
            &base_req("down", None),
            &live_cov,
            0,
            7,
            90,
        )
        .unwrap();
        assert_eq!(by_down.items[0].name, "Downloader");
        assert_eq!(by_down.items[1].name, "Uploader");

        let tcp_only = query_history_dimension_page_with_plan(
            &mut conn,
            &plan,
            &base_req("total", Some("tcp")),
            &live_cov,
            0,
            7,
            90,
        )
        .unwrap();
        assert_eq!(tcp_only.total_count, 1);
        assert_eq!(tcp_only.items[0].name, "Uploader");
    }
}
