use rustc_hash::FxHashMap;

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
        let bucket_ts = now_ts - (now_ts % 60);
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

    pub fn take_all(
        &mut self,
    ) -> (
        FxHashMap<BucketKey, BucketValue>,
        FxHashMap<AppProcBucketKey, BucketValue>,
        FxHashMap<ProcFactKey, BucketValue>,
    ) {
        (
            std::mem::take(&mut self.buckets),
            std::mem::take(&mut self.proc_buckets),
            std::mem::take(&mut self.proc_fact_buckets),
        )
    }
}
