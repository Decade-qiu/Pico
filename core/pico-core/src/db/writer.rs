use crate::collector::accumulator::{AppProcBucketKey, BucketKey, BucketValue, ProcFactKey};
use crate::db::coverage::CoverageRecorder;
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

pub fn flush_coverage_only(
    conn: &mut Connection,
    coverage: &mut CoverageRecorder,
    session_id: Option<i64>,
    now_ts: i64,
) -> Result<(), String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let receipt = coverage.stage_flush_in_tx(&tx, now_ts)?;
    if let Some(sid) = session_id {
        tx.execute(
            "UPDATE sampling_sessions SET end_ts = ?1 WHERE id = ?2 AND end_ts < ?1",
            params![now_ts, sid],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    coverage.commit_flushed(receipt);
    Ok(())
}

#[cfg(test)]
pub fn flush_minute_buckets(
    conn: &mut Connection,
    buckets: &FxHashMap<BucketKey, BucketValue>,
    proc_buckets: &FxHashMap<AppProcBucketKey, BucketValue>,
    proc_fact_buckets: &FxHashMap<ProcFactKey, BucketValue>,
    session_id: Option<i64>,
    now_ts: i64,
) -> Result<(), String> {
    flush_minute_buckets_with_coverage(
        conn,
        buckets,
        proc_buckets,
        proc_fact_buckets,
        session_id,
        now_ts,
        None,
    )
}

// Only two statement shapes per table. Small tails use the single-row
// statement so variable frame sizes do not evict hot statements from SQLite.
fn upsert<const N: usize>(
    conn: &Connection,
    table: &str,
    keys: &str,
    mut rows: impl ExactSizeIterator<Item = [i64; N]>,
) -> rusqlite::Result<()> {
    const BATCH: usize = 32;
    if rows.len() == 0 {
        return Ok(());
    }
    let values = format!("({})", ["?"; N].join(","));
    let prepare = |count: usize| {
        let sql = format!(
            "INSERT INTO {table} ({keys},up_bytes,down_bytes,conn_count) VALUES {}
             ON CONFLICT({keys}) DO UPDATE SET
                up_bytes=up_bytes+excluded.up_bytes, down_bytes=down_bytes+excluded.down_bytes,
                conn_count=conn_count+excluded.conn_count",
            vec![values.as_str(); count].join(","),
        );
        conn.prepare_cached(&sql)
    };
    if rows.len() >= BATCH {
        let mut statement = prepare(BATCH)?;
        while rows.len() >= BATCH {
            statement.execute(rusqlite::params_from_iter(
                rows.by_ref().take(BATCH).flatten(),
            ))?;
        }
    }
    if rows.len() > 0 {
        let mut statement = prepare(1)?;
        for row in rows {
            statement.execute(rusqlite::params_from_iter(row))?;
        }
    }
    Ok(())
}

pub fn flush_minute_buckets_with_coverage(
    conn: &mut Connection,
    buckets: &FxHashMap<BucketKey, BucketValue>,
    proc_buckets: &FxHashMap<AppProcBucketKey, BucketValue>,
    proc_fact_buckets: &FxHashMap<ProcFactKey, BucketValue>,
    session_id: Option<i64>,
    now_ts: i64,
    coverage: Option<&mut CoverageRecorder>,
) -> Result<(), String> {
    if buckets.is_empty()
        && proc_buckets.is_empty()
        && proc_fact_buckets.is_empty()
        && session_id.is_none()
        && coverage.is_none()
    {
        return Ok(());
    }

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    upsert(
        &tx,
        "stats_minute",
        "bucket_ts,app_id,domain_id,proxy_id,rule_id,client_id,protocol",
        buckets.iter().map(|(k, v)| {
            [
                k.bucket_ts,
                k.dims.app_id.into(),
                k.dims.domain_id.into(),
                k.dims.proxy_id.into(),
                k.dims.rule_id.into(),
                k.dims.client_id.into(),
                k.dims.protocol.into(),
                v.up_bytes as i64,
                v.down_bytes as i64,
                v.conn_count as i64,
            ]
        }),
    )
    .map_err(|e| e.to_string())?;
    upsert(
        &tx,
        "stats_app_process_minute",
        "bucket_ts,app_id,process_id,proxy_type",
        proc_buckets.iter().map(|(k, v)| {
            [
                k.bucket_ts,
                k.app_id.into(),
                k.process_id.into(),
                k.proxy_type.into(),
                v.up_bytes as i64,
                v.down_bytes as i64,
                v.conn_count as i64,
            ]
        }),
    )
    .map_err(|e| e.to_string())?;
    upsert(
        &tx,
        "stats_process_minute",
        "bucket_ts,app_id,process_id,domain_id,proxy_id,rule_id,client_id,protocol",
        proc_fact_buckets.iter().map(|(k, v)| {
            [
                k.bucket_ts,
                k.dims.app_id.into(),
                k.process_id.into(),
                k.dims.domain_id.into(),
                k.dims.proxy_id.into(),
                k.dims.rule_id.into(),
                k.dims.client_id.into(),
                k.dims.protocol.into(),
                v.up_bytes as i64,
                v.down_bytes as i64,
                v.conn_count as i64,
            ]
        }),
    )
    .map_err(|e| e.to_string())?;

    if let Some(sid) = session_id {
        tx.execute(
            "UPDATE sampling_sessions SET end_ts = ?1 WHERE id = ?2 AND end_ts < ?1",
            params![now_ts, sid],
        )
        .map_err(|e| e.to_string())?;
    }

    let cov_receipt = match coverage.as_deref() {
        Some(cov) => Some(cov.stage_flush_in_tx(&tx, now_ts)?),
        None => None,
    };

    tx.commit().map_err(|e| e.to_string())?;

    if let (Some(cov), Some(receipt)) = (coverage, cov_receipt) {
        cov.commit_flushed(receipt);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::flush_minute_buckets;
    use crate::collector::accumulator::{MinuteAccumulator, ResolvedDims};
    use crate::db::migrations::run_migrations;
    use rusqlite::Connection;

    #[test]
    fn batched_upsert_preserves_totals_across_batch_boundaries_and_conflicts() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        run_migrations(&conn).expect("migrations");

        // 70 unique rows exercise 2x 32-row batches plus a 6-row single-statement tail.
        let mut acc = MinuteAccumulator::default();
        let ts = 1_700_000_400;
        for i in 1..=70u32 {
            acc.record(
                ts,
                ResolvedDims {
                    app_id: 1,
                    domain_id: i,
                    proxy_id: 1,
                    rule_id: 1,
                    client_id: 1,
                    protocol: 1,
                },
                i,
                1,
                u64::from(i) * 10,
                u64::from(i) * 20,
                1,
            );
        }
        let (b1, pb1, pfb1) = acc.take_all();
        flush_minute_buckets(&mut conn, &b1, &pb1, &pfb1, None, ts).expect("first flush");
        acc.recycle(b1, pb1, pfb1);

        // Flush a second overlapping wave (33 rows: 1 full batch + 1 tail) to verify ON CONFLICT accumulation.
        for i in 1..=33u32 {
            acc.record(
                ts,
                ResolvedDims {
                    app_id: 1,
                    domain_id: i,
                    proxy_id: 1,
                    rule_id: 1,
                    client_id: 1,
                    protocol: 1,
                },
                i,
                1,
                5,
                7,
                2,
            );
        }
        let (b2, pb2, pfb2) = acc.take_all();
        flush_minute_buckets(&mut conn, &b2, &pb2, &pfb2, None, ts + 5).expect("second flush");

        let expected_up: i64 = (1..=70i64).map(|i| i * 10).sum::<i64>() + 33 * 5;
        let expected_down: i64 = (1..=70i64).map(|i| i * 20).sum::<i64>() + 33 * 7;
        let expected_conns: i64 = 70 + 33 * 2;
        for table in [
            "stats_minute",
            "stats_app_process_minute",
            "stats_process_minute",
        ] {
            let (rows, up, dn, cc): (i64, i64, i64, i64) = conn
                .query_row(
                    &format!(
                        "SELECT COUNT(*), SUM(up_bytes), SUM(down_bytes), SUM(conn_count) FROM {table}"
                    ),
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!(rows, 70, "{table}");
            assert_eq!(
                (up, dn, cc),
                (expected_up, expected_down, expected_conns),
                "{table}"
            );
        }
    }
}
