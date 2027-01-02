use crate::collector::accumulator::{MinuteAccumulator, ResolvedDims};
use crate::collector::app_resolver::{
    extract_app_icon_sync, is_local_controller_url, is_local_socket_source_ip, is_tun_source_ip,
    resolve_host_app_meta, should_disable_managed_find_process, LocalSocketTable,
};
use crate::collector::closed_ring::{ConnIdentity, LiveConnItem};
use crate::collector::normalizer::{
    classify_proxy_chains, encode_protocol, extract_target_and_root, normalize_rule,
};
use crate::collector::second_ring::{FrameDeltas, RouteKey, SecondMeta};
use crate::config::AppSettings;
use crate::db::coverage::CoverageRecorder;
use crate::db::dict_cache::{DictCache, LazyDictTx};
use crate::db::rollup::{local_day_bounds, run_periodic_rollup_and_gc};
use crate::db::writer::{
    flush_coverage_only, flush_minute_buckets_with_coverage, start_sampling_session,
};
use crate::macos::tray::refresh_tray_state;
use crate::mihomo::client::{format_display_mode, normalize_proxy_mode};
use crate::mihomo::models::{ConnectionEntry, ConnectionMeta, ConnectionsSnapshot};

use crate::state::{AppState, RealtimeWaveTick};
use futures_util::StreamExt;
use rusqlite::{params, Connection};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub(crate) const FOREGROUND_FLUSH_INTERVAL_SEC: i64 = 5;
const BACKGROUND_FLUSH_INTERVAL_SEC: i64 = 30;

pub(crate) fn connection_settings_changed(prev: &AppSettings, next: &AppSettings) -> bool {
    prev.source != next.source
        || prev.controller_url != next.controller_url
        || prev.secret != next.secret
}

struct TrackedConn {
    dims: ResolvedDims,
    item: LiveConnItem,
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
    tracked_map: &mut FxHashMap<Arc<str>, TrackedConn>,
    accumulator: &mut MinuteAccumulator,
    frame_deltas: &mut FrameDeltas,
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
            frame_deltas.record(&pending.meta, d_up, d_down, 1);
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

        let id: Arc<str> = pending.id.into();
        tracked_map.insert(
            id.clone(),
            TrackedConn {
                dims: pending.dims,
                item: LiveConnItem {
                    info: Arc::new(ConnIdentity {
                        id,
                        meta: pending.meta,
                        raw_process: pending.raw_process,
                        icon_cache: pending.icon_cache,
                        protocol: pending.protocol_label,
                        start_ts: tick_ts,
                    }),
                    up_bytes: pending.upload,
                    down_bytes: pending.download,
                    up_rate: d_up,
                    down_rate: d_down,
                    closed_ts: None,
                },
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
            state.core.offline(false);
            state.last_minute_commit_ts.store(now_ts, Ordering::Release);
            accumulator.recycle(buckets, proc_buckets, proc_fact_buckets);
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
            state.core.offline(true);
            if buckets.len() < 10000 {
                accumulator.merge_back(buckets, proc_buckets, proc_fact_buckets);
            } else {
                coverage.on_disconnected(now_ts, "storage_offline");
                sync_live_coverage(state, coverage);
            }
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
            return;
        }
    }

    for tx in waiters {
        let _ = tx.send(());
    }
}

fn collect_protected_domains(
    tracked_map: Option<&FxHashMap<Arc<str>, TrackedConn>>,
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
    tracked_map: Option<&FxHashMap<Arc<str>, TrackedConn>>,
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
                dict_cache.invalidate_domains();
            }
            *last_rollup_ts = now_ts;
        }
        Err(e) => {
            eprintln!("[pico] periodic rollup/gc failed: {e}");
        }
    }
}

fn build_active_conn_items(tracked_map: &FxHashMap<Arc<str>, TrackedConn>) -> Vec<LiveConnItem> {
    tracked_map.values().map(|c| c.item.clone()).collect()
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

pub fn spawn_collector_loop(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let mut flush_req_rx = match state.flush_req_rx.lock().take() {
            Some(rx) => rx,
            None => {
                eprintln!("[pico] collector loop already started");
                state.flush_done_tx.send_replace(true);
                return;
            }
        };
        let mut conn_snapshot_req_rx = match state.conn_snapshot_req_rx.lock().take() {
            Some(rx) => rx,
            None => {
                eprintln!("[pico] collector conn snapshot channel already taken");
                state.flush_done_tx.send_replace(true);
                return;
            }
        };
        let mut db_conn = match crate::db::open_writer_connection(&state.db_path) {
            Ok(conn) => conn,
            Err(e) => {
                state.core.offline(true);
                eprintln!("[pico] failed to open writer SQLite DB: {e}");
                state.flush_done_tx.send_replace(true);
                return;
            }
        };
        let mut dict_cache = match DictCache::load(&db_conn) {
            Ok(cache) => cache,
            Err(e) => {
                state.core.offline(true);
                eprintln!("[pico] failed to load DictCache: {e}");
                state.flush_done_tx.send_replace(true);
                return;
            }
        };
        let mut dict_cache_dirty = false;
        let mut meta_intern: FxHashMap<RouteKey, Weak<SecondMeta>> = FxHashMap::default();
        {
            state.runtime.write().app_icons = Arc::new(dict_cache.all_app_icons());
        }

        let mut settings_rx = state.core.endpoint.subscribe();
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
                    state.flush_failed.store(true, Ordering::Release);
                    eprintln!("[pico] failed to flush buckets on shutdown: {e}");
                }
                state.flush_done_tx.send_replace(true);
                return;
            }

            let current = settings_rx.borrow_and_update().clone();
            let Some(target) = current else {
                tokio::select! {
                    _=settings_rx.changed()=>{},
                    _=shutdown_rx.changed()=>{},
                    Some(reply)=conn_snapshot_req_rx.recv()=>drop(reply),
                    Some(first)=flush_req_rx.recv()=>handle_flush_requests(first,&mut flush_req_rx,&mut accumulator,&mut coverage,&mut db_conn,None,&state,&mut last_flush_ts),
                }
                continue;
            };
            let cfg = state.settings.read().clone();
            let now_ts = chrono::Utc::now().timestamp();

            if now_ts - last_rollup_ts >= 1800 {
                run_rollup_cycle(
                    &mut accumulator,
                    &mut coverage,
                    &mut db_conn,
                    &mut dict_cache,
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
            let mode_epoch_before_connect = state.backend_mode_epoch.load(Ordering::Acquire);
            let (initial_mode, mut find_process_off) = match target
                .client
                .fetch_configs(&target.url, &target.secret)
                .await
            {
                Ok(c) => {
                    let mode = normalize_proxy_mode(&c.mode)
                        .map(format_display_mode)
                        .unwrap_or_else(|| "Rule".to_string());
                    let fp_off = !(target.ipc.is_some() && should_disable_managed_find_process())
                        && !c.find_process_mode.is_empty()
                        && !c.find_process_mode.eq_ignore_ascii_case("always");
                    (Some(mode), fp_off)
                }
                Err(_) => (None, false),
            };
            if let Some(mode) = initial_mode {
                if state.backend_mode_epoch.load(Ordering::Acquire) == mode_epoch_before_connect {
                    *state.backend_mode.write() = mode;
                }
            }

            if settings_rx.has_changed().unwrap_or(true) {
                continue;
            }
            let ws_stream = match target.connections().await {
                Ok(stream) => {
                    backoff_ms = 1000;
                    last_ws_err_logged = false;
                    stream
                }
                Err(e) => {
                    if !last_ws_err_logged {
                        eprintln!("[pico] Mihomo WebSocket connect failed: {e}");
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
                    mark_disconnected(&state);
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
                                backoff_ms=500;
                                last_ws_err_logged=false;
                                break;
                            }
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    let now = chrono::Utc::now().timestamp();
                                    coverage.on_shutdown(now);
                                    sync_live_coverage(&state, &coverage);
                                    if let Err(fe) = flush_on_state_transition(&mut accumulator, &mut coverage, &mut db_conn, None, now, &state) {
                                        state.flush_failed.store(true, Ordering::Release);
                                        eprintln!("[pico] failed to flush buckets on shutdown: {fe}");
                                    }
                                    state.flush_done_tx.send_replace(true);
                                    return;
                                }
                            }
                        }
                    }
                    backoff_ms = (backoff_ms * 2).min(15_000);
                    continue;
                }
            };

            if settings_rx.has_changed().unwrap_or(true) {
                continue;
            }
            let connect_ts = chrono::Utc::now().timestamp();
            state.invalidate_switch_check_on_reconnect();
            let session_id = match start_sampling_session(
                &db_conn,
                connect_ts,
                if target.ipc.is_some() {
                    "pico:managed"
                } else {
                    &target.url
                },
            ) {
                Ok(id) => Some(id),
                Err(e) => {
                    eprintln!("[pico] failed to start sampling session: {e}");
                    None
                }
            };
            let mut read = ws_stream;

            let mut frame_deltas = FrameDeltas::default();
            let mut tracked_map: FxHashMap<Arc<str>, TrackedConn> = FxHashMap::default();
            let mut frame_gen: u64 = 0;
            let mut is_first_frame = true;
            let mut was_paused = false;
            if accumulator.is_empty() {
                last_flush_ts = connect_ts;
            }
            let mut last_tray_ts = 0i64;
            let mut last_config_sync_ts = connect_ts;
            let mut last_core_gen = state.core.generation();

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
                                state.flush_failed.store(true, Ordering::Release);
                                eprintln!("[pico] failed to flush buckets on shutdown: {e}");
                            }
                            state.flush_done_tx.send_replace(true);
                            return;
                        }
                    }
                    _ = settings_rx.changed() => {
                        mark_disconnected(&state);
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
                        if state.conn_subs.read().values().any(|sub| sub.query.tab != "closed") {
                            let snapshot = build_active_conn_items(&tracked_map);
                            {
                                let mut rt = state.runtime.write();
                                rt.active_conns = Arc::new(snapshot);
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
                                Arc::make_mut(&mut state.runtime.write().app_icons).insert(app_id, cache_name.clone());
                                for tracked in tracked_map.values_mut() {
                                    if tracked.dims.app_id == app_id {
                                        Arc::make_mut(&mut tracked.item.info).icon_cache = Some(cache_name.clone());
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
                        if settings_rx.has_changed().unwrap_or(true){continue}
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
                                mark_disconnected( &state);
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
                                mark_disconnected( &state);
                                break;
                            }
                        };

                        if !msg.is_text() && !msg.is_binary() {
                            continue;
                        }
                        let cur_core_gen = state.core.generation();
                        if cur_core_gen != last_core_gen {
                            last_core_gen = cur_core_gen;
                            if let Ok(c) = target
                                .client
                                .fetch_configs(&target.url, &target.secret)
                                .await
                            {
                                find_process_off =
                                    !(target.ipc.is_some() && should_disable_managed_find_process())
                                        && !c.find_process_mode.is_empty()
                                        && !c.find_process_mode.eq_ignore_ascii_case("always");
                            }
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
                                    tracked.item.up_rate = 0;
                                    tracked.item.down_rate = 0;
                                }
                                {
                                    let mut rt = state.runtime.write();
                                    rt.latest_tick.up_rate = 0;
                                    rt.latest_tick.down_rate = 0;
                                    rt.top_live_apps.clear();
                                    for item in Arc::make_mut(&mut rt.active_conns) {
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

                        // Text frames already contain validated UTF-8. Borrow the payload so
                        // serde_json needn't revalidate each skipped metadata/chain slice.
                        let Ok(payload) = msg.to_text() else { continue };
                        let Ok(snapshot) = serde_json::from_str::<ConnectionsSnapshot<'_>>(payload) else {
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
                            state.runtime.write().app_icons = Arc::default();
                            for tracked in tracked_map.values_mut() {
                                Arc::make_mut(&mut tracked.item.info).icon_cache = None;
                            }
                        }

                        if dict_cache_dirty {
                            match DictCache::load(&db_conn) {
                                Ok(reloaded) => {
                                    dict_cache = reloaded;
                                    dict_cache_dirty = false;
                                    meta_intern.clear();
                                }
                                Err(e) => {
                                    eprintln!("[pico] failed to reload dirty DictCache: {e}");
                                }
                            }
                        }

                        frame_gen = frame_gen.wrapping_add(1);
                        let mut frame_up_rate = 0u64;
                        let mut frame_down_rate = 0u64;
                        let mut app_rate_agg: FxHashMap<u32, (Arc<SecondMeta>, u64)> = FxHashMap::default();
                        let mut recorded_to_accumulator = false;
                        let mut dict_resolution_err = false;
                        let core_memory_bytes = snapshot.memory.unwrap_or(0);

                        if let Some(entries) = snapshot.connections {
                            let is_local_controller =
                                if target.ipc.is_some() { !crate::core_manager::service::required() } else { is_local_controller_url(&target.url) };
                            let mut new_entries: Vec<(ConnectionEntry<'_>, ConnectionMeta)> =
                                Vec::new();
                            let mut needs_local_socket_snapshot = false;

                            for entry in entries {
                                if let Some(tracked) = tracked_map.get_mut(entry.id.as_ref()) {
                                    // Fast path: 0 metadata/chains JSON parsing, 0 String clones, 0 dict queries
                                    tracked.last_seen_gen = frame_gen;
                                    let d_up = entry.upload.saturating_sub(tracked.item.up_bytes);
                                    let d_down = entry.download.saturating_sub(tracked.item.down_bytes);
                                    tracked.item.up_bytes = entry.upload;
                                    tracked.item.down_bytes = entry.download;
                                    tracked.item.up_rate = d_up;
                                    tracked.item.down_rate = d_down;

                                    if !is_first_frame && (d_up > 0 || d_down > 0) {
                                        accumulator.record(
                                            tick_ts,
                                            tracked.dims,
                                            tracked.item.info.meta.process_id,
                                            tracked.item.info.meta.proxy_type,
                                            d_up,
                                            d_down,
                                            0,
                                        );
                                        recorded_to_accumulator = true;
                                        frame_deltas.record(&tracked.item.info.meta,d_up,d_down,0);
                                        frame_up_rate += d_up;
                                        frame_down_rate += d_down;
                                        today.record(tracked.item.info.meta.proxy_type, d_up, d_down);
                                        let agg = app_rate_agg
                                            .entry(tracked.dims.app_id)
                                            .or_insert_with(|| (Arc::clone(&tracked.item.info.meta), 0));
                                        agg.1 += d_up + d_down;
                                    }
                                } else {
                                    if dict_cache_dirty {
                                        dict_resolution_err = true;
                                        continue;
                                    }

                                    // First sight of this connection: lazily parse metadata RawValue
                                    let metadata = entry.parse_metadata();
                                    if !needs_local_socket_snapshot
                                        && is_local_controller
                                        && metadata.process.trim().is_empty()
                                        && metadata.process_path.trim().is_empty()
                                        && is_local_socket_source_ip(&metadata.source_ip)
                                        && metadata.source_port.trim().parse::<u16>().is_ok()
                                    {
                                        needs_local_socket_snapshot = true;
                                    }
                                    new_entries.push((entry, metadata));
                                }
                            }

                            // macOS 27+ truncates sysctl("net.inet.tcp.pcblist_n") for non-Apple-signed
                            // non-root binaries, so Mihomo may report empty process/processPath even when
                            // find-process-mode=always. Preload libproc socket snapshot off the Tokio
                            // worker and before opening `LazyDictTx` at most once per 1 Hz frame.
                            let mut local_sockets = if needs_local_socket_snapshot {
                                tokio::task::spawn_blocking(LocalSocketTable::snapshot)
                                    .await
                                    .ok()
                            } else {
                                None
                            };

                            if !new_entries.is_empty() {
                                let mut dict_tx = LazyDictTx::new(&db_conn);
                                let mut pending_new_conns: Vec<PendingNewConn> =
                                    Vec::with_capacity(new_entries.len());

                                for (entry, mut metadata) in new_entries {
                                    let chains = entry.parse_chains();

                                    if let Some(table) = local_sockets.as_mut() {
                                        if is_local_controller
                                            && metadata.process.trim().is_empty()
                                            && metadata.process_path.trim().is_empty()
                                            && is_local_socket_source_ip(&metadata.source_ip)
                                        {
                                            if let Ok(src_port) =
                                                metadata.source_port.trim().parse::<u16>()
                                            {
                                                let (peer_ip, peer_port) =
                                                    if is_tun_source_ip(&metadata.source_ip) {
                                                        let dst_ip = metadata.destination_ip.trim();
                                                        let dst_port = metadata
                                                            .destination_port
                                                            .trim()
                                                            .parse::<u16>()
                                                            .unwrap_or(0);
                                                        (
                                                            (!dst_ip.is_empty()).then_some(dst_ip),
                                                            dst_port,
                                                        )
                                                    } else {
                                                        let inbound_port = metadata
                                                            .inbound_port
                                                            .trim()
                                                            .parse::<u16>()
                                                            .unwrap_or(0);
                                                        let inbound_ip = if !metadata
                                                            .inbound_ip
                                                            .trim()
                                                            .is_empty()
                                                        {
                                                            Some(metadata.inbound_ip.trim())
                                                        } else if target.ipc.is_some() {
                                                            // Managed core always binds its mixed listener on 127.0.0.1.
                                                            Some("127.0.0.1")
                                                        } else {
                                                            None
                                                        };
                                                        (inbound_ip, inbound_port)
                                                    };
                                                let is_udp =
                                                    metadata.network.eq_ignore_ascii_case("udp");
                                                if let Some((proc_name, proc_path)) = table.lookup(
                                                    is_udp,
                                                    &metadata.source_ip,
                                                    src_port,
                                                    peer_ip,
                                                    peer_port,
                                                ) {
                                                    metadata.process = proc_name;
                                                    metadata.process_path = proc_path;
                                                }
                                            }
                                        }
                                    }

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

                                    let route_key: RouteKey = (
                                        app_meta.id,
                                        process_id,
                                        domain_id,
                                        proxy_id,
                                        rule_id,
                                        protocol,
                                    );
                                    let second_meta = meta_intern
                                        .get(&route_key)
                                        .and_then(Weak::upgrade)
                                        .unwrap_or_else(|| {
                                            let process_name = if !metadata.process.trim().is_empty() {
                                                metadata.process.trim().to_string()
                                            } else {
                                                app_meta.display_name.clone()
                                            };
                                            let created = Arc::new(SecondMeta {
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
                                                chain_full,
                                                proxy_type,
                                                rule_id,
                                                rule_full,
                                                rule_type,
                                                protocol,
                                            });
                                            if meta_intern.len() >= 2048 {
                                                meta_intern.retain(|_, w| w.strong_count() > 0);
                                            }
                                            meta_intern.insert(route_key, Arc::downgrade(&created));
                                            created
                                        });

                                    pending_new_conns.push(PendingNewConn {
                                        id: entry.id.into_owned(),
                                        dims,
                                        meta: second_meta,
                                        raw_process: metadata.process,
                                        icon_cache: app_meta.icon_cache,
                                        protocol_label: metadata.network.to_ascii_uppercase(),
                                        upload: entry.upload,
                                        download: entry.download,
                                        icon_job,
                                    });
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
                                                                extract_app_icon_sync(
                                                                    &bundle_path,
                                                                    &icons_dir,
                                                                )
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
                                            eprintln!(
                                                "[pico] failed to commit dict cache transaction: {e}"
                                            );
                                            drop(pending_new_conns);
                                            match DictCache::load(&db_conn) {
                                                Ok(reloaded) => {
                                                    dict_cache = reloaded;
                                                    dict_cache_dirty = false;
                                                    meta_intern.clear();
                                                }
                                                Err(re) => {
                                                    eprintln!("[pico] failed to reload DictCache after rollback: {re}");
                                                    dict_cache_dirty = true;
                                                    meta_intern.clear();
                                                }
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
                        let mut closed_ids: Vec<Arc<str>> = Vec::new();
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

                        let closed: Vec<_> = closed_ids.into_iter().filter_map(|id| {
                            let mut item = tracked_map.remove(&id)?.item;
                            item.closed_ts=Some(tick_ts);
                            item.up_rate=0;
                            item.down_rate=0;
                            Some(item)
                        }).collect();
                        let deltas=frame_deltas.finish();
                        let active = state.conn_subs.read().values().any(|sub|sub.query.tab != "closed");
                        let snapshot = active.then(|| Arc::new(build_active_conn_items(&tracked_map)));
                        {
                            let mut rt = state.runtime.write();
                            for item in closed {rt.closed_ring.push(item);}
                            if let Some(snapshot) = snapshot {
                                rt.active_conns = snapshot;
                            } else if !rt.active_conns.is_empty() {
                                rt.active_conns = Arc::default();
                            }
                            rt.active_conns_fresh=active;
                            rt.latest_tick = wave_tick.clone();
                            rt.second_ring.push_frame(tick_ts, deltas);
                            rt.top_live_apps = top_apps_vec;
                        }

                        // Push to active Tauri v2 Channels ONLY when foreground UI is subscribed
                        dispatch_channel_streams(&state, &wave_tick);

                        // Diff-cached macOS NSMenu (every 3s) & optional live status bar title (1s)
                        let show_speed = state.settings.read().monitor.mihomo();
                        if tick_ts - last_tray_ts >= 3 {
                            refresh_tray_state(&state);
                            last_tray_ts = tick_ts;
                        } else if show_speed {
                            state.monitor.changed.notify_one();
                        }

                        // Lightweight non-blocking sync of Mihomo routing mode so external changes
                        // (e.g. from Clash clients or CLI) stay reflected in sidebar & tray.
                        let config_sync_interval = if state.monitor.is_visible() { 10 } else { 30 };
                        if target.ipc.is_none() && tick_ts - last_config_sync_ts >= config_sync_interval {
                            last_config_sync_ts = tick_ts;
                            let sync_state = Arc::clone(&state);

                            let sync_target = target.clone();
                            let sync_epoch = state.backend_mode_epoch.load(Ordering::Acquire);
                            tokio::spawn(async move {
                                let Ok(remote) = sync_target.client.fetch_configs(&sync_target.url, &sync_target.secret)
                                    .await
                                else {
                                    return;
                                };
                                let Some(canonical) = normalize_proxy_mode(&remote.mode) else {
                                    return;
                                };
                                let display = format_display_mode(canonical);
                                if sync_state.backend_mode_epoch.load(Ordering::Acquire) != sync_epoch {
                                    return;
                                }
                                let changed = {
                                    let mut cur = sync_state.backend_mode.write();
                                    if *cur == display {
                                        false
                                    } else {
                                        *cur = display.clone();
                                        true
                                    }
                                };
                                if changed {
                                    let wave_tick = {
                                        let mut rt = sync_state.runtime.write();
                                        rt.latest_tick.backend_mode = display;
                                        rt.latest_tick.clone()
                                    };
                                    sync_state.dispatch_wave_tick(&wave_tick);
                                    refresh_tray_state(&sync_state);
                                }
                            });
                        }

                        // A one-second graph refresh only reads the ring. Large accumulators
                        // and explicit requests still bypass the periodic write schedule.
                        let flush_interval_sec = if state.monitor.is_visible() {
                            FOREGROUND_FLUSH_INTERVAL_SEC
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

fn mark_disconnected(state: &Arc<AppState>) {
    state.invalidate_switch_check_on_reconnect();
    {
        let mut rt = state.runtime.write();
        rt.latest_tick.connected = false;
        rt.latest_tick.up_rate = 0;
        rt.latest_tick.down_rate = 0;
        rt.latest_tick.active_conns = 0;
        rt.latest_tick.ts = chrono::Utc::now().timestamp();
        rt.active_conns = Arc::default();
        rt.active_conns_fresh = true;
        rt.top_live_apps.clear();
    }
    let tick = state.runtime.read().latest_tick.clone();
    dispatch_channel_streams(state, &tick);
    refresh_tray_state(state);
}

fn dispatch_channel_streams(state: &Arc<AppState>, wave_tick: &RealtimeWaveTick) {
    state.dispatch_wave_tick(wave_tick);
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
        let mut tracked_map: FxHashMap<Arc<str>, TrackedConn> = FxHashMap::default();
        let mut accumulator = MinuteAccumulator::default();
        let mut frame_deltas = super::FrameDeltas::default();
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
        assert!(frame_deltas.finish().is_empty());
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
