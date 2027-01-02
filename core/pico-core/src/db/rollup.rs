use crate::db::coverage::rollup_and_prune_coverage_in_tx;
use chrono::{Local, NaiveDate, TimeZone};
use rusqlite::{params, Connection, TransactionBehavior};
use rustc_hash::FxHashSet;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RollupResult {
    pub deleted_domains: usize,
}

fn local_date_start_ts(date: NaiveDate) -> Option<i64> {
    for hour in 0..=2 {
        if let Some(naive) = date.and_hms_opt(hour, 0, 0) {
            if let Some(dt) = Local.from_local_datetime(&naive).earliest() {
                return Some(dt.timestamp());
            }
        }
    }
    None
}

/// Computes `(local_day_start_ts, next_local_day_start_ts)` using the OS local
/// timezone rules for `ts`, accurately handling 23h/25h DST days and non-integer
/// UTC offsets (e.g. UTC+5:30).
pub(crate) fn local_day_bounds(ts: i64) -> (i64, i64) {
    if let Some(dt) = Local.timestamp_opt(ts, 0).single() {
        let date = dt.date_naive();
        if let (Some(start), Some(next)) = (
            local_date_start_ts(date),
            date.succ_opt().and_then(local_date_start_ts),
        ) {
            if next > start {
                return (start, next);
            }
        }
    }
    let start = ts - ts.rem_euclid(86400);
    (start, start + 86400)
}

pub fn run_periodic_rollup_and_gc(
    conn: &mut Connection,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
    protected_domain_ids: &FxHashSet<u32>,
) -> Result<RollupResult, String> {
    run_periodic_rollup_and_gc_with_bounds(
        conn,
        now_ts,
        retention_minute_days,
        retention_hour_days,
        protected_domain_ids,
        local_day_bounds,
    )
}

fn run_periodic_rollup_and_gc_with_bounds<F>(
    conn: &mut Connection,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
    protected_domain_ids: &FxHashSet<u32>,
    day_bounds: F,
) -> Result<RollupResult, String>
where
    F: Fn(i64) -> (i64, i64),
{
    let current_hour_start = now_ts - now_ts.rem_euclid(3600);
    let mut last_hour_rolled: i64 = conn
        .query_row(
            "SELECT value FROM meta_kv WHERE key = 'last_hourly_rollup_ts'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    // Commit each watermark with its data. Seek to the first remaining
    // bucket so a new installation or a long offline gap costs one step.
    while last_hour_rolled < current_hour_start {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let first: Option<i64> = tx
            .query_row(
                "SELECT MIN(ts) FROM (
               SELECT MIN(bucket_ts) ts FROM stats_minute WHERE bucket_ts >= ?1
               UNION ALL SELECT MIN(bucket_ts) FROM stats_process_minute WHERE bucket_ts >= ?1
               UNION ALL SELECT MIN(bucket_ts) FROM stats_app_process_minute WHERE bucket_ts >= ?1
             )",
                [last_hour_rolled],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let end = first.map_or(current_hour_start, |ts| {
            (ts - ts.rem_euclid(3600) + 6 * 3600).min(current_hour_start)
        });
        tx.execute(
            "INSERT INTO stats_hour
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             SELECT
               (m.bucket_ts - (m.bucket_ts % 3600)) AS hr_ts,
               m.app_id,
               d.root_id,
               m.proxy_id,
               m.rule_id,
               m.client_id,
               m.protocol,
               SUM(m.up_bytes),
               SUM(m.down_bytes),
               SUM(m.conn_count)
             FROM stats_minute m
             JOIN dim_domains d ON m.domain_id = d.id
             WHERE m.bucket_ts >= ?1 AND m.bucket_ts < ?2
             GROUP BY hr_ts, m.app_id, d.root_id, m.proxy_id, m.rule_id, m.client_id, m.protocol
             ON CONFLICT(bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
             DO UPDATE SET
               up_bytes = excluded.up_bytes,
               down_bytes = excluded.down_bytes,
               conn_count = excluded.conn_count",
            params![last_hour_rolled, end],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "INSERT INTO stats_app_process_hour
             (bucket_ts, app_id, process_id, proxy_type, up_bytes, down_bytes, conn_count)
             SELECT
               (m.bucket_ts - (m.bucket_ts % 3600)) AS hr_ts,
               m.app_id,
               m.process_id,
               m.proxy_type,
               SUM(m.up_bytes),
               SUM(m.down_bytes),
               SUM(m.conn_count)
             FROM stats_app_process_minute m
             WHERE m.bucket_ts >= ?1 AND m.bucket_ts < ?2
             GROUP BY hr_ts, m.app_id, m.process_id, m.proxy_type
             ON CONFLICT(bucket_ts, app_id, process_id, proxy_type)
             DO UPDATE SET
               up_bytes = excluded.up_bytes,
               down_bytes = excluded.down_bytes,
               conn_count = excluded.conn_count",
            params![last_hour_rolled, end],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "INSERT INTO stats_process_hour
             (bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             SELECT
               (m.bucket_ts - (m.bucket_ts % 3600)) AS hr_ts,
               m.app_id,
               m.process_id,
               d.root_id,
               m.proxy_id,
               m.rule_id,
               m.client_id,
               m.protocol,
               SUM(m.up_bytes),
               SUM(m.down_bytes),
               SUM(m.conn_count)
             FROM stats_process_minute m
             JOIN dim_domains d ON m.domain_id = d.id
             WHERE m.bucket_ts >= ?1 AND m.bucket_ts < ?2
             GROUP BY hr_ts, m.app_id, m.process_id, d.root_id, m.proxy_id, m.rule_id, m.client_id, m.protocol
             ON CONFLICT(bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol)
             DO UPDATE SET
               up_bytes = excluded.up_bytes,
               down_bytes = excluded.down_bytes,
               conn_count = excluded.conn_count",
            params![last_hour_rolled, end],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_hourly_rollup_ts', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![end.to_string()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        last_hour_rolled = end;
    }

    // 2. Rollup completed local calendar days from stats_hour -> stats_day.
    // Using `day_bounds(current_hour_start).0` guarantees `rollup_day_limit <= current_hour_start`,
    // so even in half-hour/45-minute timezones (e.g. UTC+5:30) a local day is only rolled once
    // every hourly bucket before its local midnight has been committed to `stats_hour`.
    let (rollup_day_limit, _) = day_bounds(current_hour_start);
    let mut last_day_rolled: i64 = conn
        .query_row(
            "SELECT value FROM meta_kv WHERE key = 'last_daily_rollup_ts'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    while last_day_rolled < rollup_day_limit {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let first: Option<i64> = tx
            .query_row(
                "SELECT MIN(bucket_ts) FROM stats_hour WHERE bucket_ts >= ?1 AND bucket_ts < ?2",
                params![last_day_rolled, rollup_day_limit],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let mut end = rollup_day_limit;
        if let Some(ts) = first {
            let (day_start, next) = day_bounds(ts);
            if next <= ts {
                return Err("invalid rollup day boundary".into());
            }
            end = next.min(end);
            let mut insert_stmt = tx
                .prepare_cached(
                    "INSERT INTO stats_day
                     (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
                     SELECT
                       ?1 AS day_ts,
                       h.app_id,
                       h.domain_id,
                       h.proxy_id,
                       h.rule_id,
                       h.client_id,
                       h.protocol,
                       SUM(h.up_bytes),
                       SUM(h.down_bytes),
                       SUM(h.conn_count)
                     FROM stats_hour h
                     WHERE h.bucket_ts >= ?2 AND h.bucket_ts < ?3
                     GROUP BY h.app_id, h.domain_id, h.proxy_id, h.rule_id, h.client_id, h.protocol
                     ON CONFLICT(bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
                     DO UPDATE SET
                       up_bytes = up_bytes + excluded.up_bytes,
                       down_bytes = down_bytes + excluded.down_bytes,
                       conn_count = conn_count + excluded.conn_count",
                )
                .map_err(|e| e.to_string())?;

            insert_stmt
                .execute(params![day_start, day_start.max(last_day_rolled), end])
                .map_err(|e| e.to_string())?;
        }

        tx.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_daily_rollup_ts', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![end.to_string()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        last_day_rolled = end;
    }

    // 3. Prune expired minute & hour buckets + orphan temporary subdomains
    let min_cutoff = now_ts - i64::from(retention_minute_days) * 86400;
    let hr_cutoff = now_ts - i64::from(retention_hour_days) * 86400;

    let mut deleted = 0;
    for (tier, cutoff, span) in [
        ("minute", min_cutoff, 6 * 3600),
        ("hour", hr_cutoff, 7 * 86400),
    ] {
        let first_sql = format!(
            "SELECT MIN(ts) FROM (
            SELECT MIN(bucket_ts) ts FROM stats_{tier}
            UNION ALL SELECT MIN(bucket_ts) FROM stats_process_{tier}
            UNION ALL SELECT MIN(bucket_ts) FROM stats_app_process_{tier})"
        );
        loop {
            let first: Option<i64> = conn
                .query_row(&first_sql, [], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            let Some(ts) = first.filter(|&ts| ts < cutoff) else {
                break;
            };
            let end = (ts + span).min(cutoff);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            for prefix in ["stats", "stats_process", "stats_app_process"] {
                let sql = format!("DELETE FROM {prefix}_{tier} WHERE bucket_ts < ?1");
                let count = tx.execute(&sql, [end]).map_err(|e| e.to_string())?;
                if tier == "minute" {
                    deleted += count;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
            if end == cutoff {
                break;
            }
        }
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut deleted_domains = 0usize;
    if deleted > 0 {
        let orphan_ids: Vec<u32> = {
            let mut stmt = tx
                .prepare(
                    "SELECT d.id FROM dim_domains d
                     WHERE d.id != d.root_id
                       AND NOT EXISTS (SELECT 1 FROM stats_minute WHERE domain_id = d.id)
                       AND NOT EXISTS (SELECT 1 FROM stats_process_minute WHERE domain_id = d.id)",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| r.get::<_, u32>(0))
                .map_err(|e| e.to_string())?;
            rows.flatten()
                .filter(|id| !protected_domain_ids.contains(id))
                .collect()
        };

        if !orphan_ids.is_empty() {
            let mut del_stmt = tx
                .prepare_cached("DELETE FROM dim_domains WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for id in orphan_ids {
                deleted_domains += del_stmt.execute(params![id]).map_err(|e| e.to_string())?;
            }
        }
    }

    rollup_and_prune_coverage_in_tx(&tx, now_ts, day_bounds)?;

    tx.commit().map_err(|e| e.to_string())?;
    // A busy reader may defer checkpointing. GC already committed and the
    // caller must still invalidate any deleted domain IDs in DictCache.
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)");
    Ok(RollupResult { deleted_domains })
}

#[cfg(test)]
mod tests {
    use super::{run_periodic_rollup_and_gc, run_periodic_rollup_and_gc_with_bounds};
    use crate::collector::accumulator::{MinuteAccumulator, ResolvedDims};
    use crate::db::dict_cache::{DictCache, LazyDictTx};
    use crate::db::migrations::run_migrations;
    use crate::db::query::{query_overview_snapshot_at, TrafficFilter};
    use crate::db::writer::flush_minute_buckets;
    use rusqlite::{params, Connection};
    use rustc_hash::FxHashSet;

    fn empty_filter(start_ts: i64, end_ts: i64) -> TrafficFilter {
        TrafficFilter {
            sorts: Default::default(),
            start_ts,
            end_ts,
            only_proxy: false,
            traffic_scope: Some("all".to_string()),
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
    fn retry_after_interrupted_catchup_keeps_committed_hour_watermark() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO dim_domains VALUES(1,'test',1,0);
            INSERT INTO stats_minute VALUES(3600,1,1,1,1,1,1,1,2,1),
                (43200,1,1,1,1,1,1,3,4,1);
            CREATE TRIGGER interrupt_rollup BEFORE INSERT ON stats_hour WHEN NEW.bucket_ts=43200
                BEGIN SELECT RAISE(ABORT,'later slice'); END;",
        )
        .unwrap();
        let run = |c: &mut Connection| {
            run_periodic_rollup_and_gc(c, 3 * 86400, 7, 90, &FxHashSet::default())
        };
        assert!(run(&mut conn).is_err());
        assert_eq!(
            crate::db::query::read_meta_i64(&conn, "last_hourly_rollup_ts"),
            7 * 3600
        );
        conn.execute_batch("DROP TRIGGER interrupt_rollup").unwrap();
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        for table in ["stats_hour", "stats_day"] {
            let total: i64 = conn
                .query_row(
                    &format!("SELECT SUM(up_bytes+down_bytes) FROM {table}"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(total, 10);
        }
    }

    #[test]
    fn orphan_gc_respects_either_retained_minute_table() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO dim_domains VALUES (1,'example.org',1,0),
                (2,'expired.example.org',1,0),(3,'app.example.org',1,0),
                (4,'process.example.org',1,0);
             INSERT INTO stats_minute VALUES (3600,1,2,1,1,1,1,1,2,1),
                (86400,1,3,1,1,1,1,1,2,1);
             INSERT INTO stats_process_minute VALUES (86400,1,1,4,1,1,1,1,1,2,1);",
        )
        .unwrap();
        let result =
            run_periodic_rollup_and_gc(&mut conn, 2 * 86400, 1, 90, &FxHashSet::default()).unwrap();
        assert_eq!(result.deleted_domains, 1);
        let remaining: Vec<u32> = conn
            .prepare("SELECT id FROM dim_domains ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(remaining, [1, 3, 4]);
    }

    #[test]
    fn subdomain_gc_reloads_dict_cache_and_preserves_protected_ids() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        run_migrations(&conn).expect("migrations");
        let mut cache = DictCache::load(&conn).expect("load cache");

        let (app_id, proc_id, sub_gc_id, sub_live_id, proxy_id, rule_id, client_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "Safari", "Safari", None, None, None)
                .unwrap();
            let proc_id = cache
                .get_or_insert_process(&mut tx, app.id, "Safari")
                .unwrap();
            let sub_gc = cache
                .get_or_insert_domain(&mut tx, "stale.example.com", "example.com", false)
                .unwrap();
            let sub_live = cache
                .get_or_insert_domain(&mut tx, "active.example.com", "example.com", false)
                .unwrap();
            let proxy = cache
                .get_or_insert_proxy(&mut tx, "Proxy > HK-01", "HK-01", "Proxy", 1)
                .unwrap();
            let rule = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let client = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();
            tx.commit().unwrap();
            (app.id, proc_id, sub_gc, sub_live, proxy, rule, client)
        };

        let old_ts = 1_700_000_400; // aligned minute
        let mut acc = MinuteAccumulator::default();
        acc.record(
            old_ts,
            ResolvedDims {
                app_id,
                domain_id: sub_gc_id,
                proxy_id,
                rule_id,
                client_id,
                protocol: 1,
            },
            proc_id,
            1,
            100,
            200,
            1,
        );
        acc.record(
            old_ts,
            ResolvedDims {
                app_id,
                domain_id: sub_live_id,
                proxy_id,
                rule_id,
                client_id,
                protocol: 1,
            },
            proc_id,
            1,
            300,
            400,
            1,
        );
        let (b, pb, pfb) = acc.take_all();
        flush_minute_buckets(&mut conn, &b, &pb, &pfb, None, old_ts).unwrap();

        // Advance past retention_minute_days (7 days) with `sub_live_id` protected
        let now_ts = old_ts + 8 * 86400;
        let mut protected = FxHashSet::default();
        protected.insert(sub_live_id);
        let res = run_periodic_rollup_and_gc(&mut conn, now_ts, 7, 90, &protected).unwrap();
        assert_eq!(
            res.deleted_domains, 1,
            "only unprotected orphan subdomain deleted"
        );

        // Reload domain cache after GC
        cache.invalidate_domains();

        // Re-record traffic for the previously GC'd subdomain and the protected live subdomain
        let new_sub_gc_id = {
            let mut tx = LazyDictTx::new(&conn);
            let id = cache
                .get_or_insert_domain(&mut tx, "stale.example.com", "example.com", false)
                .unwrap();
            tx.commit().unwrap();
            id
        };
        assert_ne!(
            new_sub_gc_id, sub_gc_id,
            "GC'd subdomain gets a fresh valid ID"
        );

        acc.record(
            now_ts,
            ResolvedDims {
                app_id,
                domain_id: new_sub_gc_id,
                proxy_id,
                rule_id,
                client_id,
                protocol: 1,
            },
            proc_id,
            1,
            1000,
            2000,
            1,
        );
        acc.record(
            now_ts,
            ResolvedDims {
                app_id,
                domain_id: sub_live_id,
                proxy_id,
                rule_id,
                client_id,
                protocol: 1,
            },
            proc_id,
            1,
            500,
            600,
            1,
        );
        let (b2, pb2, pfb2) = acc.take_all();
        flush_minute_buckets(&mut conn, &b2, &pb2, &pfb2, None, now_ts).unwrap();

        let snap = query_overview_snapshot_at(
            &mut conn,
            &empty_filter(now_ts - 3600, now_ts + 1),
            "root",
            "exit",
            7,
            90,
            now_ts,
        )
        .unwrap();
        assert_eq!(snap.proxy_up, 1500);
        assert_eq!(snap.proxy_down, 2600);
        assert_eq!(snap.total_conns, 2);
    }

    #[test]
    fn daily_rollup_conserves_bytes_across_dst_23h_25h_and_half_hour_tz() {
        // 1. Simulated DST:
        //    Day 0 (normal 24h): [0, 86400)
        //    Day 1 (spring-forward 23h): [86400, 169200)
        //    Day 2 (fall-back 25h): [169200, 259200)
        //    Day 3 (normal 24h): [259200, 345600)
        let base = 1_700_006_400i64; // exact multiple of 3600
        let d0 = base;
        let d1 = d0 + 24 * 3600;
        let d2 = d1 + 23 * 3600;
        let d3 = d2 + 25 * 3600;
        let d4 = d3 + 24 * 3600;

        let dst_bounds = move |ts: i64| -> (i64, i64) {
            if ts < d1 {
                (d0, d1)
            } else if ts < d2 {
                (d1, d2)
            } else if ts < d3 {
                (d2, d3)
            } else {
                (d3, d4)
            }
        };

        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut expected_total = 0i64;
        for step in 0..(24 + 23 + 25) {
            let hr = d0 + step * 3600;
            let bytes = (step + 1) * 100;
            expected_total += bytes;
            conn.execute(
                "INSERT INTO stats_hour
                 (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
                 VALUES (?1, 1, 1, 1, 1, 1, 1, ?2, ?3, 1)",
                params![hr, bytes, bytes * 2],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_hourly_rollup_ts', ?1)",
            params![d3.to_string()],
        )
        .unwrap();

        let empty = FxHashSet::default();
        // Roll up day by day (simulating periodic ticks across DST boundaries)
        run_periodic_rollup_and_gc_with_bounds(&mut conn, d1 + 120, 7, 90, &empty, dst_bounds)
            .unwrap();
        run_periodic_rollup_and_gc_with_bounds(&mut conn, d2 + 120, 7, 90, &empty, dst_bounds)
            .unwrap();
        run_periodic_rollup_and_gc_with_bounds(&mut conn, d3 + 120, 7, 90, &empty, dst_bounds)
            .unwrap();

        let rows: Vec<(i64, i64, i64, i64)> = {
            let mut stmt = conn
                .prepare("SELECT bucket_ts, up_bytes, down_bytes, conn_count FROM stats_day ORDER BY bucket_ts")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .flatten()
                .collect()
        };
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].0, d0);
        assert_eq!(rows[0].3, 24);
        assert_eq!(rows[1].0, d1);
        assert_eq!(rows[1].3, 23);
        assert_eq!(rows[2].0, d2);
        assert_eq!(rows[2].3, 25);

        let sum_up: i64 = rows.iter().map(|r| r.1).sum();
        let sum_down: i64 = rows.iter().map(|r| r.2).sum();
        assert_eq!(sum_up, expected_total);
        assert_eq!(sum_down, expected_total * 2);

        // 2. Half-hour timezone (UTC+5:30 = +19800s -> local midnight at 18:30 UTC):
        let ist_offset = 19_800i64;
        let ist_bounds = move |ts: i64| -> (i64, i64) {
            let s = (ts + ist_offset).div_euclid(86400) * 86400 - ist_offset;
            (s, s + 86400)
        };
        let mut conn2 = Connection::open_in_memory().unwrap();
        run_migrations(&conn2).unwrap();
        // Local midnight at `m0`, next local midnight at `m1 = m0 + 86400`.
        // The final UTC hour strictly before `m1` is `m1 - 1800` (18:00 UTC).
        let (m0, m1) = ist_bounds(base);
        let first_hr = m0 + 1800; // 19:00 UTC
        for i in 0..24 {
            let hr = first_hr + i * 3600;
            conn2
                .execute(
                    "INSERT INTO stats_hour
                     (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
                     VALUES (?1, 1, 1, 1, 1, 1, 1, 10, 20, 1)",
                    params![hr],
                )
                .unwrap();
        }
        // At 00:15 IST (`m1 + 900`), `current_hour_start = m1 - 1800` (18:00 UTC is still in progress)
        // so day [m0, m1) must NOT be rolled up yet!
        run_periodic_rollup_and_gc_with_bounds(&mut conn2, m1 + 900, 7, 90, &empty, ist_bounds)
            .unwrap();
        let premature: i64 = conn2
            .query_row(
                "SELECT COUNT(*) FROM stats_day WHERE bucket_ts = ?1",
                [m0],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            premature, 0,
            "half-hour tz day must wait until 18:00 UTC hour completes"
        );

        // At 00:30 IST (`m1 + 1800`), `current_hour_start = m1 + 1800` (19:00 UTC), so all 24 hours roll up cleanly!
        run_periodic_rollup_and_gc_with_bounds(&mut conn2, m1 + 1800, 7, 90, &empty, ist_bounds)
            .unwrap();
        let (up, dn, cc): (i64, i64, i64) = conn2
            .query_row(
                "SELECT up_bytes, down_bytes, conn_count FROM stats_day WHERE bucket_ts = ?1",
                [m0],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((up, dn, cc), (240, 480, 24));
    }
}
