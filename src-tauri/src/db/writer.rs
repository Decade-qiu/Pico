use crate::collector::accumulator::{AppProcBucketKey, BucketKey, BucketValue, ProcFactKey};
use rusqlite::{params, Connection, TransactionBehavior};
use rustc_hash::FxHashMap;

pub fn start_sampling_session(
    conn: &Connection,
    now_ts: i64,
    backend_url: &str,
) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO sampling_sessions (start_ts, end_ts, backend_url) VALUES (?1, ?1, ?2)",
        params![now_ts, backend_url],
    )
    .map_err(|e| e.to_string())?;
    Ok(conn.last_insert_rowid())
}

pub fn flush_minute_buckets(
    conn: &mut Connection,
    buckets: &FxHashMap<BucketKey, BucketValue>,
    proc_buckets: &FxHashMap<AppProcBucketKey, BucketValue>,
    proc_fact_buckets: &FxHashMap<ProcFactKey, BucketValue>,
    session_id: Option<i64>,
    now_ts: i64,
) -> Result<(), String> {
    if buckets.is_empty()
        && proc_buckets.is_empty()
        && proc_fact_buckets.is_empty()
        && session_id.is_none()
    {
        return Ok(());
    }

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    if !buckets.is_empty() {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO stats_minute
                 (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
                 DO UPDATE SET
                   up_bytes = up_bytes + excluded.up_bytes,
                   down_bytes = down_bytes + excluded.down_bytes,
                   conn_count = conn_count + excluded.conn_count",
            )
            .map_err(|e| e.to_string())?;

        for (k, v) in buckets {
            stmt.execute(params![
                k.bucket_ts,
                k.dims.app_id,
                k.dims.domain_id,
                k.dims.proxy_id,
                k.dims.rule_id,
                k.dims.client_id,
                i32::from(k.dims.protocol),
                v.up_bytes as i64,
                v.down_bytes as i64,
                v.conn_count as i64,
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    if !proc_buckets.is_empty() {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO stats_app_process_minute
                 (bucket_ts, app_id, process_id, proxy_type, up_bytes, down_bytes, conn_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(bucket_ts, app_id, process_id, proxy_type)
                 DO UPDATE SET
                   up_bytes = up_bytes + excluded.up_bytes,
                   down_bytes = down_bytes + excluded.down_bytes,
                   conn_count = conn_count + excluded.conn_count",
            )
            .map_err(|e| e.to_string())?;

        for (k, v) in proc_buckets {
            stmt.execute(params![
                k.bucket_ts,
                k.app_id,
                k.process_id,
                i32::from(k.proxy_type),
                v.up_bytes as i64,
                v.down_bytes as i64,
                v.conn_count as i64,
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    if !proc_fact_buckets.is_empty() {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO stats_process_minute
                 (bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol, up_bytes, down_bytes, conn_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol)
                 DO UPDATE SET
                   up_bytes = up_bytes + excluded.up_bytes,
                   down_bytes = down_bytes + excluded.down_bytes,
                   conn_count = conn_count + excluded.conn_count",
            )
            .map_err(|e| e.to_string())?;

        for (k, v) in proc_fact_buckets {
            stmt.execute(params![
                k.bucket_ts,
                k.dims.app_id,
                k.process_id,
                k.dims.domain_id,
                k.dims.proxy_id,
                k.dims.rule_id,
                k.dims.client_id,
                i32::from(k.dims.protocol),
                v.up_bytes as i64,
                v.down_bytes as i64,
                v.conn_count as i64,
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    if let Some(sid) = session_id {
        tx.execute(
            "UPDATE sampling_sessions SET end_ts = ?1 WHERE id = ?2 AND end_ts < ?1",
            params![now_ts, sid],
        )
        .map_err(|e| e.to_string())?;
    }

    tx.commit().map_err(|e| e.to_string())
}
