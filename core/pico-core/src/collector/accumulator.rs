use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResolvedDims {
    pub app_id: u32,
    pub domain_id: u32,
    pub proxy_id: u32,
    pub rule_id: u32,
    pub client_id: u32,
    pub protocol: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BucketKey {
    pub bucket_ts: i64,
    pub dims: ResolvedDims,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcFactKey {
    pub bucket_ts: i64,
    pub dims: ResolvedDims,
    pub process_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AppProcBucketKey {
    pub bucket_ts: i64,
    pub app_id: u32,
    pub process_id: u32,
    pub proxy_type: u8,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BucketValue {
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub conn_count: u64,
}

#[derive(Default)]
pub struct MinuteAccumulator {
    buckets: FxHashMap<BucketKey, BucketValue>,
    proc_buckets: FxHashMap<AppProcBucketKey, BucketValue>,
    proc_fact_buckets: FxHashMap<ProcFactKey, BucketValue>,
    oldest_bucket_ts: Option<i64>,
}

impl MinuteAccumulator {
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        now_ts: i64,
        dims: ResolvedDims,
        process_id: u32,
        proxy_type: u8,
        delta_up: u64,
        delta_down: u64,
        new_conn: u64,
    ) {
        if delta_up == 0 && delta_down == 0 && new_conn == 0 {
            return;
        }
        let bucket_ts = now_ts - now_ts.rem_euclid(60);
        self.oldest_bucket_ts = Some(
            self.oldest_bucket_ts
                .map_or(bucket_ts, |prev| prev.min(bucket_ts)),
        );
        let entry = self
            .buckets
            .entry(BucketKey { bucket_ts, dims })
            .or_default();
        entry.up_bytes += delta_up;
        entry.down_bytes += delta_down;
        entry.conn_count += new_conn;

        let proc_entry = self
            .proc_buckets
            .entry(AppProcBucketKey {
                bucket_ts,
                app_id: dims.app_id,
                process_id,
                proxy_type,
            })
            .or_default();
        proc_entry.up_bytes += delta_up;
        proc_entry.down_bytes += delta_down;
        proc_entry.conn_count += new_conn;

        let proc_fact = self
            .proc_fact_buckets
            .entry(ProcFactKey {
                bucket_ts,
                dims,
                process_id,
            })
            .or_default();
        proc_fact.up_bytes += delta_up;
        proc_fact.down_bytes += delta_down;
        proc_fact.conn_count += new_conn;
    }

    pub fn len(&self) -> usize {
        self.buckets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty() && self.proc_buckets.is_empty() && self.proc_fact_buckets.is_empty()
    }

    pub fn oldest_bucket_ts(&self) -> Option<i64> {
        self.oldest_bucket_ts
    }

    pub fn extend_domain_ids(&self, out: &mut FxHashSet<u32>) {
        for key in self.buckets.keys() {
            out.insert(key.dims.domain_id);
        }
        for key in self.proc_fact_buckets.keys() {
            out.insert(key.dims.domain_id);
        }
    }

    pub fn take_all(
        &mut self,
    ) -> (
        FxHashMap<BucketKey, BucketValue>,
        FxHashMap<AppProcBucketKey, BucketValue>,
        FxHashMap<ProcFactKey, BucketValue>,
    ) {
        self.oldest_bucket_ts = None;
        (
            std::mem::take(&mut self.buckets),
            std::mem::take(&mut self.proc_buckets),
            std::mem::take(&mut self.proc_fact_buckets),
        )
    }

    /// Reuse typical allocations without pinning buffers from a large spike.
    pub fn recycle(
        &mut self,
        mut buckets: FxHashMap<BucketKey, BucketValue>,
        mut procs: FxHashMap<AppProcBucketKey, BucketValue>,
        mut facts: FxHashMap<ProcFactKey, BucketValue>,
    ) {
        debug_assert!(self.is_empty());
        if buckets
            .capacity()
            .max(procs.capacity())
            .max(facts.capacity())
            <= 4096
        {
            buckets.clear();
            procs.clear();
            facts.clear();
            self.buckets = buckets;
            self.proc_buckets = procs;
            self.proc_fact_buckets = facts;
        }
    }

    /// Re-merges buckets taken for a flush that failed (e.g. SQLite lock timeout)
    /// so no bytes or connection counts are lost and the next flush retries cleanly.
    pub fn merge_back(
        &mut self,
        buckets: FxHashMap<BucketKey, BucketValue>,
        proc_buckets: FxHashMap<AppProcBucketKey, BucketValue>,
        proc_fact_buckets: FxHashMap<ProcFactKey, BucketValue>,
    ) {
        for (k, v) in buckets {
            self.oldest_bucket_ts = Some(
                self.oldest_bucket_ts
                    .map_or(k.bucket_ts, |prev| prev.min(k.bucket_ts)),
            );
            let entry = self.buckets.entry(k).or_default();
            entry.up_bytes += v.up_bytes;
            entry.down_bytes += v.down_bytes;
            entry.conn_count += v.conn_count;
        }
        for (k, v) in proc_buckets {
            self.oldest_bucket_ts = Some(
                self.oldest_bucket_ts
                    .map_or(k.bucket_ts, |prev| prev.min(k.bucket_ts)),
            );
            let entry = self.proc_buckets.entry(k).or_default();
            entry.up_bytes += v.up_bytes;
            entry.down_bytes += v.down_bytes;
            entry.conn_count += v.conn_count;
        }
        for (k, v) in proc_fact_buckets {
            self.oldest_bucket_ts = Some(
                self.oldest_bucket_ts
                    .map_or(k.bucket_ts, |prev| prev.min(k.bucket_ts)),
            );
            let entry = self.proc_fact_buckets.entry(k).or_default();
            entry.up_bytes += v.up_bytes;
            entry.down_bytes += v.down_bytes;
            entry.conn_count += v.conn_count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MinuteAccumulator, ResolvedDims};
    use crate::db::migrations::run_migrations;
    use crate::db::writer::flush_minute_buckets;
    use rusqlite::Connection;

    #[test]
    fn merge_back_preserves_bytes_and_conns_across_flush_failure() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        run_migrations(&conn).expect("migrations");

        let dims = ResolvedDims {
            app_id: 1,
            domain_id: 1,
            proxy_id: 1,
            rule_id: 1,
            client_id: 1,
            protocol: 1,
        };
        let mut acc = MinuteAccumulator::default();
        acc.record(1_700_000_010, dims, 10, 1, 100, 500, 1);
        acc.record(1_700_000_020, dims, 10, 1, 50, 250, 0);

        // Simulate SQLite write failure via read-only mode
        conn.execute_batch("PRAGMA query_only = ON;")
            .expect("enable query_only");
        let (b, pb, pfb) = acc.take_all();
        assert!(acc.is_empty());
        let err = flush_minute_buckets(&mut conn, &b, &pb, &pfb, None, 1_700_000_025);
        assert!(err.is_err());

        // Merge back and record more deltas in the same minute before retrying
        acc.merge_back(b, pb, pfb);
        acc.record(1_700_000_030, dims, 10, 1, 25, 125, 1);
        assert!(!acc.is_empty());

        conn.execute_batch("PRAGMA query_only = OFF;")
            .expect("disable query_only");
        let (b2, pb2, pfb2) = acc.take_all();
        flush_minute_buckets(&mut conn, &b2, &pb2, &pfb2, None, 1_700_000_035)
            .expect("retry flush succeeds");

        let (up, down, conns): (i64, i64, i64) = conn
            .query_row(
                "SELECT up_bytes, down_bytes, conn_count FROM stats_minute",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("stats_minute row");
        assert_eq!((up, down, conns), (175, 875, 2));

        let (p_up, p_down, p_conns): (i64, i64, i64) = conn
            .query_row(
                "SELECT up_bytes, down_bytes, conn_count FROM stats_app_process_minute",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("stats_app_process_minute row");
        assert_eq!((p_up, p_down, p_conns), (175, 875, 2));

        let (pf_up, pf_down, pf_conns): (i64, i64, i64) = conn
            .query_row(
                "SELECT up_bytes, down_bytes, conn_count FROM stats_process_minute",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("stats_process_minute row");
        assert_eq!((pf_up, pf_down, pf_conns), (175, 875, 2));
    }
}
