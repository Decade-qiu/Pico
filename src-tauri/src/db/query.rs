use crate::db::rollup::local_day_bounds;
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, TransactionBehavior};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrafficScope {
    All,
    Proxy,
    Direct,
    /// Explicit "Proxy + Direct" union excluding REJECT (used by Phase 2B billing drill-in)
    ProxyAndDirect,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RankSorts {
    pub app: Option<String>,
    pub domain: Option<String>,
    pub proxy: Option<String>,
    pub rule: Option<String>,
}

// Only fixed SQL fragments are used for the user-selected ordering.
fn rank_order(sort: Option<&str>) -> &'static str {
    match sort {
        Some("up") => "up_b DESC, (up_b + dn_b) DESC",
        Some("down") => "dn_b DESC, (up_b + dn_b) DESC",
        _ => "(up_b + dn_b) DESC",
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficFilter {
    #[serde(default)]
    pub sorts: RankSorts,
    pub start_ts: i64,
    pub end_ts: i64,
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

impl TrafficFilter {
    pub fn protocol_code(&self) -> Option<u8> {
        match self.protocol.as_deref().map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("tcp") => Some(1),
            Some(s) if s.eq_ignore_ascii_case("udp") => Some(2),
            _ => None,
        }
    }

    pub fn has_protocol_filter(&self) -> bool {
        self.protocol_code().is_some()
    }

    pub fn has_process_filter(&self) -> bool {
        !self.include_processes.is_empty() || !self.exclude_processes.is_empty()
    }

    pub fn has_non_app_dim_filter(&self) -> bool {
        self.has_process_filter()
            || self.has_protocol_filter()
            || !self.include_domains.is_empty()
            || !self.exclude_domains.is_empty()
            || !self.include_exit_nodes.is_empty()
            || !self.exclude_exit_nodes.is_empty()
            || !self.include_entry_groups.is_empty()
            || !self.include_rules.is_empty()
    }

    pub fn effective_scope(&self) -> TrafficScope {
        match self.traffic_scope.as_deref() {
            Some("all") => TrafficScope::All,
            Some("direct") => TrafficScope::Direct,
            Some("proxy") => TrafficScope::Proxy,
            Some("proxy_and_direct") => TrafficScope::ProxyAndDirect,
            _ => {
                if self.only_proxy {
                    TrafficScope::Proxy
                } else {
                    TrafficScope::All
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankItem {
    pub id: u32,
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SamplingSegment {
    pub start_ts: i64,
    pub end_ts: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewSnapshot {
    pub proxy_up: u64,
    pub proxy_down: u64,
    pub direct_up: u64,
    pub direct_down: u64,
    pub total_conns: u64,
    pub bucket_sec: i64,
    pub earliest_ts: Option<i64>,
    pub series: (Vec<i64>, Vec<u64>, Vec<u64>),
    pub top_apps: Vec<RankItem>,
    pub top_domains: Vec<RankItem>,
    pub top_proxies: Vec<RankItem>,
    pub top_rules: Vec<RankItem>,
    pub coverage: Vec<SamplingSegment>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueryTier {
    Minute,
    Hour,
    Day,
}

fn select_tier_and_step(
    start_ts: i64,
    end_ts: i64,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> (QueryTier, i64) {
    let span_sec = (end_ts - start_ts).max(60);
    let min_days = i64::from(retention_minute_days.max(1));
    let hr_days = i64::from(retention_hour_days.max(7));
    let min_retention_cutoff = now_ts - min_days * 86400;
    let hr_retention_cutoff = now_ts - hr_days * 86400;

    // 300s clock-skew grace window prevents exact-preset queries (e.g. "7d" with 7d retention)
    // from falling back unnecessarily due to sub-second timer drift.
    let tier = if span_sec <= min_days.min(7) * 86400 && start_ts + 300 >= min_retention_cutoff {
        QueryTier::Minute
    } else if span_sec <= hr_days.min(90) * 86400 && start_ts + 300 >= hr_retention_cutoff {
        QueryTier::Hour
    } else {
        QueryTier::Day
    };

    let step_sec = match tier {
        QueryTier::Minute => {
            if span_sec <= 2 * 3600 {
                60
            } else if span_sec <= 6 * 3600 {
                300
            } else if span_sec <= 24 * 3600 {
                900
            } else {
                3600
            }
        }
        QueryTier::Hour => {
            if span_sec <= 7 * 86400 {
                3600
            } else {
                21600
            }
        }
        QueryTier::Day => 86400,
    };

    (tier, step_sec)
}

pub(crate) fn read_meta_i64(conn: &Connection, key: &str) -> i64 {
    conn.query_row("SELECT value FROM meta_kv WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.parse::<i64>().ok())
    .unwrap_or(0)
}

fn floor_minute(ts: i64) -> i64 {
    ts - ts.rem_euclid(60)
}

fn floor_hour(ts: i64) -> i64 {
    ts - ts.rem_euclid(3600)
}

pub(crate) struct FactSource {
    pub(crate) sql: String,
    /// Inclusive lower bound aligned down to the coarsest bucket covering `start_ts`.
    pub(crate) effective_start_ts: i64,
    /// Exclusive upper bound (`bucket_ts < effective_end_ts`).
    pub(crate) effective_end_ts: i64,
}

/// Build the FROM table/subquery expression that stitches rolled-up historical tiers
/// with real-time unrolled tail buckets (zero overlap, zero blind-spot gap,
/// start aligned down to bucket floor and strict `< effective_end_ts` upper bound).
pub(crate) fn build_fact_source(
    tier: QueryTier,
    start_ts: i64,
    end_ts: i64,
    last_hourly_rollup_ts: i64,
    last_daily_rollup_ts: i64,
    use_process_table: bool,
) -> FactSource {
    let query_end = end_ts.max(start_ts + 1);
    let min_start = floor_minute(start_ts);
    let hour_start = floor_hour(start_ts);
    let (day_start, _) = local_day_bounds(start_ts);

    if use_process_table {
        const PCOLS: &str = "bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count";
        return match tier {
            QueryTier::Minute => FactSource {
                sql: "stats_process_minute f".to_string(),
                effective_start_ts: min_start,
                effective_end_ts: query_end,
            },
            QueryTier::Hour | QueryTier::Day => {
                if last_hourly_rollup_ts <= 0 || start_ts >= last_hourly_rollup_ts {
                    FactSource {
                        sql: "stats_process_minute f".to_string(),
                        effective_start_ts: min_start,
                        effective_end_ts: query_end,
                    }
                } else if query_end <= last_hourly_rollup_ts {
                    FactSource {
                        sql: "stats_process_hour f".to_string(),
                        effective_start_ts: hour_start,
                        effective_end_ts: query_end,
                    }
                } else {
                    FactSource {
                        sql: format!(
                            "(
                               SELECT {PCOLS} FROM stats_process_hour
                               WHERE bucket_ts >= {hour_start} AND bucket_ts < {last_hourly_rollup_ts}
                               UNION ALL
                               SELECT {PCOLS} FROM stats_process_minute
                               WHERE bucket_ts >= {last_hourly_rollup_ts} AND bucket_ts < {query_end}
                             ) f"
                        ),
                        effective_start_ts: hour_start,
                        effective_end_ts: query_end,
                    }
                }
            }
        };
    }

    const COLS: &str = "bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count";

    match tier {
        QueryTier::Minute => FactSource {
            sql: "stats_minute f".to_string(),
            effective_start_ts: min_start,
            effective_end_ts: query_end,
        },
        QueryTier::Hour => {
            if last_hourly_rollup_ts <= 0 || start_ts >= last_hourly_rollup_ts {
                FactSource {
                    sql: "stats_minute f".to_string(),
                    effective_start_ts: min_start,
                    effective_end_ts: query_end,
                }
            } else if query_end <= last_hourly_rollup_ts {
                FactSource {
                    sql: "stats_hour f".to_string(),
                    effective_start_ts: hour_start,
                    effective_end_ts: query_end,
                }
            } else {
                FactSource {
                    sql: format!(
                        "(
                           SELECT {COLS} FROM stats_hour
                           WHERE bucket_ts >= {hour_start} AND bucket_ts < {last_hourly_rollup_ts}
                           UNION ALL
                           SELECT {COLS} FROM stats_minute
                           WHERE bucket_ts >= {last_hourly_rollup_ts} AND bucket_ts < {query_end}
                         ) f"
                    ),
                    effective_start_ts: hour_start,
                    effective_end_ts: query_end,
                }
            }
        }
        QueryTier::Day => {
            let mut branches = Vec::new();
            let mut lowest_start: Option<i64> = None;

            if last_daily_rollup_ts > 0 && start_ts < last_daily_rollup_ts {
                let branch_end = query_end.min(last_daily_rollup_ts);
                if day_start < branch_end {
                    branches.push(format!(
                        "SELECT {COLS} FROM stats_day
                         WHERE bucket_ts >= {day_start} AND bucket_ts < {branch_end}"
                    ));
                    lowest_start = Some(day_start);
                }
            }

            if last_hourly_rollup_ts > last_daily_rollup_ts && query_end > last_daily_rollup_ts {
                let branch_start = if start_ts < last_daily_rollup_ts {
                    last_daily_rollup_ts
                } else {
                    hour_start.max(last_daily_rollup_ts)
                };
                let branch_end = query_end.min(last_hourly_rollup_ts);
                if branch_start < branch_end {
                    branches.push(format!(
                        "SELECT {COLS} FROM stats_hour
                         WHERE bucket_ts >= {branch_start} AND bucket_ts < {branch_end}"
                    ));
                    lowest_start = Some(lowest_start.map_or(branch_start, |c| c.min(branch_start)));
                }
            }

            let min_floor = last_daily_rollup_ts.max(last_hourly_rollup_ts);
            if query_end > min_floor {
                let branch_start = if start_ts < min_floor {
                    min_floor
                } else {
                    min_start.max(min_floor)
                };
                if branch_start < query_end {
                    branches.push(format!(
                        "SELECT {COLS} FROM stats_minute
                         WHERE bucket_ts >= {branch_start} AND bucket_ts < {query_end}"
                    ));
                    lowest_start = Some(lowest_start.map_or(branch_start, |c| c.min(branch_start)));
                }
            }

            if branches.is_empty() {
                FactSource {
                    sql: "stats_day f".to_string(),
                    effective_start_ts: day_start,
                    effective_end_ts: query_end,
                }
            } else {
                FactSource {
                    sql: format!("({}) f", branches.join("\nUNION ALL\n")),
                    effective_start_ts: lowest_start.unwrap_or(day_start),
                    effective_end_ts: query_end,
                }
            }
        }
    }
}

pub(crate) fn build_app_proc_source(
    tier: QueryTier,
    start_ts: i64,
    end_ts: i64,
    last_hourly_rollup_ts: i64,
    app_id: Option<u32>,
    alias: &str,
    cols: &str,
) -> FactSource {
    let query_end = end_ts.max(start_ts + 1);
    let min_start = floor_minute(start_ts);
    let hour_start = floor_hour(start_ts);
    let app_clause = app_id.map_or_else(String::new, |id| format!(" AND app_id = {id}"));

    match tier {
        QueryTier::Minute => FactSource {
            sql: format!("stats_app_process_minute {alias}"),
            effective_start_ts: min_start,
            effective_end_ts: query_end,
        },
        QueryTier::Hour | QueryTier::Day => {
            if last_hourly_rollup_ts <= 0 || start_ts >= last_hourly_rollup_ts {
                FactSource {
                    sql: format!("stats_app_process_minute {alias}"),
                    effective_start_ts: min_start,
                    effective_end_ts: query_end,
                }
            } else if query_end <= last_hourly_rollup_ts {
                FactSource {
                    sql: format!("stats_app_process_hour {alias}"),
                    effective_start_ts: hour_start,
                    effective_end_ts: query_end,
                }
            } else {
                FactSource {
                    sql: format!(
                        "(
                           SELECT {cols} FROM stats_app_process_hour
                           WHERE bucket_ts >= {hour_start} AND bucket_ts < {last_hourly_rollup_ts}{app_clause}
                           UNION ALL
                           SELECT {cols} FROM stats_app_process_minute
                           WHERE bucket_ts >= {last_hourly_rollup_ts} AND bucket_ts < {query_end}{app_clause}
                         ) {alias}"
                    ),
                    effective_start_ts: hour_start,
                    effective_end_ts: query_end,
                }
            }
        }
    }
}

fn push_in_u32(
    clauses: &mut Vec<String>,
    params: &mut Vec<SqlValue>,
    col: &str,
    vals: &[u32],
    not: bool,
) {
    if vals.is_empty() {
        return;
    }
    let placeholders: Vec<&str> = vals.iter().map(|_| "?").collect();
    for &v in vals {
        params.push(SqlValue::Integer(i64::from(v)));
    }
    let op = if not { "NOT IN" } else { "IN" };
    clauses.push(format!("{col} {op} ({})", placeholders.join(",")));
}

fn push_in_str(
    clauses: &mut Vec<String>,
    params: &mut Vec<SqlValue>,
    col: &str,
    vals: &[String],
    not: bool,
) {
    if vals.is_empty() {
        return;
    }
    let placeholders: Vec<&str> = vals.iter().map(|_| "?").collect();
    for v in vals {
        params.push(SqlValue::Text(v.clone()));
    }
    let op = if not { "NOT IN" } else { "IN" };
    clauses.push(format!("{col} {op} ({})", placeholders.join(",")));
}

pub(crate) fn build_where(
    filter: &TrafficFilter,
    effective_start_ts: i64,
    effective_end_ts: i64,
    respect_scope: bool,
) -> (String, Vec<SqlValue>) {
    let mut clauses = vec![
        "f.bucket_ts >= ?".to_string(),
        "f.bucket_ts < ?".to_string(),
    ];
    let mut params = vec![
        SqlValue::Integer(effective_start_ts),
        SqlValue::Integer(effective_end_ts),
    ];

    if respect_scope {
        match filter.effective_scope() {
            TrafficScope::Proxy => clauses.push("p.proxy_type = 1".to_string()),
            TrafficScope::Direct => clauses.push("p.proxy_type = 0".to_string()),
            TrafficScope::ProxyAndDirect => clauses.push("p.proxy_type IN (0, 1)".to_string()),
            TrafficScope::All => {}
        }
    }

    if let Some(proto) = filter.protocol_code() {
        clauses.push("f.protocol = ?".to_string());
        params.push(SqlValue::Integer(i64::from(proto)));
    }

    push_in_u32(
        &mut clauses,
        &mut params,
        "f.app_id",
        &filter.include_apps,
        false,
    );
    push_in_u32(
        &mut clauses,
        &mut params,
        "f.app_id",
        &filter.exclude_apps,
        true,
    );
    push_in_u32(
        &mut clauses,
        &mut params,
        "f.process_id",
        &filter.include_processes,
        false,
    );
    push_in_u32(
        &mut clauses,
        &mut params,
        "f.process_id",
        &filter.exclude_processes,
        true,
    );
    push_in_str(
        &mut clauses,
        &mut params,
        "p.exit_node",
        &filter.include_exit_nodes,
        false,
    );
    push_in_str(
        &mut clauses,
        &mut params,
        "p.exit_node",
        &filter.exclude_exit_nodes,
        true,
    );
    push_in_str(
        &mut clauses,
        &mut params,
        "p.entry_group",
        &filter.include_entry_groups,
        false,
    );
    push_in_u32(
        &mut clauses,
        &mut params,
        "f.rule_id",
        &filter.include_rules,
        false,
    );

    if !filter.include_domains.is_empty() {
        let ph: Vec<&str> = filter.include_domains.iter().map(|_| "?").collect();
        let list = ph.join(",");
        clauses.push(format!("(d.domain IN ({list}) OR dr.domain IN ({list}))"));
        for v in &filter.include_domains {
            params.push(SqlValue::Text(v.clone()));
        }
        for v in &filter.include_domains {
            params.push(SqlValue::Text(v.clone()));
        }
    }

    if !filter.exclude_domains.is_empty() {
        let ph: Vec<&str> = filter.exclude_domains.iter().map(|_| "?").collect();
        let list = ph.join(",");
        clauses.push(format!(
            "(d.domain NOT IN ({list}) AND dr.domain NOT IN ({list}))"
        ));
        for v in &filter.exclude_domains {
            params.push(SqlValue::Text(v.clone()));
        }
        for v in &filter.exclude_domains {
            params.push(SqlValue::Text(v.clone()));
        }
    }

    (clauses.join(" AND "), params)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStats {
    pub db_bytes: u64,
    pub db_main_bytes: u64,
    pub db_wal_bytes: u64,
    pub icons_bytes: u64,
    pub icons_count: u64,
    pub minute_rows: u64,
    pub hour_rows: u64,
    pub day_rows: u64,
    pub process_rows: u64,
    pub app_count: u64,
    pub process_count: u64,
    pub domain_count: u64,
    pub proxy_count: u64,
    pub rule_count: u64,
    pub earliest_ts: Option<i64>,
}

fn file_len_or_zero(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn table_count(conn: &Connection, table: &str) -> u64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    conn.query_row(&sql, [], |r| r.get::<_, i64>(0))
        .map(|n| n.max(0) as u64)
        .unwrap_or(0)
}

pub fn query_storage_stats(
    conn: &Connection,
    db_path: &Path,
    icons_dir: &Path,
) -> Result<StorageStats, String> {
    let db_str = db_path.to_string_lossy();
    let db_main_bytes = file_len_or_zero(db_path);
    let db_wal_bytes = file_len_or_zero(Path::new(&format!("{db_str}-wal")))
        + file_len_or_zero(Path::new(&format!("{db_str}-shm")));
    let db_bytes = db_main_bytes + db_wal_bytes;

    let mut icons_bytes = 0u64;
    let mut icons_count = 0u64;
    if let Ok(entries) = fs::read_dir(icons_dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    icons_bytes += meta.len();
                    icons_count += 1;
                }
            }
        }
    }

    let minute_rows = table_count(conn, "stats_minute");
    let hour_rows = table_count(conn, "stats_hour");
    let day_rows = table_count(conn, "stats_day");
    let process_rows =
        table_count(conn, "stats_app_process_minute") + table_count(conn, "stats_app_process_hour");
    let app_count = table_count(conn, "dim_apps");
    let process_count = table_count(conn, "dim_processes");
    let domain_count = table_count(conn, "dim_domains");
    let proxy_count = table_count(conn, "dim_proxies");
    let rule_count = table_count(conn, "dim_rules");

    let earliest_ts = ["stats_day", "stats_hour", "stats_minute"]
        .into_iter()
        .filter_map(|t| {
            let sql = format!("SELECT MIN(bucket_ts) FROM {t}");
            conn.query_row(&sql, [], |r| r.get::<_, Option<i64>>(0))
                .ok()
                .flatten()
        })
        .min();

    Ok(StorageStats {
        db_bytes,
        db_main_bytes,
        db_wal_bytes,
        icons_bytes,
        icons_count,
        minute_rows,
        hour_rows,
        day_rows,
        process_rows,
        app_count,
        process_count,
        domain_count,
        proxy_count,
        rule_count,
        earliest_ts,
    })
}

/// Query child subdomains belonging to a specific root domain under the active TrafficFilter.
pub fn query_domain_children(
    conn: &mut Connection,
    filter: &TrafficFilter,
    root_domain: &str,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<Vec<RankItem>, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    let now_ts = chrono::Utc::now().timestamp();
    let last_hourly_rollup_ts = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let last_daily_rollup_ts = read_meta_i64(&tx, "last_daily_rollup_ts");
    let (tier, _) = select_tier_and_step(
        filter.start_ts,
        filter.end_ts,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    if tier == QueryTier::Day && filter.has_process_filter() {
        return Err("unsupported_filter_for_tier:process_day".to_string());
    }
    let fact_source = build_fact_source(
        tier,
        filter.start_ts,
        filter.end_ts,
        last_hourly_rollup_ts,
        last_daily_rollup_ts,
        filter.has_process_filter(),
    );
    let (where_filtered, mut params_filtered) = build_where(
        filter,
        fact_source.effective_start_ts,
        fact_source.effective_end_ts,
        true,
    );
    params_filtered.push(SqlValue::Text(root_domain.to_string()));

    let domain_order = rank_order(filter.sorts.domain.as_deref());
    let sql = format!(
        "SELECT d.id, d.domain,
                SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
         FROM {}
         JOIN dim_proxies p ON f.proxy_id = p.id
         JOIN dim_domains d ON f.domain_id = d.id
         JOIN dim_domains dr ON d.root_id = dr.id
         WHERE {where_filtered} AND dr.domain = ?
         GROUP BY d.id
         ORDER BY {domain_order}, d.domain ASC
         LIMIT 1000",
        fact_source.sql
    );

    let mut raw: Vec<(u32, String, u64, u64, u64)> = Vec::new();
    {
        let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered), |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                    r.get::<_, i64>(4)? as u64,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            raw.push(row);
        }
    }
    drop(tx);

    let total_sum: u64 = raw.iter().map(|r| r.2 + r.3).sum();
    let denom = total_sum.max(1) as f64;
    Ok(raw
        .into_iter()
        .map(|(id, dom, up, dn, cc)| {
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
        .collect())
}

/// Query child processes belonging to a specific host application under the active time & proxy filter.
pub fn query_app_processes(
    conn: &mut Connection,
    filter: &TrafficFilter,
    app_id: u32,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<Vec<RankItem>, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;
    let now_ts = chrono::Utc::now().timestamp();
    let last_hourly_rollup_ts = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let (tier, _) = select_tier_and_step(
        filter.start_ts,
        filter.end_ts,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    if tier == QueryTier::Day {
        return Err("unsupported_filter_for_tier:process_day".to_string());
    }

    const PCOLS: &str =
        "bucket_ts, app_id, process_id, proxy_type, up_bytes, down_bytes, conn_count";
    let start_ts = filter.start_ts;
    let end_ts = filter.end_ts;
    let proc_source = build_app_proc_source(
        tier,
        start_ts,
        end_ts,
        last_hourly_rollup_ts,
        Some(app_id),
        "f",
        PCOLS,
    );

    let proxy_clause = match filter.effective_scope() {
        TrafficScope::Proxy => "AND f.proxy_type = 1",
        TrafficScope::Direct => "AND f.proxy_type = 0",
        TrafficScope::ProxyAndDirect => "AND f.proxy_type IN (0, 1)",
        TrafficScope::All => "",
    };

    let process_order = rank_order(filter.sorts.app.as_deref());
    let mut raw: Vec<(u32, String, u64, u64, u64)> = Vec::new();
    if filter.has_non_app_dim_filter() {
        let fact_source = build_fact_source(tier, start_ts, end_ts, last_hourly_rollup_ts, 0, true);
        let (where_filtered, mut params_filtered) = build_where(
            filter,
            fact_source.effective_start_ts,
            fact_source.effective_end_ts,
            true,
        );
        params_filtered.push(SqlValue::Integer(i64::from(app_id)));
        let sql = format!(
            "SELECT dp.id, dp.process_name,
                    SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
             FROM {}
             JOIN dim_proxies p ON f.proxy_id = p.id
             JOIN dim_domains d ON f.domain_id = d.id
             JOIN dim_domains dr ON d.root_id = dr.id
             JOIN dim_processes dp ON f.process_id = dp.id
             WHERE {where_filtered} AND f.app_id = ?
             GROUP BY dp.id
             ORDER BY {process_order}, dp.process_name ASC
             LIMIT 500",
            fact_source.sql
        );
        let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered), |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                    r.get::<_, i64>(4)? as u64,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            raw.push(row);
        }
    } else {
        let sql = format!(
            "SELECT dp.id, dp.process_name,
                    SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
             FROM {}
             JOIN dim_processes dp ON f.process_id = dp.id
             WHERE f.app_id = ?1 AND f.bucket_ts >= ?2 AND f.bucket_ts < ?3 {proxy_clause}
             GROUP BY dp.id
             ORDER BY {process_order}, dp.process_name ASC
             LIMIT 500",
            proc_source.sql
        );
        let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                [
                    i64::from(app_id),
                    proc_source.effective_start_ts,
                    proc_source.effective_end_ts,
                ],
                |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)? as u64,
                        r.get::<_, i64>(3)? as u64,
                        r.get::<_, i64>(4)? as u64,
                    ))
                },
            )
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            raw.push(row);
        }
    }
    drop(tx);

    let total_sum: u64 = raw.iter().map(|r| r.2 + r.3).sum();
    let denom = total_sum.max(1) as f64;
    Ok(raw
        .into_iter()
        .map(|(id, name, up, dn, cc)| {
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
        .collect())
}

// Live rankings return one extra item so the UI can distinguish 100 from 100+.
pub(crate) const LIVE_RANK_LIMIT: usize = 101;

pub fn query_overview_snapshot(
    conn: &mut Connection,
    filter: &TrafficFilter,
    domain_mode: &str,
    proxy_mode: &str,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<OverviewSnapshot, String> {
    let now_ts = chrono::Utc::now().timestamp();
    query_overview_snapshot_at(
        conn,
        filter,
        domain_mode,
        proxy_mode,
        retention_minute_days,
        retention_hour_days,
        now_ts,
    )
}

pub(crate) fn query_overview_snapshot_at(
    conn: &mut Connection,
    filter: &TrafficFilter,
    domain_mode: &str,
    proxy_mode: &str,
    retention_minute_days: u32,
    retention_hour_days: u32,
    now_ts: i64,
) -> Result<OverviewSnapshot, String> {
    // Wrap all SELECT queries in a single DEFERRED read-only transaction so summary totals,
    // time series, and all 4 leaderboards come from a consistent point-in-time snapshot.
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|e| e.to_string())?;

    let last_hourly_rollup_ts = read_meta_i64(&tx, "last_hourly_rollup_ts");
    let last_daily_rollup_ts = read_meta_i64(&tx, "last_daily_rollup_ts");
    let (tier, step_sec) = select_tier_and_step(
        filter.start_ts,
        filter.end_ts,
        now_ts,
        retention_minute_days,
        retention_hour_days,
    );
    let fact_source = build_fact_source(
        tier,
        filter.start_ts,
        filter.end_ts,
        last_hourly_rollup_ts,
        last_daily_rollup_ts,
        filter.has_process_filter(),
    );
    let base_joins = format!(
        "FROM {}
         JOIN dim_proxies p ON f.proxy_id = p.id
         JOIN dim_domains d ON f.domain_id = d.id
         JOIN dim_domains dr ON d.root_id = dr.id",
        fact_source.sql
    );

    // 1. Summary totals (always returns both proxy and direct totals for scope context)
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
    let summary_sql = format!(
        "SELECT
           COALESCE(SUM(CASE WHEN p.proxy_type = 1 THEN f.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 1 THEN f.down_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 0 THEN f.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 0 THEN f.down_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN (? = 0 OR (? = 1 AND p.proxy_type = 1) OR (? = 2 AND p.proxy_type = 0) OR (? = 3 AND p.proxy_type IN (0, 1))) THEN f.conn_count ELSE 0 END), 0),
           COALESCE(SUM(f.up_bytes + f.down_bytes), 0)
         {base_joins}
         WHERE {where_summary}"
    );
    let mut summary_all_params = vec![
        SqlValue::Integer(scope_code),
        SqlValue::Integer(scope_code),
        SqlValue::Integer(scope_code),
        SqlValue::Integer(scope_code),
    ];
    summary_all_params.extend(params_summary);

    let (proxy_up, proxy_down, direct_up, direct_down, total_conns, all_total_bytes) = tx
        .query_row(&summary_sql, params_from_iter(summary_all_params), |r| {
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
                r.get::<_, i64>(3)? as u64,
                r.get::<_, i64>(4)? as u64,
                r.get::<_, i64>(5)? as u64,
            ))
        })
        .map_err(|e| e.to_string())?;

    // Filtered WHERE for series and 4 leaderboards
    let (where_filtered, params_filtered) = build_where(
        filter,
        fact_source.effective_start_ts,
        fact_source.effective_end_ts,
        true,
    );
    let active_total_bytes = match scope {
        TrafficScope::Proxy => proxy_up + proxy_down,
        TrafficScope::Direct => direct_up + direct_down,
        TrafficScope::ProxyAndDirect => proxy_up + proxy_down + direct_up + direct_down,
        TrafficScope::All => all_total_bytes,
    };
    let denom = (active_total_bytes.max(1)) as f64;

    // 2. Time series aligned to step_sec (daily buckets use DST-aware local calendar days)
    let mut raw_points: std::collections::BTreeMap<i64, (u64, u64)> =
        std::collections::BTreeMap::new();
    if step_sec == 86400 {
        let series_sql = format!(
            "SELECT f.bucket_ts,
                    SUM(f.down_bytes),
                    SUM(f.up_bytes)
             {base_joins}
             WHERE {where_filtered}
             GROUP BY f.bucket_ts
             ORDER BY f.bucket_ts ASC"
        );
        let mut stmt = tx.prepare(&series_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered.clone()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                ))
            })
            .map_err(|e| e.to_string())?;
        for pt in rows.flatten() {
            let (day_ts, _) = local_day_bounds(pt.0);
            let entry = raw_points.entry(day_ts).or_insert((0, 0));
            entry.0 += pt.1;
            entry.1 += pt.2;
        }
    } else {
        let series_sql = format!(
            "SELECT (f.bucket_ts - (f.bucket_ts % {step_sec})) AS b_ts,
                    SUM(f.down_bytes),
                    SUM(f.up_bytes)
             {base_joins}
             WHERE {where_filtered}
             GROUP BY b_ts
             ORDER BY b_ts ASC"
        );
        let mut stmt = tx.prepare(&series_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered.clone()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                ))
            })
            .map_err(|e| e.to_string())?;
        for pt in rows.flatten() {
            raw_points.insert(pt.0, (pt.1, pt.2));
        }
    }

    let earliest_non_zero = raw_points
        .iter()
        .find(|(_, (dn, up))| *dn > 0 || *up > 0)
        .map(|(&ts, _)| ts);

    let mut ts_col = Vec::new();
    let mut down_col = Vec::new();
    let mut up_col = Vec::new();
    if step_sec == 86400 {
        let (aligned_start, _) = local_day_bounds(filter.start_ts);
        let last_sec = (fact_source.effective_end_ts - 1).max(aligned_start);
        let (aligned_end, _) = local_day_bounds(last_sec);
        let mut cur = aligned_start;
        while cur <= aligned_end && ts_col.len() < 20_000 {
            let (dn, up) = raw_points.get(&cur).copied().unwrap_or((0, 0));
            ts_col.push(cur);
            down_col.push(dn);
            up_col.push(up);
            let (_, next) = local_day_bounds(cur);
            if next <= cur {
                break;
            }
            cur = next;
        }
    } else {
        let aligned_start = filter.start_ts - filter.start_ts.rem_euclid(step_sec);
        let last_sec = (fact_source.effective_end_ts - 1).max(aligned_start);
        let aligned_end = last_sec - last_sec.rem_euclid(step_sec);
        let cap = (((aligned_end - aligned_start) / step_sec).max(1) + 1) as usize;
        ts_col.reserve(cap.min(20_000));
        down_col.reserve(cap.min(20_000));
        up_col.reserve(cap.min(20_000));

        let mut cur = aligned_start;
        while cur <= aligned_end && ts_col.len() < 20_000 {
            let (dn, up) = raw_points.get(&cur).copied().unwrap_or((0, 0));
            ts_col.push(cur);
            down_col.push(dn);
            up_col.push(up);
            cur += step_sec;
        }
    }

    // Pre-fetch distinct sub-process counts per app in this time & scope window
    let mut app_proc_meta: FxHashMap<u32, (u64, Option<String>)> = FxHashMap::default();
    if tier != QueryTier::Day {
        if filter.has_non_app_dim_filter() {
            let pfact = build_fact_source(
                tier,
                filter.start_ts,
                filter.end_ts,
                last_hourly_rollup_ts,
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
            if let Ok(mut stmt) = tx.prepare(&proc_cnt_sql) {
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
                tier,
                filter.start_ts,
                filter.end_ts,
                last_hourly_rollup_ts,
                None,
                "pf",
                PCOLS,
            );
            let proc_scope_clause = match scope {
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
            if let Ok(mut stmt) = tx.prepare(&proc_cnt_sql) {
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

    // 3. Top Apps
    let apps_order = rank_order(filter.sorts.app.as_deref());
    let apps_sql = format!(
        "SELECT a.id, a.app_key, a.display_name, a.icon_cache,
                SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
         {base_joins}
         JOIN dim_apps a ON f.app_id = a.id
         WHERE {where_filtered}
         GROUP BY a.id
         ORDER BY {apps_order}, a.display_name ASC
         LIMIT {LIVE_RANK_LIMIT}"
    );
    let top_apps = {
        let mut stmt = tx.prepare(&apps_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered.clone()), |r| {
                let id: u32 = r.get(0)?;
                let name: String = r.get(2)?;
                let up = r.get::<_, i64>(4)? as u64;
                let dn = r.get::<_, i64>(5)? as u64;
                let tot = up + dn;
                let child_count = match app_proc_meta.get(&id) {
                    Some((cnt, _)) if *cnt > 1 => *cnt,
                    Some((1, Some(pname))) if !pname.eq_ignore_ascii_case(&name) => 1,
                    _ => 0,
                };
                Ok(RankItem {
                    id,
                    key: r.get(1)?,
                    name,
                    sub_label: None,
                    target_group: None,
                    icon_cache: r.get(3)?,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: r.get::<_, i64>(6)? as u64,
                    child_count,
                    share: (tot as f64) / denom,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };

    // 4. Top Domains (root vs full subdomain switch via pure integer d.root_id vs d.id)
    let dom_target = if domain_mode == "full" { "d" } else { "dr" };
    let domains_order = rank_order(filter.sorts.domain.as_deref());
    let domains_sql = format!(
        "SELECT {dom_target}.id, {dom_target}.domain,
                SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc,
                COUNT(DISTINCT d.id) AS sub_cnt,
                MAX(CASE WHEN d.domain != dr.domain THEN 1 ELSE 0 END) AS has_diff_sub
         {base_joins}
         WHERE {where_filtered}
         GROUP BY {dom_target}.id
         ORDER BY {domains_order}, {dom_target}.domain ASC
         LIMIT {LIVE_RANK_LIMIT}"
    );
    let top_domains = {
        let mut stmt = tx.prepare(&domains_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered.clone()), |r| {
                let dom: String = r.get(1)?;
                let up = r.get::<_, i64>(2)? as u64;
                let dn = r.get::<_, i64>(3)? as u64;
                let tot = up + dn;
                let sub_cnt = r.get::<_, i64>(5)? as u64;
                let has_diff_sub = r.get::<_, i64>(6)?;
                let child_count = if domain_mode == "full" {
                    0
                } else if sub_cnt > 1 || has_diff_sub == 1 {
                    sub_cnt
                } else {
                    0
                };
                Ok(RankItem {
                    id: r.get(0)?,
                    key: dom.clone(),
                    name: dom,
                    sub_label: None,
                    target_group: None,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: r.get::<_, i64>(4)? as u64,
                    child_count,
                    share: (tot as f64) / denom,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };

    // 5. Top Proxies (exit_node vs entry_group switch)
    let proxy_col = if proxy_mode == "group" {
        "p.entry_group"
    } else {
        "p.exit_node"
    };
    let proxies_order = rank_order(filter.sorts.proxy.as_deref());
    let proxies_sql = format!(
        "SELECT MIN(p.id), {proxy_col}, MIN(p.proxy_type), MAX(p.proxy_type),
                SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc
         {base_joins}
         WHERE {where_filtered}
         GROUP BY {proxy_col}
         ORDER BY {proxies_order}, {proxy_col} ASC
         LIMIT {LIVE_RANK_LIMIT}"
    );
    let top_proxies = {
        let mut stmt = tx.prepare(&proxies_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered.clone()), |r| {
                let name: String = r.get(1)?;
                let min_ptype: i32 = r.get(2)?;
                let max_ptype: i32 = r.get(3)?;
                let up = r.get::<_, i64>(4)? as u64;
                let dn = r.get::<_, i64>(5)? as u64;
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
                Ok(RankItem {
                    id: r.get(0)?,
                    key: name.clone(),
                    name,
                    sub_label: badge,
                    target_group: None,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: r.get::<_, i64>(6)? as u64,
                    child_count: 0,
                    share: (tot as f64) / denom,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };

    // 6. Top Rules (including target policy group(s) routed to by each rule)
    let rules_order = rank_order(filter.sorts.rule.as_deref());
    let rules_sql = format!(
        "SELECT r.id, r.rule_full, r.rule_type,
                SUM(f.up_bytes) AS up_b, SUM(f.down_bytes) AS dn_b, SUM(f.conn_count) AS cc,
                GROUP_CONCAT(DISTINCT p.entry_group) AS target_groups
         {base_joins}
         JOIN dim_rules r ON f.rule_id = r.id
         WHERE {where_filtered}
         GROUP BY r.id
         ORDER BY {rules_order}, r.rule_full ASC
         LIMIT {LIVE_RANK_LIMIT}"
    );
    let top_rules = {
        let mut stmt = tx.prepare(&rules_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(params_filtered), |r| {
                let full: String = r.get(1)?;
                let rtype: String = r.get(2)?;
                let up = r.get::<_, i64>(3)? as u64;
                let dn = r.get::<_, i64>(4)? as u64;
                let tot = up + dn;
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
                Ok(RankItem {
                    id: r.get(0)?,
                    key: full.clone(),
                    name: full,
                    sub_label: Some(rtype),
                    target_group,
                    icon_cache: None,
                    up_bytes: up,
                    down_bytes: dn,
                    total_bytes: tot,
                    conn_count: r.get::<_, i64>(5)? as u64,
                    child_count: 0,
                    share: (tot as f64) / denom,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };

    drop(tx);

    Ok(OverviewSnapshot {
        proxy_up,
        proxy_down,
        direct_up,
        direct_down,
        total_conns,
        bucket_sec: step_sec,
        earliest_ts: earliest_non_zero,
        series: (ts_col, down_col, up_col),
        top_apps,
        top_domains,
        top_proxies,
        top_rules,
        coverage: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::{query_overview_snapshot_at, TrafficFilter};
    use crate::db::dict_cache::{DictCache, LazyDictTx};
    use crate::db::migrations::run_migrations;
    use crate::db::rollup::local_day_bounds;
    use rusqlite::{params, Connection};

    fn make_filter(start_ts: i64, end_ts: i64, scope: &str) -> TrafficFilter {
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
        }
    }

    #[test]
    fn non_aligned_start_includes_first_bucket_and_exclusive_end_excludes_next_bucket() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();
        let (app_id, dom_id, proxy_id, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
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
            (app.id, dom, proxy, rule, client)
        };

        // 1. Minute tier: buckets at 13:00 and 14:00 (exact boundary)
        let hr0 = 1_700_006_400i64; // aligned hour
        let hr1 = hr0 + 3600;
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 100, 200, 1),
                    (?7, ?2, ?3, ?4, ?5, ?6, 1, 900, 800, 1)",
            params![hr0, app_id, dom_id, proxy_id, rule_id, client_id, hr1],
        )
        .unwrap();

        // Start 22s into minute `hr0`, end exactly at `hr1`: must include `hr0` and exclude `hr1`!
        let snap_min = query_overview_snapshot_at(
            &mut conn,
            &make_filter(hr0 + 22, hr1, "all"),
            "root",
            "exit",
            7,
            90,
            hr1 + 60,
        )
        .unwrap();
        assert_eq!(snap_min.proxy_up, 100);
        assert_eq!(snap_min.proxy_down, 200);
        assert_eq!(snap_min.series.0.first().copied(), Some(hr0));
        assert_eq!(snap_min.series.0.last().copied(), Some(hr1 - 60));

        // 2. Historical short zoom (60s window 30 minutes ago) queries SQLite cleanly
        let snap_hist = query_overview_snapshot_at(
            &mut conn,
            &make_filter(hr0, hr0 + 60, "all"),
            "root",
            "exit",
            7,
            90,
            hr0 + 1860,
        )
        .unwrap();
        assert_eq!(snap_hist.proxy_up, 100);
        assert_eq!(snap_hist.proxy_down, 200);

        // 3. Day tier: non-aligned start_ts in the middle of Day 0 must NOT drop Day 0!
        let (day0, day1) = local_day_bounds(hr0);
        let (_, day2) = local_day_bounds(day1);
        conn.execute(
            "INSERT INTO stats_day
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 500, 700, 3),
                    (?7, ?2, ?3, ?4, ?5, ?6, 1, 999, 999, 5)",
            params![day0, app_id, dom_id, proxy_id, rule_id, client_id, day1],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_daily_rollup_ts', ?1), ('last_hourly_rollup_ts', ?1)",
            params![day2.to_string()],
        )
        .unwrap();

        let now_far = day2 + 100 * 86400; // forces Day tier because start_ts < hr_retention_cutoff
        let snap_day = query_overview_snapshot_at(
            &mut conn,
            &make_filter(day0 + 14 * 3600 + 35, day1, "all"),
            "root",
            "exit",
            7,
            30,
            now_far,
        )
        .unwrap();
        assert_eq!(snap_day.bucket_sec, 86400);
        assert_eq!(
            snap_day.proxy_up, 500,
            "Day 0 must not be dropped when start_ts is mid-day"
        );
        assert_eq!(snap_day.proxy_down, 700);
        assert_eq!(
            snap_day.total_conns, 3,
            "Day 1 at exact exclusive end_ts must not be included"
        );
    }

    #[test]
    fn mixed_policy_group_badge_and_reject_share_in_sqlite() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();
        let (app_id, dom_id, p_direct, p_proxy, p_reject, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "App", "App", None, None, None)
                .unwrap();
            let dom = cache
                .get_or_insert_domain(&mut tx, "example.com", "example.com", false)
                .unwrap();
            let p_direct = cache
                .get_or_insert_proxy(&mut tx, "Auto > DIRECT", "DIRECT", "Auto", 0)
                .unwrap();
            let p_proxy = cache
                .get_or_insert_proxy(&mut tx, "Auto > HK-01", "HK-01", "Auto", 1)
                .unwrap();
            let p_reject = cache
                .get_or_insert_proxy(&mut tx, "Ads > REJECT-TINYGIF", "REJECT-TINYGIF", "Ads", 2)
                .unwrap();
            let rule = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let client = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (app.id, dom, p_direct, p_proxy, p_reject, rule, client)
        };

        let ts = 1_700_006_400i64;
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?7, ?8, 1, 100, 300, 1),
                    (?1, ?2, ?3, ?5, ?7, ?8, 1, 100, 300, 1),
                    (?1, ?2, ?3, ?6, ?7, ?8, 1, 50, 150, 1)",
            params![ts, app_id, dom_id, p_direct, p_proxy, p_reject, rule_id, client_id],
        )
        .unwrap();

        let snap = query_overview_snapshot_at(
            &mut conn,
            &make_filter(ts, ts + 60, "all"),
            "root",
            "group",
            7,
            90,
            ts + 60,
        )
        .unwrap();

        let auto = snap.top_proxies.iter().find(|p| p.name == "Auto").unwrap();
        assert_eq!(
            auto.sub_label, None,
            "mixed DIRECT+PROXY group must have no badge"
        );
        assert!((auto.share - 0.8).abs() < 1e-6);

        let ads = snap.top_proxies.iter().find(|p| p.name == "Ads").unwrap();
        assert_eq!(ads.sub_label.as_deref(), Some("REJECT"));
        assert!((ads.share - 0.2).abs() < 1e-6);
    }

    #[test]
    fn sqlite_warmup_ranks_by_requested_metric_before_limiting() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO dim_apps(id,app_key,display_name) VALUES (1,'test','Test');
             INSERT INTO dim_proxies VALUES (1,'Node','Node','Group',1);
             INSERT INTO dim_domains VALUES (1,'example.com',1,0);
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<501)
             INSERT INTO dim_rules SELECT i, 'Rule '||i, 'DOMAIN', '' FROM n;
             INSERT INTO stats_minute SELECT 3600,1,1,1,id,1,1,
                 CASE WHEN id=501 THEN 0 ELSE 1000 END,
                 CASE WHEN id=501 THEN 999 ELSE 0 END,1 FROM dim_rules;",
        )
        .unwrap();
        let mut filter = make_filter(3600, 3660, "proxy");
        filter.sorts.rule = Some("down".into());
        let snap =
            query_overview_snapshot_at(&mut conn, &filter, "root", "exit", 7, 90, 3660).unwrap();
        assert_eq!(snap.top_rules.len(), super::LIVE_RANK_LIMIT);
        assert_eq!(snap.top_rules[0].down_bytes, 999);
    }

    #[test]
    fn protocol_filter_switches_app_processes_to_process_fact_table_and_blocks_day_tier() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();
        let (app_id, proc_tcp, proc_udp, dom_id, proxy_id, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
                .unwrap();
            let p_tcp = cache
                .get_or_insert_process(&mut tx, app.id, "Chrome-TCP")
                .unwrap();
            let p_udp = cache
                .get_or_insert_process(&mut tx, app.id, "Chrome-UDP")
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
            (app.id, p_tcp, p_udp, dom, proxy, rule, client)
        };

        let now = chrono::Utc::now().timestamp();
        let ts = now - (now % 60) - 120;
        conn.execute(
            "INSERT INTO stats_process_minute
             (bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?5, ?6, ?7, ?8, 1, 100, 200, 1),
                    (?1, ?2, ?4, ?5, ?6, ?7, ?8, 2, 400, 600, 2)",
            params![ts, app_id, proc_tcp, proc_udp, dom_id, proxy_id, rule_id, client_id],
        )
        .unwrap();

        let mut udp_filter = make_filter(ts, ts + 60, "proxy");
        udp_filter.protocol = Some("udp".to_string());
        assert!(udp_filter.has_non_app_dim_filter());

        let procs = super::query_app_processes(&mut conn, &udp_filter, app_id, 7, 90).unwrap();
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].name, "Chrome-UDP");
        assert_eq!(procs[0].total_bytes, 1000);

        // Day tier must explicitly return unsupported_filter_for_tier:process_day
        let very_old = now - 150 * 86400;
        let old_filter = make_filter(very_old, very_old + 86400, "proxy");
        let err = super::query_app_processes(&mut conn, &old_filter, app_id, 7, 90).unwrap_err();
        assert_eq!(err, "unsupported_filter_for_tier:process_day");
    }

    #[test]
    fn query_domain_children_allows_day_tier_without_process_filter() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();
        let (app_id, proc_id, root_dom_id, sub_dom_id, proxy_id, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
                .unwrap();
            let proc_id = cache
                .get_or_insert_process(&mut tx, app.id, "Chrome")
                .unwrap();
            let root_dom = cache
                .get_or_insert_domain(&mut tx, "example.com", "example.com", false)
                .unwrap();
            let sub_dom = cache
                .get_or_insert_domain(&mut tx, "api.example.com", "example.com", false)
                .unwrap();
            let proxy = cache
                .get_or_insert_proxy(&mut tx, "Proxy > HK-01", "HK-01", "Proxy", 1)
                .unwrap();
            let rule = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let client = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (app.id, proc_id, root_dom, sub_dom, proxy, rule, client)
        };

        let now = chrono::Utc::now().timestamp();
        let very_old = now - 150 * 86400;
        let (day_start, _) = local_day_bounds(very_old);
        let recent_min = now - (now % 60) - 120;
        let rollup_day = day_start + 86400;

        conn.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_daily_rollup_ts', ?1), ('last_hourly_rollup_ts', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![rollup_day.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO stats_day
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 100, 400, 2)",
            params![day_start, app_id, root_dom_id, proxy_id, rule_id, client_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO stats_minute
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 50, 150, 1)",
            params![recent_min, app_id, sub_dom_id, proxy_id, rule_id, client_id],
        )
        .unwrap();

        let day_filter = make_filter(day_start, now + 60, "proxy");
        let children =
            super::query_domain_children(&mut conn, &day_filter, "example.com", 7, 90).unwrap();
        assert_eq!(children.len(), 2);
        assert!(children
            .iter()
            .any(|c| c.name == "example.com" && c.total_bytes == 500));
        assert!(children
            .iter()
            .any(|c| c.name == "api.example.com" && c.total_bytes == 200));

        let mut proc_day_filter = day_filter;
        proc_day_filter.include_processes.push(proc_id);
        let err = super::query_domain_children(&mut conn, &proc_day_filter, "example.com", 7, 90)
            .unwrap_err();
        assert_eq!(err, "unsupported_filter_for_tier:process_day");
    }
}
