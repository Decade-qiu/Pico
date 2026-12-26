use crate::collector::accumulator::{MinuteAccumulator, ResolvedDims};
use crate::collector::app_resolver::{extract_app_icon_sync, resolve_host_app_meta};
use crate::collector::closed_ring::LiveConnItem;
use crate::collector::normalizer::{
    classify_proxy_chains, encode_protocol, extract_target_and_root, normalize_rule,
};
use crate::collector::second_ring::{SecondDelta, SecondMeta};
use crate::config::AppSettings;
use crate::db::coverage::CoverageRecorder;
use crate::db::dict_cache::{DictCache, LazyDictTx};
use crate::db::rollup::{local_day_bounds, run_periodic_rollup_and_gc};
use crate::db::writer::{
    flush_coverage_only, flush_minute_buckets_with_coverage, start_sampling_session,
};
use crate::macos::tray::{refresh_tray_presentation, refresh_tray_title_only};
use crate::mihomo::models::ConnectionsSnapshot;
use crate::mihomo::stream::build_ws_url;
use crate::state::{AppState, RealtimeWaveTick};
use futures_util::StreamExt;
use rusqlite::{params, Connection};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::connect_async;

const BACKGROUND_FLUSH_INTERVAL_SEC: i64 = 30;

fn connection_settings_changed(prev: &AppSettings, next: &AppSettings) -> bool {
    prev.controller_url != next.controller_url || prev.secret != next.secret
}

struct TrackedConn {
    dims: ResolvedDims,
    meta: Arc<SecondMeta>,
    raw_process: String,
    icon_cache: Option<String>,
    chain_full: String,
    protocol_label: String,
    start_ts: i64,
    last_up: u64,
    last_down: u64,
    cur_up_rate: u64,
    cur_down_rate: u64,
    last_seen_gen: u64,
}

/// Staged new-connection payload accumulated during a single `LazyDictTx` frame.
/// Only committed into `tracked_map`, `accumulator`, `frame_deltas`, and `today_*`
/// AFTER `dict_tx.commit()` succeeds so a rollback never leaks orphan dimension IDs.
struct PendingNewConn {
    id: String,
    dims: ResolvedDims,
    meta: Arc<SecondMeta>,
    raw_process: String,
    icon_cache: Option<String>,
    chain_full: String,
    protocol_label: String,
    upload: u64,
    download: u64,
    icon_job: Option<(String, String)>,
}

struct TodayTotals {
    proxy_up: u64,
    proxy_down: u64,
    direct_up: u64,
    direct_down: u64,
}

impl TodayTotals {
    fn reset(&mut self) {
        self.proxy_up = 0;
        self.proxy_down = 0;
        self.direct_up = 0;
        self.direct_down = 0;
    }

    fn record(&mut self, proxy_type: u8, d_up: u64, d_down: u64) {
        if proxy_type == 1 {
            self.proxy_up += d_up;
            self.proxy_down += d_down;
        } else if proxy_type == 0 {
            self.direct_up += d_up;
            self.direct_down += d_down;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_committed_new_conns(
    pending_new_conns: Vec<PendingNewConn>,
    is_first_frame: bool,
    tick_ts: i64,
    frame_gen: u64,
    tracked_map: &mut FxHashMap<String, TrackedConn>,
    accumulator: &mut MinuteAccumulator,
    frame_deltas: &mut Vec<SecondDelta>,
    frame_up_rate: &mut u64,
    frame_down_rate: &mut u64,
    today: &mut TodayTotals,
    app_rate_agg: &mut FxHashMap<u32, (Arc<SecondMeta>, u64)>,
    recorded_to_accumulator: &mut bool,
    mut on_icon_job: impl FnMut(String, String),
) {
    for pending in pending_new_conns {
        if let Some((app_key, bundle_path)) = pending.icon_job {
            on_icon_job(app_key, bundle_path);
        }

        let (d_up, d_down) = if is_first_frame {
            // Baseline only: do not double-count historical bytes on cold start
            (0, 0)
        } else {
            (pending.upload, pending.download)
        };

        if !is_first_frame {
            accumulator.record(
                tick_ts,
                pending.dims,
                pending.meta.process_id,
                pending.meta.proxy_type,
                d_up,
                d_down,
                1,
            );
            *recorded_to_accumulator = true;
            frame_deltas.push(SecondDelta {
                meta: Arc::clone(&pending.meta),
                up_bytes: d_up,
                down_bytes: d_down,
                conn_count: 1,
            });
            *frame_up_rate += d_up;
            *frame_down_rate += d_down;
            today.record(pending.meta.proxy_type, d_up, d_down);
            if d_up + d_down > 0 {
                let agg = app_rate_agg
                    .entry(pending.dims.app_id)
                    .or_insert_with(|| (Arc::clone(&pending.meta), 0));
                agg.1 += d_up + d_down;
            }
        }

        tracked_map.insert(
            pending.id,
            TrackedConn {
                dims: pending.dims,
                meta: pending.meta,
                raw_process: pending.raw_process,
                icon_cache: pending.icon_cache,
                chain_full: pending.chain_full,
                protocol_label: pending.protocol_label,
                start_ts: tick_ts,
                last_up: pending.upload,
                last_down: pending.download,
                cur_up_rate: d_up,
                cur_down_rate: d_down,
                last_seen_gen: frame_gen,
            },
        );
    }
}

fn sync_live_coverage(state: &AppState, coverage: &CoverageRecorder) {
    *state.live_coverage.write() = coverage.export_snapshot();
}

fn try_flush_accumulator(
    accumulator: &mut MinuteAccumulator,
    coverage: &mut CoverageRecorder,
    db_conn: &mut Connection,
    session_id: Option<i64>,
    now_ts: i64,
    state: &AppState,
) -> Result<bool, String> {
    if accumulator.is_empty() {
        state
            .accumulator_has_pending
            .store(false, Ordering::Release);
        state
            .accumulator_oldest_bucket_ts
            .store(i64::MAX, Ordering::Release);
        return Ok(false);
    }
    let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
    match flush_minute_buckets_with_coverage(
        db_conn,
        &buckets,
        &proc_buckets,
        &proc_fact_buckets,
        session_id,
        now_ts,
        Some(coverage),
    ) {
        Ok(()) => {
            state
                .accumulator_has_pending
                .store(false, Ordering::Release);
            state
                .accumulator_oldest_bucket_ts
                .store(i64::MAX, Ordering::Release);
            sync_live_coverage(state, coverage);
            Ok(true)
        }
        Err(e) => {
            accumulator.merge_back(buckets, proc_buckets, proc_fact_buckets);
            state.accumulator_has_pending.store(true, Ordering::Release);
            if let Some(oldest) = accumulator.oldest_bucket_ts() {
                state
                    .accumulator_oldest_bucket_ts
                    .store(oldest, Ordering::Release);
            }
            Err(e)
        }
    }
}

/// Flushes both minute buckets and coverage state transitions on explicit lifecycle boundaries
/// (pause, disconnect, reconnect, shutdown) without adding any periodic idle writes.
fn flush_on_state_transition(
    accumulator: &mut MinuteAccumulator,
    coverage: &mut CoverageRecorder,
    db_conn: &mut Connection,
    session_id: Option<i64>,
    now_ts: i64,
    state: &AppState,
) -> Result<bool, String> {
    if !accumulator.is_empty() {
        return try_flush_accumulator(accumulator, coverage, db_conn, session_id, now_ts, state);
    }
    if coverage.has_unflushed_transitions() || coverage.open_is_active() {
        flush_coverage_only(db_conn, coverage, session_id, now_ts)?;
        sync_live_coverage(state, coverage);
        return Ok(true);
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn handle_flush_requests(
    first: Option<oneshot::Sender<()>>,
    flush_req_rx: &mut mpsc::UnboundedReceiver<Option<oneshot::Sender<()>>>,
    accumulator: &mut MinuteAccumulator,
    coverage: &mut CoverageRecorder,
    db_conn: &mut Connection,
    session_id: Option<i64>,
    state: &AppState,
    last_flush_ts: &mut i64,
) {
    let mut waiters = Vec::new();
    if let Some(tx) = first {
        waiters.push(tx);
    }
    while let Ok(more) = flush_req_rx.try_recv() {
        if let Some(tx) = more {
            waiters.push(tx);
        }
    }

    let now = chrono::Utc::now().timestamp();
    match try_flush_accumulator(accumulator, coverage, db_conn, session_id, now, state) {
        Ok(flushed) => {
            if flushed {
                *last_flush_ts = now;
            }
        }
        Err(e) => {
            eprintln!("[pico] failed to flush minute buckets on request: {e}");
        }
    }

    for tx in waiters {
        let _ = tx.send(());
    }
}

fn collect_protected_domains(
    tracked_map: Option<&FxHashMap<String, TrackedConn>>,
    accumulator: &MinuteAccumulator,
) -> FxHashSet<u32> {
    let mut protected = FxHashSet::default();
    if let Some(map) = tracked_map {
        for c in map.values() {
            protected.insert(c.dims.domain_id);
        }
    }
    accumulator.extend_domain_ids(&mut protected);
    protected
}

#[allow(clippy::too_many_arguments)]
fn run_rollup_cycle(
    accumulator: &mut MinuteAccumulator,
    coverage: &mut CoverageRecorder,
    db_conn: &mut Connection,
    dict_cache: &mut DictCache,
    dict_cache_dirty: &mut bool,
    tracked_map: Option<&FxHashMap<String, TrackedConn>>,
    session_id: Option<i64>,
    now_ts: i64,
    retention_minute_days: u32,
    retention_hour_days: u32,
    state: &AppState,
    last_flush_ts: &mut i64,
    last_rollup_ts: &mut i64,
) {
    match try_flush_accumulator(accumulator, coverage, db_conn, session_id, now_ts, state) {
        Ok(flushed) => {
            if flushed {
                *last_flush_ts = now_ts;
            }
        }
        Err(e) => {
            // Do not run rollup/GC while unflushed minute buckets remain in memory,
            // otherwise completed hours could advance past unflushed data and drop it.
            eprintln!("[pico] failed to flush buckets before rollup (deferring rollup): {e}");
            return;
        }
    }

    let protected_domains = collect_protected_domains(tracked_map, accumulator);
    match run_periodic_rollup_and_gc(
        db_conn,
        now_ts,
        retention_minute_days,
        retention_hour_days,
        &protected_domains,
    ) {
        Ok(res) => {
            if res.deleted_domains > 0 {
                if let Err(e) = dict_cache.reload_domains(db_conn) {
                    eprintln!("[pico] failed to reload domain cache after GC: {e}");
                    *dict_cache_dirty = true;
                }
            }
            *last_rollup_ts = now_ts;
        }
        Err(e) => {
            eprintln!("[pico] periodic rollup/gc failed: {e}");
        }
    }
}

fn build_active_conn_items(tracked_map: &FxHashMap<String, TrackedConn>) -> Vec<LiveConnItem> {
    tracked_map
        .iter()
        .map(|(id, c)| LiveConnItem {
            id: id.clone(),
            app_name: c.meta.app_name.clone(),
            raw_process: c.raw_process.clone(),
            icon_cache: c.icon_cache.clone(),
            target: c.meta.domain.clone(),
            rule: c.meta.rule_full.clone(),
            exit_node: c.meta.exit_node.clone(),
            chain: c.chain_full.clone(),
            is_proxy: c.meta.proxy_type == 1,
            protocol: c.protocol_label.clone(),
            up_rate: c.cur_up_rate,
            down_rate: c.cur_down_rate,
            up_bytes: c.last_up,
            down_bytes: c.last_down,
            start_ts: c.start_ts,
            closed_ts: None,
        })
        .collect()
}

fn query_today_totals(conn: &Connection, today_start: i64) -> TodayTotals {
    conn.query_row(
        "SELECT
           COALESCE(SUM(CASE WHEN p.proxy_type = 1 THEN m.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 1 THEN m.down_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 0 THEN m.up_bytes ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.proxy_type = 0 THEN m.down_bytes ELSE 0 END), 0)
         FROM stats_minute m
         JOIN dim_proxies p ON m.proxy_id = p.id
         WHERE m.bucket_ts >= ?1",
        params![today_start],
        |r| {
            Ok(TodayTotals {
                proxy_up: r.get::<_, i64>(0)? as u64,
                proxy_down: r.get::<_, i64>(1)? as u64,
                direct_up: r.get::<_, i64>(2)? as u64,
                direct_down: r.get::<_, i64>(3)? as u64,
            })
        },
    )
    .unwrap_or(TodayTotals {
        proxy_up: 0,
        proxy_down: 0,
        direct_up: 0,
        direct_down: 0,
    })
}

pub fn spawn_collector_loop(app_handle: AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let mut flush_req_rx = match state.flush_req_rx.lock().take() {
            Some(rx) => rx,
            None => {
                eprintln!("[pico] collector loop already started");
                let _ = state.flush_done_tx.send(true);
                return;
            }
        };
        let mut conn_snapshot_req_rx = match state.conn_snapshot_req_rx.lock().take() {
            Some(rx) => rx,
            None => {
                eprintln!("[pico] collector conn snapshot channel already taken");
                let _ = state.flush_done_tx.send(true);
                return;
            }
        };
        let mut db_conn = match crate::db::open_writer_connection(&state.db_path) {
            Ok(conn) => conn,
            Err(e) => {
                eprintln!("[pico] failed to open writer SQLite DB: {e}");
                let _ = state.flush_done_tx.send(true);
                return;
            }
        };
        let mut dict_cache = match DictCache::load(&db_conn) {
            Ok(cache) => cache,
            Err(e) => {
                eprintln!("[pico] failed to load DictCache: {e}");
                let _ = state.flush_done_tx.send(true);
                return;
            }
        };
        let mut dict_cache_dirty = false;
        {
            state.runtime.write().app_icons = dict_cache.all_app_icons();
        }

        let mut settings_rx = state.settings_tx.subscribe();
        let mut shutdown_rx = state.shutdown_tx.subscribe();
        let (icon_tx, mut icon_rx) = mpsc::unbounded_channel::<(String, String)>();
        let mut icon_attempted_keys: FxHashSet<String> = FxHashSet::default();
        let mut seen_icon_epoch = state.icon_cache_epoch.load(Ordering::Relaxed);
        let mut accumulator = MinuteAccumulator::default();
        let mut coverage = CoverageRecorder::default();
        let mut backoff_ms = 1000u64;
        let mut last_ws_err_logged = false;

        let init_now = chrono::Utc::now().timestamp();
        let (mut current_day_start, mut next_day_start) = local_day_bounds(init_now);
        let mut today = query_today_totals(&db_conn, current_day_start);
        let mut last_rollup_ts = 0i64;
        let mut last_flush_ts = init_now;

        loop {
            if *shutdown_rx.borrow() {
                let now = chrono::Utc::now().timestamp();
                coverage.on_shutdown(now);
                sync_live_coverage(&state, &coverage);
                if let Err(e) = flush_on_state_transition(
                    &mut accumulator,
                    &mut coverage,
                    &mut db_conn,
                    None,
                    now,
                    &state,
                ) {
                    eprintln!("[pico] failed to flush buckets on shutdown: {e}");
                }
                let _ = state.flush_done_tx.send(true);
                return;
            }

            let cfg = settings_rx.borrow_and_update().clone();
            let now_ts = chrono::Utc::now().timestamp();

            if now_ts - last_rollup_ts >= 1800 {
                run_rollup_cycle(
                    &mut accumulator,
                    &mut coverage,
                    &mut db_conn,
                    &mut dict_cache,
                    &mut dict_cache_dirty,
                    None,
                    None,
                    now_ts,
                    cfg.retention_minute_days,
                    cfg.retention_hour_days,
                    &state,
                    &mut last_flush_ts,
                    &mut last_rollup_ts,
                );
            }

            // Probe /configs once on connect to detect mode & find-process-mode
            let (initial_mode, find_process_off) = match state
                .rest_client
                .fetch_configs(&cfg.controller_url, &cfg.secret)
                .await
            {
                Ok(c) => {
                    let mode = match c.mode.trim().to_ascii_lowercase().as_str() {
                        "global" => "Global".to_string(),
                        "direct" => "Direct".to_string(),
                        "rule" | "" => "Rule".to_string(),
                        _ => c.mode,
                    };
                    let fp_off = c.find_process_mode.eq_ignore_ascii_case("off");
                    (mode, fp_off)
                }
                Err(_) => ("Rule".to_string(), false),
            };
            *state.backend_mode.write() = initial_mode;

            let ws_url = match build_ws_url(&cfg.controller_url, "connections", &cfg.secret) {
                Ok(url) => url,
                Err(e) => {
                    eprintln!(
                        "[pico] invalid controller URL '{}': {e}",
                        cfg.controller_url
                    );
                    let disc_ts = chrono::Utc::now().timestamp();
                    coverage.on_disconnected(disc_ts, "invalid_controller");
                    sync_live_coverage(&state, &coverage);
                    let _ = flush_on_state_transition(
                        &mut accumulator,
                        &mut coverage,
                        &mut db_conn,
                        None,
                        disc_ts,
                        &state,
                    );
                    let sleep = tokio::time::sleep(Duration::from_secs(3));
                    tokio::pin!(sleep);
                    loop {
                        tokio::select! {
                            _ = &mut sleep => break,
                            Some(reply_tx) = conn_snapshot_req_rx.recv() => {
                                drop(reply_tx);
                            }
                            Some(first_req) = flush_req_rx.recv() => {
                                handle_flush_requests(
                                    first_req,
                                    &mut flush_req_rx,
                                    &mut accumulator,
                                    &mut coverage,
                                    &mut db_conn,
                                    None,
                                    &state,
                                    &mut last_flush_ts,
                                );
                            }
                            _ = settings_rx.changed() => {
                                let next_cfg = settings_rx.borrow_and_update().clone();
                                if connection_settings_changed(&cfg, &next_cfg) {
                                    break;
                                }
                            }
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    let now = chrono::Utc::now().timestamp();
                                    coverage.on_shutdown(now);
                                    sync_live_coverage(&state, &coverage);
                                    if let Err(fe) = flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, None, now, &state) {
                                        eprintln!("[pico] failed to flush buckets on shutdown: {fe}");
                                    }
                                    let _ = state.flush_done_tx.send(true);
                                    return;
                                }
                            }
                        }
                    }
                    continue;
                }
            };

            let ws_stream = match connect_async(&ws_url).await {
                Ok((stream, _)) => {
                    backoff_ms = 1000;
                    last_ws_err_logged = false;
                    stream
                }
                Err(e) => {
                    if !last_ws_err_logged {
                        eprintln!(
                            "[pico] Mihomo WebSocket connect failed ({}): {e}",
                            cfg.controller_url
                        );
                        last_ws_err_logged = true;
                    }
                    let disc_ts = chrono::Utc::now().timestamp();
                    coverage.on_disconnected(disc_ts, "connect_failed");
                    sync_live_coverage(&state, &coverage);
                    let _ = flush_on_state_transition(
                        &mut accumulator,
                        &mut coverage,
                        &mut db_conn,
                        None,
                        disc_ts,
                        &state,
                    );
                    mark_disconnected(&app_handle, &state);
                    let sleep = tokio::time::sleep(Duration::from_millis(backoff_ms));
                    tokio::pin!(sleep);
                    loop {
                        tokio::select! {
                            _ = &mut sleep => break,
                            Some(reply_tx) = conn_snapshot_req_rx.recv() => {
                                drop(reply_tx);
                            }
                            Some(first_req) = flush_req_rx.recv() => {
                                handle_flush_requests(
                                    first_req,
                                    &mut flush_req_rx,
                                    &mut accumulator,
                                    &mut coverage,
                                    &mut db_conn,
                                    None,
                                    &state,
                                    &mut last_flush_ts,
                                );
                            }
                            _ = settings_rx.changed() => {
                                let next_cfg = settings_rx.borrow_and_update().clone();
                                if connection_settings_changed(&cfg, &next_cfg) {
                                    backoff_ms = 500;
                                    last_ws_err_logged = false;
                                    break;
                                }
                            }
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    let now = chrono::Utc::now().timestamp();
                                    coverage.on_shutdown(now);
                                    sync_live_coverage(&state, &coverage);
                                    if let Err(fe) = flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, None, now, &state) {
                                        eprintln!("[pico] failed to flush buckets on shutdown: {fe}");
                                    }
                                    let _ = state.flush_done_tx.send(true);
                                    return;
                                }
                            }
                        }
                    }
                    backoff_ms = (backoff_ms * 2).min(15_000);
                    continue;
                }
            };

            let connect_ts = chrono::Utc::now().timestamp();
            state.invalidate_switch_check_on_reconnect();
            let session_id = match start_sampling_session(&db_conn, connect_ts, &cfg.controller_url)
            {
                Ok(id) => Some(id),
                Err(e) => {
                    eprintln!("[pico] failed to start sampling session: {e}");
                    None
                }
            };
            let (_, mut read) = ws_stream.split();

            let mut tracked_map: FxHashMap<String, TrackedConn> = FxHashMap::default();
            let mut frame_gen: u64 = 0;
            let mut is_first_frame = true;
            let mut was_paused = false;
            if accumulator.is_empty() {
                last_flush_ts = connect_ts;
            }
            let mut last_tray_ts = 0i64;

            // Check wall-clock elapsed time every 60s so rollup still fires cleanly
            // during long-lived WS connections and after macOS sleep/wake.
            let mut rollup_check_interval = tokio::time::interval(Duration::from_secs(60));
            rollup_check_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            rollup_check_interval.tick().await;

            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            let now = chrono::Utc::now().timestamp();
                            coverage.on_shutdown(now);
                            sync_live_coverage(&state, &coverage);
                            if let Err(e) = flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, session_id, now, &state) {
                                eprintln!("[pico] failed to flush buckets on shutdown: {e}");
                            }
                            let _ = state.flush_done_tx.send(true);
                            return;
                        }
                    }
                    _ = settings_rx.changed() => {
                        let next_cfg = settings_rx.borrow_and_update().clone();
                        if !connection_settings_changed(&cfg, &next_cfg) {
                            continue;
                        }
                        let now = chrono::Utc::now().timestamp();
                        state.invalidate_switch_check_on_reconnect();
                        coverage.on_disconnected(now, "settings_changed");
                        sync_live_coverage(&state, &coverage);
                        match flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, session_id, now, &state) {
                            Ok(flushed) => {
                                if flushed {
                                    last_flush_ts = now;
                                }
                            }
                            Err(e) => {
                                eprintln!("[pico] failed to flush buckets on settings change: {e}");
                            }
                        }
                        break;
                    }
                    Some(first_req) = flush_req_rx.recv() => {
                        handle_flush_requests(
                            first_req,
                            &mut flush_req_rx,
                            &mut accumulator,
                            &mut coverage,
                            &mut db_conn,
                            session_id,
                            &state,
                            &mut last_flush_ts,
                        );
                    }
                    Some(reply_tx) = conn_snapshot_req_rx.recv() => {
                        let items = build_active_conn_items(&tracked_map);
                        let _ = reply_tx.send(items);
                    }
                    _ = state.conn_snapshot_notify.notified() => {
                        if !state.conn_subs.read().is_empty() {
                            {
                                let mut rt = state.runtime.write();
                                rt.active_conns = build_active_conn_items(&tracked_map);
                                rt.active_conns_fresh = true;
                            }
                            dispatch_conn_streams(&state);
                        }
                    }
                    _ = rollup_check_interval.tick() => {
                        let now = chrono::Utc::now().timestamp();
                        if now - last_rollup_ts >= 1800 {
                            let cur_cfg = state.settings.read().clone();
                            run_rollup_cycle(
                                &mut accumulator,
                                &mut coverage,
                                &mut db_conn,
                                &mut dict_cache,
                                &mut dict_cache_dirty,
                                Some(&tracked_map),
                                session_id,
                                now,
                                cur_cfg.retention_minute_days,
                                cur_cfg.retention_hour_days,
                                &state,
                                &mut last_flush_ts,
                                &mut last_rollup_ts,
                            );
                        }
                    }
                    Some((app_key, cache_name)) = icon_rx.recv() => {
                        match dict_cache.update_app_icon(&db_conn, &app_key, &cache_name) {
                            Ok(Some(app_id)) => {
                                state.runtime.write().app_icons.insert(app_id, cache_name.clone());
                                for tracked in tracked_map.values_mut() {
                                    if tracked.dims.app_id == app_id {
                                        tracked.icon_cache = Some(cache_name.clone());
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                eprintln!("[pico] failed to persist icon cache for '{app_key}': {e}");
                            }
                        }
                    }
                    msg_opt = read.next() => {
                        let msg = match msg_opt {
                            Some(Ok(m)) => m,
                            Some(Err(e)) => {
                                eprintln!("[pico] Mihomo WebSocket stream error: {e}");
                                let now = chrono::Utc::now().timestamp();
                                coverage.on_disconnected(now, "ws_error");
                                sync_live_coverage(&state, &coverage);
                                match flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, session_id, now, &state) {
                                    Ok(flushed) => {
                                        if flushed {
                                            last_flush_ts = now;
                                        }
                                    }
                                    Err(fe) => {
                                        eprintln!("[pico] failed to flush buckets on WS error: {fe}");
                                    }
                                }
                                mark_disconnected(&app_handle, &state);
                                break;
                            }
                            None => {
                                eprintln!("[pico] Mihomo WebSocket stream closed by remote");
                                let now = chrono::Utc::now().timestamp();
                                coverage.on_disconnected(now, "ws_closed");
                                sync_live_coverage(&state, &coverage);
                                match flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, session_id, now, &state) {
                                    Ok(flushed) => {
                                        if flushed {
                                            last_flush_ts = now;
                                        }
                                    }
                                    Err(fe) => {
                                        eprintln!("[pico] failed to flush buckets on WS close: {fe}");
                                    }
                                }
                                mark_disconnected(&app_handle, &state);
                                break;
                            }
                        };

                        if !msg.is_text() && !msg.is_binary() {
                            continue;
                        }
                        if state.paused.load(Ordering::Relaxed) {
                            if !was_paused {
                                was_paused = true;
                                let now = chrono::Utc::now().timestamp();
                                coverage.on_paused(now);
                                sync_live_coverage(&state, &coverage);
                                match flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, session_id, now, &state) {
                                    Ok(flushed) => {
                                        if flushed {
                                            last_flush_ts = now;
                                        }
                                    }
                                    Err(e) => {
                                        eprintln!("[pico] failed to flush minute buckets on pause: {e}");
                                    }
                                }
                                for tracked in tracked_map.values_mut() {
                                    tracked.cur_up_rate = 0;
                                    tracked.cur_down_rate = 0;
                                }
                                {
                                    let mut rt = state.runtime.write();
                                    rt.latest_tick.up_rate = 0;
                                    rt.latest_tick.down_rate = 0;
                                    rt.top_live_apps.clear();
                                    for item in &mut rt.active_conns {
                                        item.up_rate = 0;
                                        item.down_rate = 0;
                                    }
                                }
                                let tick = state.runtime.read().latest_tick.clone();
                                dispatch_channel_streams(&state, &tick);
                            }
                            continue;
                        }
                        if was_paused {
                            was_paused = false;
                            is_first_frame = true;
                            tracked_map.clear();
                            let resume_ts = chrono::Utc::now().timestamp();
                            coverage.on_resumed(resume_ts);
                            sync_live_coverage(&state, &coverage);
                        }

                        let payload = msg.into_data();
                        let Ok(snapshot) = serde_json::from_slice::<ConnectionsSnapshot<'_>>(&payload) else {
                            continue;
                        };

                        let tick_ts = chrono::Utc::now().timestamp();
                        let cov_transitioned = coverage.on_valid_frame(tick_ts);
                        state
                            .live_coverage_last_frame_ts
                            .store(tick_ts, Ordering::Release);
                        if cov_transitioned {
                            sync_live_coverage(&state, &coverage);
                        }
                        if tick_ts >= next_day_start || tick_ts < current_day_start {
                            let (new_start, new_next) = local_day_bounds(tick_ts);
                            if new_start != current_day_start {
                                current_day_start = new_start;
                                today.reset();
                            }
                            next_day_start = new_next;
                        }

                        let cur_icon_epoch = state.icon_cache_epoch.load(Ordering::Relaxed);
                        if cur_icon_epoch != seen_icon_epoch {
                            seen_icon_epoch = cur_icon_epoch;
                            icon_attempted_keys.clear();
                            dict_cache.clear_all_icons();
                            state.runtime.write().app_icons.clear();
                            for tracked in tracked_map.values_mut() {
                                tracked.icon_cache = None;
                            }
                        }

                        if dict_cache_dirty {
                            match DictCache::load(&db_conn) {
                                Ok(reloaded) => {
                                    dict_cache = reloaded;
                                    dict_cache_dirty = false;
                                }
                                Err(e) => {
                                    eprintln!("[pico] failed to reload dirty DictCache: {e}");
                                }
                            }
                        }

                        frame_gen = frame_gen.wrapping_add(1);
                        let mut frame_up_rate = 0u64;
                        let mut frame_down_rate = 0u64;
                        let mut frame_deltas: Vec<SecondDelta> = Vec::new();
                        let mut app_rate_agg: FxHashMap<u32, (Arc<SecondMeta>, u64)> = FxHashMap::default();
                        let mut recorded_to_accumulator = false;
                        let mut dict_resolution_err = false;
                        let core_memory_bytes = snapshot.memory.unwrap_or(0);

                        if let Some(entries) = snapshot.connections {
                            let mut dict_tx = LazyDictTx::new(&db_conn);
                            let mut pending_new_conns: Vec<PendingNewConn> = Vec::new();

                            for entry in entries {
                                if let Some(tracked) = tracked_map.get_mut(entry.id.as_ref()) {
                                    // Fast path: 0 metadata/chains JSON parsing, 0 String clones, 0 dict queries
                                    tracked.last_seen_gen = frame_gen;
                                    let d_up = entry.upload.saturating_sub(tracked.last_up);
                                    let d_down = entry.download.saturating_sub(tracked.last_down);
                                    tracked.last_up = entry.upload;
                                    tracked.last_down = entry.download;
                                    tracked.cur_up_rate = d_up;
                                    tracked.cur_down_rate = d_down;

                                    if !is_first_frame && (d_up > 0 || d_down > 0) {
                                        accumulator.record(
                                            tick_ts,
                                            tracked.dims,
                                            tracked.meta.process_id,
                                            tracked.meta.proxy_type,
                                            d_up,
                                            d_down,
                                            0,
                                        );
                                        recorded_to_accumulator = true;
                                        frame_deltas.push(SecondDelta {
                                            meta: Arc::clone(&tracked.meta),
                                            up_bytes: d_up,
                                            down_bytes: d_down,
                                            conn_count: 0,
                                        });
                                        frame_up_rate += d_up;
                                        frame_down_rate += d_down;
                                        today.record(tracked.meta.proxy_type, d_up, d_down);
                                        let agg = app_rate_agg
                                            .entry(tracked.dims.app_id)
                                            .or_insert_with(|| (Arc::clone(&tracked.meta), 0));
                                        agg.1 += d_up + d_down;
                                    }
                                } else {
                                    if dict_cache_dirty {
                                        dict_resolution_err = true;
                                        continue;
                                    }

                                    // First sight of this connection: lazily parse metadata & chains RawValues
                                    let metadata = entry.parse_metadata();
                                    let chains = entry.parse_chains();

                                    let resolved_app = resolve_host_app_meta(
                                        &metadata.process,
                                        &metadata.process_path,
                                    );
                                    let Ok(app_meta) = dict_cache.get_or_insert_app(
                                        &mut dict_tx,
                                        &resolved_app.app_key,
                                        &resolved_app.display_name,
                                        resolved_app.bundle_id.as_deref(),
                                        resolved_app.bundle_path.as_deref(),
                                        None,
                                    ) else {
                                        dict_resolution_err = true;
                                        continue;
                                    };

                                    let needs_icon_extract = match app_meta.icon_cache.as_deref() {
                                        None => true,
                                        Some(name) => !name.starts_with("v2_"),
                                    };
                                    let icon_job = if needs_icon_extract {
                                        resolved_app
                                            .bundle_path
                                            .as_ref()
                                            .filter(|p| p.ends_with(".app"))
                                            .filter(|_| !icon_attempted_keys.contains(&resolved_app.app_key))
                                            .map(|bp| (resolved_app.app_key.clone(), bp.clone()))
                                    } else {
                                        None
                                    };

                                    let proc_label = if !metadata.process.trim().is_empty() {
                                        metadata.process.trim()
                                    } else {
                                        app_meta.display_name.as_str()
                                    };
                                    let Ok(process_id) = dict_cache.get_or_insert_process(
                                        &mut dict_tx,
                                        app_meta.id,
                                        proc_label,
                                    ) else {
                                        dict_resolution_err = true;
                                        continue;
                                    };

                                    let (domain, root_domain, is_ip) =
                                        extract_target_and_root(&metadata);
                                    let Ok(domain_id) = dict_cache.get_or_insert_domain(
                                        &mut dict_tx,
                                        &domain,
                                        &root_domain,
                                        is_ip,
                                    ) else {
                                        dict_resolution_err = true;
                                        continue;
                                    };

                                    let (exit_node, entry_group, chain_full, proxy_type) =
                                        classify_proxy_chains(&chains);
                                    let Ok(proxy_id) = dict_cache.get_or_insert_proxy(
                                        &mut dict_tx,
                                        &chain_full,
                                        &exit_node,
                                        &entry_group,
                                        proxy_type,
                                    ) else {
                                        dict_resolution_err = true;
                                        continue;
                                    };

                                    let (rule_full, rule_type, rule_payload) =
                                        normalize_rule(entry.rule.as_ref(), entry.rule_payload.as_ref());
                                    let Ok(rule_id) = dict_cache.get_or_insert_rule(
                                        &mut dict_tx,
                                        &rule_full,
                                        &rule_type,
                                        &rule_payload,
                                    ) else {
                                        dict_resolution_err = true;
                                        continue;
                                    };

                                    let Ok(client_id) = dict_cache
                                        .get_or_insert_client(&mut dict_tx, &metadata.source_ip)
                                    else {
                                        dict_resolution_err = true;
                                        continue;
                                    };

                                    let protocol = encode_protocol(&metadata.network);
                                    let dims = ResolvedDims {
                                        app_id: app_meta.id,
                                        domain_id,
                                        proxy_id,
                                        rule_id,
                                        client_id,
                                        protocol,
                                    };

                                    let process_name = proc_label.to_string();
                                    let second_meta = Arc::new(SecondMeta {
                                        app_id: app_meta.id,
                                        app_key: resolved_app.app_key,
                                        app_name: app_meta.display_name,
                                        process_id,
                                        process_name,
                                        domain_id,
                                        domain,
                                        root_domain,
                                        is_ip,
                                        proxy_id,
                                        exit_node,
                                        entry_group,
                                        chain_full: chain_full.clone(),
                                        proxy_type,
                                        rule_id,
                                        rule_full,
                                        rule_type,
                                        protocol,
                                    });

                                    pending_new_conns.push(PendingNewConn {
                                        id: entry.id.into_owned(),
                                        dims,
                                        meta: second_meta,
                                        raw_process: metadata.process,
                                        icon_cache: app_meta.icon_cache,
                                        chain_full,
                                        protocol_label: metadata.network.to_ascii_uppercase(),
                                        upload: entry.upload,
                                        download: entry.download,
                                        icon_job,
                                    });
                                }
                            }

                            match dict_tx.commit() {
                                Ok(()) => {
                                    let icons_dir_root = &state.icons_dir;
                                    apply_committed_new_conns(
                                        pending_new_conns,
                                        is_first_frame,
                                        tick_ts,
                                        frame_gen,
                                        &mut tracked_map,
                                        &mut accumulator,
                                        &mut frame_deltas,
                                        &mut frame_up_rate,
                                        &mut frame_down_rate,
                                        &mut today,
                                        &mut app_rate_agg,
                                        &mut recorded_to_accumulator,
                                        |app_key, bundle_path| {
                                            if icon_attempted_keys.insert(app_key.clone()) {
                                                let icons_dir = icons_dir_root.clone();
                                                let tx = icon_tx.clone();
                                                tokio::task::spawn_blocking(move || {
                                                    if let Some(cache_name) =
                                                        extract_app_icon_sync(&bundle_path, &icons_dir)
                                                    {
                                                        let _ = tx.send((app_key, cache_name));
                                                    }
                                                });
                                            }
                                        },
                                    );
                                }
                                Err(e) => {
                                    dict_resolution_err = true;
                                    eprintln!("[pico] failed to commit dict cache transaction: {e}");
                                    drop(pending_new_conns);
                                    match DictCache::load(&db_conn) {
                                        Ok(reloaded) => {
                                            dict_cache = reloaded;
                                            dict_cache_dirty = false;
                                        }
                                        Err(re) => {
                                            eprintln!("[pico] failed to reload DictCache after rollback: {re}");
                                            dict_cache_dirty = true;
                                        }
                                    }
                                }
                            }
                        }

                        if recorded_to_accumulator {
                            state.accumulator_has_pending.store(true, Ordering::Release);
                            if let Some(oldest) = accumulator.oldest_bucket_ts() {
                                state
                                    .accumulator_oldest_bucket_ts
                                    .store(oldest, Ordering::Release);
                            }
                        }
                        if is_first_frame && !dict_resolution_err {
                            is_first_frame = false;
                        }

                        // Only collect IDs for connections that actually disappeared this frame
                        let mut closed_ids: Vec<String> = Vec::new();
                        for (id, c) in &tracked_map {
                            if c.last_seen_gen != frame_gen {
                                closed_ids.push(id.clone());
                            }
                        }

                        let mut top_apps_ranked: Vec<(Arc<SecondMeta>, u64)> =
                            app_rate_agg.into_values().collect();
                        top_apps_ranked.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));
                        top_apps_ranked.truncate(3);
                        let top_apps_vec: Vec<(String, u64)> = top_apps_ranked
                            .into_iter()
                            .map(|(meta, rate)| (meta.app_name.clone(), rate))
                            .collect();

                        let current_mode = state.backend_mode.read().clone();
                        let wave_tick = RealtimeWaveTick {
                            ts: tick_ts,
                            up_rate: frame_up_rate,
                            down_rate: frame_down_rate,
                            today_proxy_up: today.proxy_up,
                            today_proxy_down: today.proxy_down,
                            today_direct_up: today.direct_up,
                            today_direct_down: today.direct_down,
                            active_conns: tracked_map.len().saturating_sub(closed_ids.len()),
                            core_memory_bytes,
                            connected: true,
                            backend_mode: current_mode,
                            find_process_off,
                        };

                        let has_conn_subs = !state.conn_subs.read().is_empty();
                        {
                            let mut rt = state.runtime.write();
                            for cid in closed_ids {
                                if let Some(c) = tracked_map.remove(&cid) {
                                    rt.closed_ring.push(LiveConnItem {
                                        id: cid,
                                        app_name: c.meta.app_name.clone(),
                                        raw_process: c.raw_process,
                                        icon_cache: c.icon_cache,
                                        target: c.meta.domain.clone(),
                                        rule: c.meta.rule_full.clone(),
                                        exit_node: c.meta.exit_node.clone(),
                                        chain: c.chain_full,
                                        is_proxy: c.meta.proxy_type == 1,
                                        protocol: c.protocol_label,
                                        up_rate: 0,
                                        down_rate: 0,
                                        up_bytes: c.last_up,
                                        down_bytes: c.last_down,
                                        start_ts: c.start_ts,
                                        closed_ts: Some(tick_ts),
                                    });
                                }
                            }

                            if has_conn_subs {
                                rt.active_conns = build_active_conn_items(&tracked_map);
                                rt.active_conns_fresh = true;
                            } else {
                                if !rt.active_conns.is_empty() {
                                    rt.active_conns.clear();
                                    rt.active_conns.shrink_to_fit();
                                }
                                rt.active_conns_fresh = false;
                            }
                            rt.latest_tick = wave_tick.clone();
                            rt.second_ring.push_frame(tick_ts, frame_deltas);
                            rt.top_live_apps = top_apps_vec;
                        }

                        // Push to active Tauri v2 Channels ONLY when foreground UI is subscribed
                        dispatch_channel_streams(&state, &wave_tick);

                        // Diff-cached macOS NSMenu (every 3s) & optional live status bar title (1s)
                        let show_speed = state.settings.read().show_tray_speed;
                        if tick_ts - last_tray_ts >= 3 {
                            refresh_tray_presentation(&app_handle, &state);
                            last_tray_ts = tick_ts;
                        } else if show_speed {
                            refresh_tray_title_only(&app_handle, &state);
                        }

                        // Adaptive WAL flush interval: responsive (1-5s) while desktop UI is open,
                        // 30s batching when running headless in background
                        // (with immediate sync flush on foreground queries / window reveal / pause / shutdown).
                        let flush_interval_sec: i64 = if !state.wave_subs.read().is_empty() {
                            let pref = state.settings.read().overview_refresh_sec;
                            if pref == 0 {
                                5
                            } else {
                                i64::from(pref.clamp(1, 15))
                            }
                        } else {
                            BACKGROUND_FLUSH_INTERVAL_SEC
                        };
                        if tick_ts - last_flush_ts >= flush_interval_sec || accumulator.len() >= 1500 {
                            match try_flush_accumulator(&mut accumulator, &mut coverage, &mut db_conn, session_id, tick_ts, &state) {
                                Ok(_) => {
                                    last_flush_ts = tick_ts;
                                }
                                Err(e) => {
                                    eprintln!("[pico] failed to flush minute buckets: {e}");
                                }
                            }
                        }
                    }
                }
            }
        }
    });
}

fn mark_disconnected(app_handle: &AppHandle, state: &Arc<AppState>) {
    state.invalidate_switch_check_on_reconnect();
    {
        let mut rt = state.runtime.write();
        rt.latest_tick.connected = false;
        rt.latest_tick.up_rate = 0;
        rt.latest_tick.down_rate = 0;
        rt.latest_tick.active_conns = 0;
        rt.latest_tick.ts = chrono::Utc::now().timestamp();
        rt.active_conns.clear();
        rt.active_conns.shrink_to_fit();
        rt.active_conns_fresh = true;
        rt.top_live_apps.clear();
    }
    let tick = state.runtime.read().latest_tick.clone();
    dispatch_channel_streams(state, &tick);
    refresh_tray_presentation(app_handle, state);
}

fn dispatch_channel_streams(state: &Arc<AppState>, wave_tick: &RealtimeWaveTick) {
    if !state.wave_subs.read().is_empty() {
        let mut dead = Vec::new();
        for (&id, ch) in state.wave_subs.read().iter() {
            if ch.send(wave_tick.clone()).is_err() {
                dead.push(id);
            }
        }
        if !dead.is_empty() {
            let mut w = state.wave_subs.write();
            for id in dead {
                w.remove(&id);
            }
        }
    }

    dispatch_conn_streams(state);
}

fn dispatch_conn_streams(state: &Arc<AppState>) {
    if !state.conn_subs.read().is_empty() {
        let mut dead = Vec::new();
        let subs_snapshot: Vec<(u64, crate::collector::closed_ring::ConnViewQuery)> = state
            .conn_subs
            .read()
            .iter()
            .map(|(&id, sub)| (id, sub.query.clone()))
            .collect();

        for (id, query) in subs_snapshot {
            let frame = state.filter_and_sort_conns(&query);
            if let Some(sub) = state.conn_subs.read().get(&id) {
                if sub.channel.send(frame).is_err() {
                    dead.push(id);
                }
            }
        }
        if !dead.is_empty() {
            let mut w = state.conn_subs.write();
            for id in dead {
                w.remove(&id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        apply_committed_new_conns, connection_settings_changed, local_day_bounds, PendingNewConn,
        TodayTotals, TrackedConn,
    };
    use crate::collector::accumulator::{MinuteAccumulator, ResolvedDims};
    use crate::collector::second_ring::SecondMeta;
    use crate::config::AppSettings;
    use crate::db::dict_cache::{DictCache, LazyDictTx};
    use crate::db::migrations::run_migrations;
    use rusqlite::Connection;
    use rustc_hash::FxHashMap;
    use std::sync::Arc;

    #[test]
    fn connection_settings_changed_ignores_non_connection_preferences() {
        let base = AppSettings::default();
        let mut ui_only = base.clone();
        ui_only.privacy_mode = !base.privacy_mode;
        ui_only.favorite_nodes.push("HK-01".to_string());
        ui_only.proxy_sort_mode = "delay_asc".to_string();
        ui_only.hide_unavailable_nodes = true;
        ui_only.language = "en".to_string();
        assert!(!connection_settings_changed(&base, &ui_only));

        let mut url_changed = base.clone();
        url_changed.controller_url = "http://127.0.0.1:9099".to_string();
        assert!(connection_settings_changed(&base, &url_changed));

        let mut secret_changed = base.clone();
        secret_changed.secret = "new-secret".to_string();
        assert!(connection_settings_changed(&base, &secret_changed));
    }

    #[test]
    fn local_day_bounds_brackets_timestamp_and_stays_stable_within_day() {
        let now = chrono::Utc::now().timestamp();
        let (start, next) = local_day_bounds(now);
        assert!(start <= now);
        assert!(now < next);
        // Local days are 23h..25h (DST-aware)
        let span = next - start;
        assert!((82_800..=90_000).contains(&span));

        let mid = start + 3600;
        assert_eq!(local_day_bounds(mid), (start, next));
        let (next_start, _) = local_day_bounds(next);
        assert_eq!(next_start, next);
    }

    #[test]
    fn today_totals_excludes_reject_from_direct() {
        let mut today = TodayTotals {
            proxy_up: 0,
            proxy_down: 0,
            direct_up: 0,
            direct_down: 0,
        };
        today.record(1, 10, 20);
        today.record(0, 30, 40);
        today.record(2, 999, 888); // REJECT must not be counted as direct or proxy
        assert_eq!((today.proxy_up, today.proxy_down), (10, 20));
        assert_eq!((today.direct_up, today.direct_down), (30, 40));
    }

    #[test]
    fn staged_new_conns_do_not_leak_on_dict_tx_rollback() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        run_migrations(&conn).unwrap();
        conn.execute_batch(
            "CREATE TEMP TABLE _p (id INTEGER PRIMARY KEY);
             CREATE TEMP TABLE _c (pid INTEGER REFERENCES _p(id) DEFERRABLE INITIALLY DEFERRED);",
        )
        .unwrap();

        let mut cache = DictCache::load(&conn).unwrap();
        let mut tracked_map: FxHashMap<String, TrackedConn> = FxHashMap::default();
        let mut accumulator = MinuteAccumulator::default();
        let mut frame_deltas = Vec::new();
        let mut frame_up = 0u64;
        let mut frame_down = 0u64;
        let mut today = TodayTotals {
            proxy_up: 0,
            proxy_down: 0,
            direct_up: 0,
            direct_down: 0,
        };
        let mut app_rate_agg = FxHashMap::default();
        let mut recorded = false;

        let commit_res = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "Safari", "Safari", None, None, None)
                .unwrap();
            let proc_id = cache
                .get_or_insert_process(&mut tx, app.id, "Safari")
                .unwrap();
            let dom_id = cache
                .get_or_insert_domain(&mut tx, "sub.test.io", "test.io", false)
                .unwrap();
            let proxy_id = cache
                .get_or_insert_proxy(&mut tx, "HK-01", "HK-01", "Proxy", 1)
                .unwrap();
            let rule_id = cache
                .get_or_insert_rule(&mut tx, "MATCH", "MATCH", "")
                .unwrap();
            let client_id = cache.get_or_insert_client(&mut tx, "127.0.0.1").unwrap();

            let pending = vec![PendingNewConn {
                id: "conn-1".to_string(),
                dims: ResolvedDims {
                    app_id: app.id,
                    domain_id: dom_id,
                    proxy_id,
                    rule_id,
                    client_id,
                    protocol: 1,
                },
                meta: Arc::new(SecondMeta {
                    app_id: app.id,
                    app_key: "Safari".to_string(),
                    app_name: "Safari".to_string(),
                    process_id: proc_id,
                    process_name: "Safari".to_string(),
                    domain_id: dom_id,
                    domain: "sub.test.io".to_string(),
                    root_domain: "test.io".to_string(),
                    is_ip: false,
                    proxy_id,
                    exit_node: "HK-01".to_string(),
                    entry_group: "Proxy".to_string(),
                    chain_full: "Proxy > HK-01".to_string(),
                    proxy_type: 1,
                    rule_id,
                    rule_full: "MATCH".to_string(),
                    rule_type: "MATCH".to_string(),
                    protocol: 1,
                }),
                raw_process: "Safari".to_string(),
                icon_cache: None,
                chain_full: "Proxy > HK-01".to_string(),
                protocol_label: "TCP".to_string(),
                upload: 500,
                download: 1500,
                icon_job: None,
            }];

            conn.execute("INSERT INTO _c (pid) VALUES (42)", [])
                .unwrap();
            match tx.commit() {
                Ok(()) => {
                    apply_committed_new_conns(
                        pending,
                        false,
                        1_700_000_000,
                        1,
                        &mut tracked_map,
                        &mut accumulator,
                        &mut frame_deltas,
                        &mut frame_up,
                        &mut frame_down,
                        &mut today,
                        &mut app_rate_agg,
                        &mut recorded,
                        |_, _| {},
                    );
                    Ok(())
                }
                Err(e) => {
                    drop(pending);
                    Err(e)
                }
            }
        };

        assert!(commit_res.is_err());
        assert!(
            tracked_map.is_empty(),
            "rolled-back conn must not enter tracked_map"
        );
        assert!(
            accumulator.is_empty(),
            "rolled-back conn must not enter accumulator"
        );
        assert!(frame_deltas.is_empty());
        assert_eq!((today.proxy_up, today.proxy_down), (0, 0));

        // Reload cache and confirm DB has zero dangling rows
        let reloaded = DictCache::load(&conn).unwrap();
        let dom_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM dim_domains", [], |r| r.get(0))
            .unwrap();
        assert_eq!(dom_cnt, 0);
        drop(reloaded);
    }
}
