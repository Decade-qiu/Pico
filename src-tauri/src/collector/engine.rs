use crate::collector::accumulator::{MinuteAccumulator, ResolvedDims};
use crate::collector::app_resolver::{extract_app_icon_sync, resolve_host_app_meta};
use crate::collector::closed_ring::LiveConnItem;
use crate::collector::normalizer::{
    classify_proxy_chains, encode_protocol, extract_target_and_root, normalize_rule,
};
use crate::collector::second_ring::{SecondDelta, SecondMeta};
use crate::db::dict_cache::DictCache;
use crate::db::rollup::run_periodic_rollup_and_gc;
use crate::db::writer::{flush_minute_buckets, start_sampling_session};
use crate::macos::tray::refresh_tray_presentation;
use crate::mihomo::models::ConnectionsSnapshot;
use crate::mihomo::stream::build_ws_url;
use crate::state::{AppState, RealtimeWaveTick};
use chrono::{Local, TimeZone};
use futures_util::StreamExt;
use rusqlite::{params, Connection};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;

struct TrackedConn {
    dims: ResolvedDims,
    meta: Arc<SecondMeta>,
    process_id: u32,
    proxy_type: u8,
    app_name: String,
    raw_process: String,
    icon_cache: Option<String>,
    target: String,
    rule_full: String,
    exit_node: String,
    chain_full: String,
    is_proxy: bool,
    protocol_label: String,
    start_ts: i64,
    last_up: u64,
    last_down: u64,
    cur_up_rate: u64,
    cur_down_rate: u64,
}

fn local_today_start(now_ts: i64) -> i64 {
    if let Some(dt) = Local.timestamp_opt(now_ts, 0).single() {
        if let Some(naive_mid) = dt.date_naive().and_hms_opt(0, 0, 0) {
            if let Some(local_mid) = Local.from_local_datetime(&naive_mid).single() {
                return local_mid.timestamp();
            }
        }
    }
    now_ts - (now_ts % 86400)
}

fn query_today_totals(conn: &Connection, today_start: i64) -> (u64, u64, u64, u64) {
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
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
                r.get::<_, i64>(3)? as u64,
            ))
        },
    )
    .unwrap_or((0, 0, 0, 0))
}

pub fn spawn_collector_loop(app_handle: AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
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
        {
            state.runtime.write().app_icons = dict_cache.all_app_icons();
        }

        let mut settings_rx = state.settings_tx.subscribe();
        let mut shutdown_rx = state.shutdown_tx.subscribe();
        let (icon_tx, mut icon_rx) = mpsc::unbounded_channel::<(String, String)>();
        let mut icon_attempted_keys: FxHashSet<String> = FxHashSet::default();
        let mut seen_icon_epoch = state.icon_cache_epoch.load(Ordering::Relaxed);
        let mut accumulator = MinuteAccumulator::default();
        let mut backoff_ms = 1000u64;
        let mut last_ws_err_logged = false;

        let init_now = chrono::Utc::now().timestamp();
        let mut current_day_start = local_today_start(init_now);
        let (mut today_p_up, mut today_p_down, mut today_d_up, mut today_d_down) =
            query_today_totals(&db_conn, current_day_start);
        let mut last_rollup_ts = 0i64;

        loop {
            if *shutdown_rx.borrow() {
                let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                let now = chrono::Utc::now().timestamp();
                if let Err(e) = flush_minute_buckets(
                    &mut db_conn,
                    &buckets,
                    &proc_buckets,
                    &proc_fact_buckets,
                    None,
                    now,
                ) {
                    eprintln!("[pico] failed to flush buckets on shutdown: {e}");
                }
                let _ = state.flush_done_tx.send(true);
                return;
            }

            let cfg = settings_rx.borrow().clone();
            let now_ts = chrono::Utc::now().timestamp();

            if now_ts - last_rollup_ts >= 1800 {
                let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                if !buckets.is_empty() || !proc_buckets.is_empty() || !proc_fact_buckets.is_empty()
                {
                    if let Err(e) = flush_minute_buckets(
                        &mut db_conn,
                        &buckets,
                        &proc_buckets,
                        &proc_fact_buckets,
                        None,
                        now_ts,
                    ) {
                        eprintln!("[pico] failed to flush buckets before rollup: {e}");
                    }
                }
                if let Err(e) = run_periodic_rollup_and_gc(
                    &mut db_conn,
                    now_ts,
                    cfg.retention_minute_days,
                    cfg.retention_hour_days,
                ) {
                    eprintln!("[pico] periodic rollup/gc failed: {e}");
                }
                last_rollup_ts = now_ts;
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
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                        _ = settings_rx.changed() => {}
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() {
                                let _ = state.flush_done_tx.send(true);
                                return;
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
                    mark_disconnected(&app_handle, &state);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                        _ = settings_rx.changed() => {
                            backoff_ms = 500;
                            last_ws_err_logged = false;
                        }
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() {
                                let _ = state.flush_done_tx.send(true);
                                return;
                            }
                        }
                    }
                    backoff_ms = (backoff_ms * 2).min(15_000);
                    continue;
                }
            };

            let connect_ts = chrono::Utc::now().timestamp();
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
            let mut seen_ids: FxHashSet<String> = FxHashSet::default();
            let mut is_first_frame = true;
            let mut was_paused = false;
            let mut last_flush_ts = connect_ts;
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
                            let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                            let now = chrono::Utc::now().timestamp();
                            if let Err(e) = flush_minute_buckets(&mut db_conn, &buckets, &proc_buckets, &proc_fact_buckets, session_id, now) {
                                eprintln!("[pico] failed to flush buckets on shutdown: {e}");
                            }
                            let _ = state.flush_done_tx.send(true);
                            return;
                        }
                    }
                    _ = settings_rx.changed() => {
                        let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                        if let Err(e) = flush_minute_buckets(&mut db_conn, &buckets, &proc_buckets, &proc_fact_buckets, session_id, chrono::Utc::now().timestamp()) {
                            eprintln!("[pico] failed to flush buckets on settings change: {e}");
                        }
                        break;
                    }
                    _ = rollup_check_interval.tick() => {
                        let now = chrono::Utc::now().timestamp();
                        if now - last_rollup_ts >= 1800 {
                            let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                            if !buckets.is_empty() || !proc_buckets.is_empty() || !proc_fact_buckets.is_empty() {
                                if let Err(e) = flush_minute_buckets(&mut db_conn, &buckets, &proc_buckets, &proc_fact_buckets, session_id, now) {
                                    eprintln!("[pico] failed to flush buckets before rollup: {e}");
                                } else {
                                    last_flush_ts = now;
                                }
                            }
                            let cur_cfg = state.settings.read().clone();
                            if let Err(e) = run_periodic_rollup_and_gc(
                                &mut db_conn,
                                now,
                                cur_cfg.retention_minute_days,
                                cur_cfg.retention_hour_days,
                            ) {
                                eprintln!("[pico] periodic rollup/gc failed: {e}");
                            }
                            last_rollup_ts = now;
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
                                let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                                if let Err(fe) = flush_minute_buckets(&mut db_conn, &buckets, &proc_buckets, &proc_fact_buckets, session_id, chrono::Utc::now().timestamp()) {
                                    eprintln!("[pico] failed to flush buckets on WS error: {fe}");
                                }
                                mark_disconnected(&app_handle, &state);
                                break;
                            }
                            None => {
                                eprintln!("[pico] Mihomo WebSocket stream closed by remote");
                                let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                                if let Err(fe) = flush_minute_buckets(&mut db_conn, &buckets, &proc_buckets, &proc_fact_buckets, session_id, chrono::Utc::now().timestamp()) {
                                    eprintln!("[pico] failed to flush buckets on WS close: {fe}");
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
                                {
                                    let mut rt = state.runtime.write();
                                    rt.latest_tick.up_rate = 0;
                                    rt.latest_tick.down_rate = 0;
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
                        }

                        let Ok(snapshot) = serde_json::from_slice::<ConnectionsSnapshot>(&msg.into_data()) else {
                            continue;
                        };

                        let tick_ts = chrono::Utc::now().timestamp();
                        let day_start = local_today_start(tick_ts);
                        if day_start != current_day_start {
                            current_day_start = day_start;
                            today_p_up = 0;
                            today_p_down = 0;
                            today_d_up = 0;
                            today_d_down = 0;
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

                        seen_ids.clear();
                        let mut frame_up_rate = 0u64;
                        let mut frame_down_rate = 0u64;
                        let mut frame_deltas: Vec<SecondDelta> = Vec::new();
                        let mut app_rate_agg: FxHashMap<String, u64> = FxHashMap::default();

                        if let Some(entries) = snapshot.connections {
                            for entry in entries {
                                seen_ids.insert(entry.id.clone());

                                if let Some(tracked) = tracked_map.get_mut(&entry.id) {
                                    // Fast path: 0 string parsing, 0 dictionary queries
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
                                            tracked.process_id,
                                            tracked.proxy_type,
                                            d_up,
                                            d_down,
                                            0,
                                        );
                                        frame_deltas.push(SecondDelta {
                                            meta: Arc::clone(&tracked.meta),
                                            up_bytes: d_up,
                                            down_bytes: d_down,
                                            conn_count: 0,
                                        });
                                        frame_up_rate += d_up;
                                        frame_down_rate += d_down;
                                        if tracked.is_proxy {
                                            today_p_up += d_up;
                                            today_p_down += d_down;
                                        } else {
                                            today_d_up += d_up;
                                            today_d_down += d_down;
                                        }
                                        *app_rate_agg.entry(tracked.app_name.clone()).or_insert(0) += d_up + d_down;
                                    }
                                } else {
                                    // First sight of this connection: pure in-memory app path parse, then dictionary lookup
                                    let resolved_app = resolve_host_app_meta(
                                        &entry.metadata.process,
                                        &entry.metadata.process_path,
                                    );
                                    let Ok(app_meta) = dict_cache.get_or_insert_app(
                                        &db_conn,
                                        &resolved_app.app_key,
                                        &resolved_app.display_name,
                                        resolved_app.bundle_id.as_deref(),
                                        resolved_app.bundle_path.as_deref(),
                                        None,
                                    ) else {
                                        continue;
                                    };

                                    let needs_icon_extract = match app_meta.icon_cache.as_deref() {
                                        None => true,
                                        Some(name) => !name.starts_with("v2_"),
                                    };
                                    if needs_icon_extract {
                                        if let Some(bundle_path) = resolved_app
                                            .bundle_path
                                            .as_ref()
                                            .filter(|p| p.ends_with(".app"))
                                        {
                                            if icon_attempted_keys.insert(resolved_app.app_key.clone()) {
                                                let bp = bundle_path.clone();
                                                let icons_dir = state.icons_dir.clone();
                                                let app_key = resolved_app.app_key.clone();
                                                let tx = icon_tx.clone();
                                                tokio::task::spawn_blocking(move || {
                                                    if let Some(cache_name) =
                                                        extract_app_icon_sync(&bp, &icons_dir)
                                                    {
                                                        let _ = tx.send((app_key, cache_name));
                                                    }
                                                });
                                            }
                                        }
                                    }

                                    let proc_label = if !entry.metadata.process.trim().is_empty() {
                                        entry.metadata.process.trim()
                                    } else {
                                        app_meta.display_name.as_str()
                                    };
                                    let Ok(process_id) = dict_cache.get_or_insert_process(
                                        &db_conn,
                                        app_meta.id,
                                        proc_label,
                                    ) else {
                                        continue;
                                    };

                                    let (domain, root_domain, is_ip) =
                                        extract_target_and_root(&entry.metadata);
                                    let Ok(domain_id) = dict_cache.get_or_insert_domain(
                                        &db_conn,
                                        &domain,
                                        &root_domain,
                                        is_ip,
                                    ) else {
                                        continue;
                                    };

                                    let (exit_node, entry_group, chain_full, proxy_type) =
                                        classify_proxy_chains(&entry.chains);
                                    let Ok(proxy_id) = dict_cache.get_or_insert_proxy(
                                        &db_conn,
                                        &chain_full,
                                        &exit_node,
                                        &entry_group,
                                        proxy_type,
                                    ) else {
                                        continue;
                                    };

                                    let (rule_full, rule_type, rule_payload) =
                                        normalize_rule(&entry.rule, &entry.rule_payload);
                                    let Ok(rule_id) = dict_cache.get_or_insert_rule(
                                        &db_conn,
                                        &rule_full,
                                        &rule_type,
                                        &rule_payload,
                                    ) else {
                                        continue;
                                    };

                                    let Ok(client_id) = dict_cache
                                        .get_or_insert_client(&db_conn, &entry.metadata.source_ip)
                                    else {
                                        continue;
                                    };

                                    let protocol = encode_protocol(&entry.metadata.network);
                                    let dims = ResolvedDims {
                                        app_id: app_meta.id,
                                        domain_id,
                                        proxy_id,
                                        rule_id,
                                        client_id,
                                        protocol,
                                    };
                                    let is_proxy = proxy_type == 1;

                                    let (d_up, d_down) = if is_first_frame {
                                        // Baseline only: do not double-count historical bytes on cold start
                                        (0, 0)
                                    } else {
                                        (entry.upload, entry.download)
                                    };

                                    let second_meta = Arc::new(SecondMeta {
                                        app_id: app_meta.id,
                                        app_key: resolved_app.app_key.clone(),
                                        app_name: app_meta.display_name.clone(),
                                        process_id,
                                        process_name: proc_label.to_string(),
                                        domain_id,
                                        domain: domain.clone(),
                                        root_domain: root_domain.clone(),
                                        proxy_id,
                                        exit_node: exit_node.clone(),
                                        entry_group: entry_group.clone(),
                                        proxy_type,
                                        rule_id,
                                        rule_full: rule_full.clone(),
                                        rule_type: rule_type.clone(),
                                    });

                                    if !is_first_frame {
                                        accumulator.record(
                                            tick_ts,
                                            dims,
                                            process_id,
                                            proxy_type,
                                            d_up,
                                            d_down,
                                            1,
                                        );
                                        frame_deltas.push(SecondDelta {
                                            meta: Arc::clone(&second_meta),
                                            up_bytes: d_up,
                                            down_bytes: d_down,
                                            conn_count: 1,
                                        });
                                        frame_up_rate += d_up;
                                        frame_down_rate += d_down;
                                        if is_proxy {
                                            today_p_up += d_up;
                                            today_p_down += d_down;
                                        } else {
                                            today_d_up += d_up;
                                            today_d_down += d_down;
                                        }
                                        if d_up + d_down > 0 {
                                            *app_rate_agg
                                                .entry(app_meta.display_name.clone())
                                                .or_insert(0) += d_up + d_down;
                                        }
                                    }

                                    tracked_map.insert(
                                        entry.id,
                                        TrackedConn {
                                            dims,
                                            meta: second_meta,
                                            process_id,
                                            proxy_type,
                                            app_name: app_meta.display_name,
                                            raw_process: entry.metadata.process,
                                            icon_cache: app_meta.icon_cache,
                                            target: domain,
                                            rule_full,
                                            exit_node,
                                            chain_full,
                                            is_proxy,
                                            protocol_label: entry.metadata.network.to_ascii_uppercase(),
                                            start_ts: tick_ts,
                                            last_up: entry.upload,
                                            last_down: entry.download,
                                            cur_up_rate: d_up,
                                            cur_down_rate: d_down,
                                        },
                                    );
                                }
                            }
                        }

                        is_first_frame = false;

                        // Move disappeared connections into Closed Connections Ring Buffer
                        let closed_ids: Vec<String> = tracked_map
                            .keys()
                            .filter(|k| !seen_ids.contains(*k))
                            .cloned()
                            .collect();

                        let mut top_apps_vec: Vec<(String, u64)> = app_rate_agg.into_iter().collect();
                        top_apps_vec.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));
                        top_apps_vec.truncate(3);

                        let current_mode = state.backend_mode.read().clone();
                        let wave_tick = RealtimeWaveTick {
                            ts: tick_ts,
                            up_rate: frame_up_rate,
                            down_rate: frame_down_rate,
                            today_proxy_up: today_p_up,
                            today_proxy_down: today_p_down,
                            today_direct_up: today_d_up,
                            today_direct_down: today_d_down,
                            active_conns: tracked_map.len(),
                            core_memory_bytes: snapshot.memory.unwrap_or(0),
                            connected: true,
                            backend_mode: current_mode,
                            find_process_off,
                        };

                        {
                            let mut rt = state.runtime.write();
                            for cid in closed_ids {
                                if let Some(c) = tracked_map.remove(&cid) {
                                    rt.closed_ring.push(LiveConnItem {
                                        id: cid,
                                        app_name: c.app_name,
                                        raw_process: c.raw_process,
                                        icon_cache: c.icon_cache,
                                        target: c.target,
                                        rule: c.rule_full,
                                        exit_node: c.exit_node,
                                        chain: c.chain_full,
                                        is_proxy: c.is_proxy,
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

                            rt.active_conns = tracked_map
                                .iter()
                                .map(|(id, c)| LiveConnItem {
                                    id: id.clone(),
                                    app_name: c.app_name.clone(),
                                    raw_process: c.raw_process.clone(),
                                    icon_cache: c.icon_cache.clone(),
                                    target: c.target.clone(),
                                    rule: c.rule_full.clone(),
                                    exit_node: c.exit_node.clone(),
                                    chain: c.chain_full.clone(),
                                    is_proxy: c.is_proxy,
                                    protocol: c.protocol_label.clone(),
                                    up_rate: c.cur_up_rate,
                                    down_rate: c.cur_down_rate,
                                    up_bytes: c.last_up,
                                    down_bytes: c.last_down,
                                    start_ts: c.start_ts,
                                    closed_ts: None,
                                })
                                .collect();
                            rt.latest_tick = wave_tick.clone();
                            rt.second_ring.push_frame(tick_ts, frame_deltas);
                            rt.top_live_apps = top_apps_vec;
                        }

                        // Push to active Tauri v2 Channels ONLY when foreground UI is subscribed
                        dispatch_channel_streams(&state, &wave_tick);

                        // Low-frequency macOS NSMenu & status bar update
                        let show_speed = state.settings.read().show_tray_speed;
                        if show_speed || tick_ts - last_tray_ts >= 3 {
                            refresh_tray_presentation(&app_handle, &state);
                            last_tray_ts = tick_ts;
                        }

                        // Adaptive WAL flush interval: responsive (1-5s) while desktop UI is open,
                        // ultra-low 15s batch interval when running headless in background.
                        let flush_interval_sec: i64 = if !state.wave_subs.read().is_empty() {
                            let pref = state.settings.read().overview_refresh_sec;
                            if pref == 0 {
                                5
                            } else {
                                i64::from(pref.clamp(1, 15))
                            }
                        } else {
                            15
                        };
                        if tick_ts - last_flush_ts >= flush_interval_sec || accumulator.len() >= 1500 {
                            let (buckets, proc_buckets, proc_fact_buckets) = accumulator.take_all();
                            if !buckets.is_empty() || !proc_buckets.is_empty() || !proc_fact_buckets.is_empty() {
                                if let Err(e) = flush_minute_buckets(&mut db_conn, &buckets, &proc_buckets, &proc_fact_buckets, session_id, tick_ts) {
                                    eprintln!("[pico] failed to flush minute buckets: {e}");
                                }
                            }
                            last_flush_ts = tick_ts;
                        }
                    }
                }
            }
        }
    });
}

fn mark_disconnected(app_handle: &AppHandle, state: &Arc<AppState>) {
    {
        let mut rt = state.runtime.write();
        rt.latest_tick.connected = false;
        rt.latest_tick.up_rate = 0;
        rt.latest_tick.down_rate = 0;
        rt.latest_tick.ts = chrono::Utc::now().timestamp();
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
