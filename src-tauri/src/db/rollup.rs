use chrono::{Local, TimeZone};
use rusqlite::{params, Connection};

fn local_day_start_ts(now_ts: i64) -> i64 {
    if let Some(dt) = Local.timestamp_opt(now_ts, 0).single() {
        let naive_midnight = dt.date_naive().and_hms_opt(0, 0, 0).unwrap();
        if let Some(local_mid) = Local.from_local_datetime(&naive_midnight).single() {
            return local_mid.timestamp();
        }
    }
    now_ts - (now_ts % 86400)
}

pub fn run_periodic_rollup_and_gc(
    conn: &mut Connection,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
) -> Result<(), String> {
    let current_hour_start = now_ts - (now_ts % 3600);
    let last_hour_rolled: i64 = conn
        .query_row(
            "SELECT value FROM meta_kv WHERE key = 'last_hourly_rollup_ts'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let tx = conn.transaction().map_err(|e| e.to_string())?;

    // 1. Rollup completed hours from stats_minute -> stats_hour (collapsing subdomains to root_id)
    if current_hour_start > last_hour_rolled {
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
            params![last_hour_rolled, current_hour_start],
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
            params![last_hour_rolled, current_hour_start],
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
            params![last_hour_rolled, current_hour_start],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_hourly_rollup_ts', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![current_hour_start.to_string()],
        )
        .map_err(|e| e.to_string())?;
    }

    // 2. Rollup completed local calendar days from stats_hour -> stats_day
    let today_start = local_day_start_ts(now_ts);
    let last_day_rolled: i64 = tx
        .query_row(
            "SELECT value FROM meta_kv WHERE key = 'last_daily_rollup_ts'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    if today_start > last_day_rolled {
        let tz_offset_sec = Local::now().offset().local_minus_utc() as i64;
        tx.execute(
            "INSERT INTO stats_day
             (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
             SELECT
               (((h.bucket_ts + ?3) / 86400) * 86400 - ?3) AS day_ts,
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
             WHERE h.bucket_ts >= ?1 AND h.bucket_ts < ?2
             GROUP BY day_ts, h.app_id, h.domain_id, h.proxy_id, h.rule_id, h.client_id, h.protocol
             ON CONFLICT(bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
             DO UPDATE SET
               up_bytes = excluded.up_bytes,
               down_bytes = excluded.down_bytes,
               conn_count = excluded.conn_count",
            params![last_day_rolled, today_start, tz_offset_sec],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            "INSERT INTO meta_kv (key, value) VALUES ('last_daily_rollup_ts', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![today_start.to_string()],
        )
        .map_err(|e| e.to_string())?;
    }

    // 3. Prune expired minute & hour buckets + orphan temporary subdomains
    let min_cutoff = now_ts - i64::from(retention_minute_days) * 86400;
    let hr_cutoff = now_ts - i64::from(retention_hour_days) * 86400;

    let deleted_min = tx
        .execute(
            "DELETE FROM stats_minute WHERE bucket_ts < ?1",
            params![min_cutoff],
        )
        .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM stats_hour WHERE bucket_ts < ?1",
        params![hr_cutoff],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM stats_app_process_minute WHERE bucket_ts < ?1",
        params![min_cutoff],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM stats_app_process_hour WHERE bucket_ts < ?1",
        params![hr_cutoff],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM stats_process_minute WHERE bucket_ts < ?1",
        params![min_cutoff],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM stats_process_hour WHERE bucket_ts < ?1",
        params![hr_cutoff],
    )
    .map_err(|e| e.to_string())?;

    if deleted_min > 0 {
        tx.execute(
            "DELETE FROM dim_domains
             WHERE id != root_id
               AND id NOT IN (SELECT DISTINCT domain_id FROM stats_minute)",
            [],
        )
        .map_err(|e| e.to_string())?;
    }

    tx.commit().map_err(|e| e.to_string())
}
