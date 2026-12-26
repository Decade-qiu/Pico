use crate::collector::second_ring::is_live_preset;
use crate::config::{default_delay_test_url, persist_settings, AppSettings};
use crate::db::history::{
    history_dimension_page_from_ring, history_overview_from_ring, inspect_bucket_from_ring,
    inspect_bucket_from_sqlite, query_history_dimension_page_with_plan,
    query_history_overview_with_plan, BucketInspectRequest, BucketInspectionDto,
    HistoryDimensionPageRequest, HistoryOverviewRequest, HistoryOverviewSnapshot,
    RankedDimensionPage,
};
use crate::db::query::{
    query_app_processes, query_domain_children, query_overview_snapshot, query_storage_stats,
    OverviewSnapshot, RankItem, StorageStats, TrafficFilter,
};
use crate::db::time_range::{resolve_time_plan, validate_custom_local_range, LocalTimeValidation};
use crate::db::{open_reader_connection, open_writer_connection};
use crate::discovery::profiles::{
    detect_clash_client_app, fetch_subscription_userinfo, launch_clash_client,
    read_clash_verge_remote_profiles,
};
use crate::discovery::{discover_local_backends, DiscoveredBackend};
use crate::macos::tray::refresh_tray_presentation;
use crate::mihomo::models::{
    ProxiesSnapshotDto, ProxyNodeDto, RawProvidersResp, RawProxiesResp, SubscriptionCardDto,
    SubscriptionInfoDto,
};
use crate::state::{AppState, LiveProfileQuota};
use chrono::DateTime;
use std::collections::HashMap;
use std::fs;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;
use url::Url;

const FOREGROUND_FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

// Both live presets include the current second. Convert it to SQLite's exclusive
// upper bound for both totals and drill-downs, including at hh:mm:00.
fn sqlite_filter(mut filter: TrafficFilter, now_ts: i64) -> TrafficFilter {
    if is_live_preset(&filter, now_ts) {
        filter.end_ts += 1;
    }
    filter
}

#[tauri::command]
pub async fn get_overview_snapshot(
    state: State<'_, Arc<AppState>>,
    filter: TrafficFilter,
    domain_mode: String,
    proxy_mode: String,
) -> Result<OverviewSnapshot, String> {
    // A fully buffered window can serve both the chart and the rankings from memory.
    let now_ts = chrono::Utc::now().timestamp();
    let partial_series = {
        let rt = state.runtime.read();
        if rt
            .second_ring
            .covers_range(filter.start_ts, filter.end_ts, now_ts)
        {
            return Ok(rt.second_ring.query_overview(
                &filter,
                &domain_mode,
                &proxy_mode,
                &rt.app_icons,
            ));
        }
        rt.second_ring.partial_live_series(&filter, now_ts)
    };

    let filter = sqlite_filter(filter, now_ts);
    state.request_flush_and_wait(FOREGROUND_FLUSH_TIMEOUT).await;

    let db_path = state.db_path.clone();
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        let mut snapshot = query_overview_snapshot(
            &mut conn,
            &filter,
            &domain_mode,
            &proxy_mode,
            retention_minute_days,
            retention_hour_days,
        )?;
        if let Some(series) = partial_series {
            series.apply_to(&mut snapshot);
        }
        Ok(snapshot)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn validate_custom_range(
    start_date: String,
    start_time: Option<String>,
    start_utc_offset_sec: Option<i32>,
    end_date: String,
    end_time: Option<String>,
    end_utc_offset_sec: Option<i32>,
    anchor_ts: Option<i64>,
) -> LocalTimeValidation {
    let now_ts = anchor_ts.unwrap_or_else(|| chrono::Utc::now().timestamp());
    validate_custom_local_range(
        &start_date,
        start_time.as_deref(),
        start_utc_offset_sec,
        &end_date,
        end_time.as_deref(),
        end_utc_offset_sec,
        now_ts,
    )
}

#[tauri::command]
pub async fn get_history_overview(
    state: State<'_, Arc<AppState>>,
    request: HistoryOverviewRequest,
) -> Result<HistoryOverviewSnapshot, String> {
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    let plan = resolve_time_plan(
        &request.intent,
        request.zoom,
        &request.compare,
        request.anchor_ts,
        retention_minute_days,
        retention_hour_days,
    )?;

    // Serve recent short zooms (e.g. 15s..300s inside 1m/5m live buffer) directly at 1s/5s precision
    if plan.is_zoomed
        && plan.compare.is_none()
        && plan.display_end_ts - plan.display_start_ts <= 300
    {
        let now_ts = chrono::Utc::now().timestamp();
        let inclusive_end = (plan.display_end_ts - 1).max(plan.display_start_ts);
        let rt = state.runtime.read();
        if rt
            .second_ring
            .covers_range(plan.display_start_ts, inclusive_end, now_ts)
        {
            return Ok(history_overview_from_ring(
                &rt.second_ring,
                &rt.app_icons,
                &plan,
                &request,
            ));
        }
    }

    // Flush at most once, and skip flushing completely for pure past intervals with no pending write dependency.
    let flushed_ok = state
        .request_flush_for_query_end(plan.query_end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;
    let stale_flush_timeout = !flushed_ok;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);
    let db_path = state.db_path.clone();

    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        query_history_overview_with_plan(
            &mut conn,
            &plan,
            &request,
            &live_coverage,
            live_active_last_ts,
            retention_minute_days,
            retention_hour_days,
            stale_flush_timeout,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_history_dimension_page(
    state: State<'_, Arc<AppState>>,
    request: HistoryDimensionPageRequest,
) -> Result<RankedDimensionPage, String> {
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    let plan = resolve_time_plan(
        &request.intent,
        request.zoom,
        &request.compare,
        request.anchor_ts,
        retention_minute_days,
        retention_hour_days,
    )?;

    // Match get_history_overview's short-zoom SecondRingBuffer fast path so pagination /
    // server-side search stays consistent with the zoomed 1s/5s chart and totals.
    if plan.is_zoomed
        && plan.compare.is_none()
        && plan.display_end_ts - plan.display_start_ts <= 300
    {
        let now_ts = chrono::Utc::now().timestamp();
        let inclusive_end = (plan.display_end_ts - 1).max(plan.display_start_ts);
        let rt = state.runtime.read();
        if rt
            .second_ring
            .covers_range(plan.display_start_ts, inclusive_end, now_ts)
        {
            return history_dimension_page_from_ring(
                &rt.second_ring,
                &rt.app_icons,
                &plan,
                &request,
            );
        }
    }

    let _ = state
        .request_flush_for_query_end(plan.query_end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);
    let db_path = state.db_path.clone();

    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        query_history_dimension_page_with_plan(
            &mut conn,
            &plan,
            &request,
            &live_coverage,
            live_active_last_ts,
            retention_minute_days,
            retention_hour_days,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn inspect_time_bucket(
    state: State<'_, Arc<AppState>>,
    request: BucketInspectRequest,
) -> Result<BucketInspectionDto, String> {
    let now_ts = request
        .anchor_ts
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    if request.prefer_live_ring {
        let rt = state.runtime.read();
        let inclusive_end = (request.end_ts - 1).max(request.start_ts);
        if rt
            .second_ring
            .covers_range(request.start_ts, inclusive_end, now_ts)
        {
            return Ok(inspect_bucket_from_ring(
                &rt.second_ring,
                &rt.app_icons,
                &request,
            ));
        }
    }

    let _ = state
        .request_flush_for_query_end(request.end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);
    let db_path = state.db_path.clone();
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };

    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        inspect_bucket_from_sqlite(
            &mut conn,
            &request,
            &live_coverage,
            live_active_last_ts,
            retention_minute_days,
            retention_hour_days,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn close_connections(
    state: State<'_, Arc<AppState>>,
    ids: Option<Vec<String>>,
) -> Result<u32, String> {
    let (url, secret) = {
        let cfg = state.settings.read();
        (cfg.controller_url.clone(), cfg.secret.clone())
    };
    state
        .rest_client
        .close_connections(&url, &secret, ids)
        .await
}

#[tauri::command]
pub async fn discover_controllers() -> Result<Vec<DiscoveredBackend>, String> {
    Ok(discover_local_backends().await)
}

#[tauri::command]
pub async fn get_domain_children(
    state: State<'_, Arc<AppState>>,
    filter: TrafficFilter,
    root_domain: String,
    explicit_half_open: Option<bool>,
) -> Result<Vec<RankItem>, String> {
    let now_ts = chrono::Utc::now().timestamp();
    let half_open = explicit_half_open.unwrap_or(false);
    if !half_open {
        let rt = state.runtime.read();
        if rt
            .second_ring
            .covers_range(filter.start_ts, filter.end_ts, now_ts)
        {
            return Ok(rt.second_ring.query_domain_children(&filter, &root_domain));
        }
    }

    let filter = if half_open {
        filter
    } else {
        sqlite_filter(filter, now_ts)
    };
    let _ = state
        .request_flush_for_query_end(filter.end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let db_path = state.db_path.clone();
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        query_domain_children(
            &mut conn,
            &filter,
            &root_domain,
            retention_minute_days,
            retention_hour_days,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_app_processes(
    state: State<'_, Arc<AppState>>,
    filter: TrafficFilter,
    app_id: u32,
    explicit_half_open: Option<bool>,
) -> Result<Vec<RankItem>, String> {
    let now_ts = chrono::Utc::now().timestamp();
    let half_open = explicit_half_open.unwrap_or(false);
    if !half_open {
        let rt = state.runtime.read();
        if rt
            .second_ring
            .covers_range(filter.start_ts, filter.end_ts, now_ts)
        {
            return Ok(rt.second_ring.query_app_processes(&filter, app_id));
        }
    }

    let filter = if half_open {
        filter
    } else {
        sqlite_filter(filter, now_ts)
    };
    let _ = state
        .request_flush_for_query_end(filter.end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let db_path = state.db_path.clone();
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        query_app_processes(
            &mut conn,
            &filter,
            app_id,
            retention_minute_days,
            retention_hour_days,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_storage_stats(state: State<'_, Arc<AppState>>) -> Result<StorageStats, String> {
    let db_path = state.db_path.clone();
    let icons_dir = state.icons_dir.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_reader_connection(&db_path)?;
        query_storage_stats(&conn, &db_path, &icons_dir)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn compact_database(state: State<'_, Arc<AppState>>) -> Result<StorageStats, String> {
    let db_path = state.db_path.clone();
    let icons_dir = state.icons_dir.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_writer_connection(&db_path)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
            .map_err(|e| format!("数据库压缩失败: {e}"))?;
        query_storage_stats(&conn, &db_path, &icons_dir)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn clear_icon_cache(state: State<'_, Arc<AppState>>) -> Result<StorageStats, String> {
    let db_path = state.db_path.clone();
    let icons_dir = state.icons_dir.clone();
    let state_arc = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        if let Ok(entries) = fs::read_dir(&icons_dir) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let conn = open_writer_connection(&db_path)?;
        conn.execute("UPDATE dim_apps SET icon_cache = NULL", [])
            .map_err(|e| format!("清理图标索引失败: {e}"))?;
        state_arc.icon_cache_epoch.fetch_add(1, Ordering::Relaxed);
        query_storage_stats(&conn, &db_path, &icons_dir)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let dir = state.app_data_dir.clone();
    let _ = fs::create_dir_all(&dir);
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("无法打开 Finder: {e}"))?;
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("无法打开资源管理器: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("无法打开文件管理器: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn test_controller_connection(
    state: State<'_, Arc<AppState>>,
    controller_url: String,
    secret: String,
) -> Result<String, String> {
    let normalized = validate_and_normalize_controller_url(&controller_url)?;
    state.rest_client.fetch_version(&normalized, &secret).await
}

#[tauri::command]
pub fn get_settings(state: State<'_, Arc<AppState>>) -> AppSettings {
    state.settings.read().clone()
}

fn validate_and_normalize_controller_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Controller 地址不能为空".to_string());
    }
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(port) = trimmed.strip_prefix(':') {
        format!("http://127.0.0.1:{port}")
    } else {
        format!("http://{trimmed}")
    };
    let parsed = Url::parse(&normalized).map_err(|e| format!("无效的 Controller 地址: {e}"))?;
    match parsed.scheme() {
        "http" | "https" if parsed.host_str().is_some() => {
            Ok(normalized.trim_end_matches('/').to_string())
        }
        _ => Err("Controller 地址必须为有效的 http:// 或 https:// 地址".to_string()),
    }
}

#[tauri::command]
pub fn save_settings(
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
    mut settings: AppSettings,
) -> Result<AppSettings, String> {
    settings.controller_url = validate_and_normalize_controller_url(&settings.controller_url)?;
    settings.retention_minute_days = settings.retention_minute_days.clamp(1, 30);
    settings.retention_hour_days = settings.retention_hour_days.clamp(7, 365);
    settings.language = if settings.language == "en" {
        "en".to_string()
    } else {
        "zh".to_string()
    };
    settings.overview_refresh_sec = match settings.overview_refresh_sec {
        0 | 1 | 3 | 5 | 15 => settings.overview_refresh_sec,
        v => v.clamp(1, 60),
    };
    settings.delay_test_url = validate_and_normalize_delay_url(&settings.delay_test_url)?;
    settings.delay_test_timeout_ms = settings.delay_test_timeout_ms.clamp(1000, 15000);
    settings.proxy_sort_mode = match settings.proxy_sort_mode.as_str() {
        "delay_asc" | "name_asc" => settings.proxy_sort_mode,
        _ => "default".to_string(),
    };

    persist_settings(&state.app_data_dir, &settings)?;
    {
        let mut guard = state.settings.write();
        *guard = settings.clone();
    }
    let _ = state.settings_tx.send(settings.clone());

    // Never mutate OS login items / LaunchAgents from debug or isolated dev instances,
    // otherwise `target/debug/pico` creates a duplicate login item alongside `/Applications/Pico.app`.
    let is_isolated_dev = cfg!(debug_assertions) || std::env::var_os("PICO_DATA_DIR").is_some();
    if !is_isolated_dev {
        if settings.auto_start {
            if let Err(e) = app_handle.autolaunch().enable() {
                eprintln!("[pico] failed to enable autolaunch: {e}");
            }
        } else if let Err(e) = app_handle.autolaunch().disable() {
            eprintln!("[pico] failed to disable autolaunch: {e}");
        }
    }

    refresh_tray_presentation(&app_handle, &state);
    Ok(settings)
}

fn validate_and_normalize_delay_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(default_delay_test_url());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("无效的测速 URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https" if parsed.host_str().is_some() => Ok(trimmed.to_string()),
        _ => Err("测速 URL 必须为有效的 http:// 或 https:// 地址".to_string()),
    }
}

fn normalize_proxy_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rule" => Some("rule"),
        "global" => Some("global"),
        "direct" => Some("direct"),
        _ => None,
    }
}

fn format_display_mode(mode: &str) -> String {
    match mode {
        "global" => "Global".to_string(),
        "direct" => "Direct".to_string(),
        _ => "Rule".to_string(),
    }
}

fn is_policy_group_type(node_type: &str, has_members: bool) -> bool {
    if has_members {
        return true;
    }
    matches!(
        node_type.to_ascii_lowercase().as_str(),
        "selector" | "urltest" | "fallback" | "loadbalance" | "relay"
    )
}

fn build_proxies_and_groups(
    raw: RawProxiesResp,
    mode: &str,
) -> (Vec<ProxyNodeDto>, HashMap<String, ProxyNodeDto>) {
    let global_order: HashMap<String, usize> = raw
        .proxies
        .get("GLOBAL")
        .and_then(|g| g.all.as_ref())
        .map(|list| {
            list.iter()
                .enumerate()
                .map(|(i, name)| (name.clone(), i))
                .collect()
        })
        .unwrap_or_default();

    let mut nodes: HashMap<String, ProxyNodeDto> = HashMap::with_capacity(raw.proxies.len());
    let mut group_names: Vec<String> = Vec::new();
    let mut global_group: Option<ProxyNodeDto> = None;

    for (key, entry) in raw.proxies {
        let name = if entry.name.trim().is_empty() {
            key.clone()
        } else {
            entry.name
        };
        let all = entry.all.unwrap_or_default();
        let delay = entry
            .history
            .as_ref()
            .and_then(|h| h.last())
            .map(|h| h.delay)
            .filter(|&d| d > 0);
        let is_hidden = entry.hidden.unwrap_or(false);
        let is_group = is_policy_group_type(&entry.node_type, !all.is_empty());

        let dto = ProxyNodeDto {
            name: name.clone(),
            node_type: entry.node_type,
            now: entry.now,
            all,
            udp: entry.udp.unwrap_or(false),
            delay,
        };

        if key == "GLOBAL" {
            if is_group {
                global_group = Some(dto.clone());
            }
        } else if is_group && !is_hidden {
            group_names.push(key.clone());
        }

        nodes.insert(key, dto);
    }

    group_names.sort_by(|a, b| {
        let rank_a = global_order.get(a).copied().unwrap_or(usize::MAX);
        let rank_b = global_order.get(b).copied().unwrap_or(usize::MAX);
        rank_a.cmp(&rank_b).then_with(|| a.cmp(b))
    });

    let mut groups: Vec<ProxyNodeDto> = Vec::with_capacity(group_names.len() + 1);
    if mode == "global" {
        if let Some(g) = global_group {
            groups.push(g);
        }
    }
    for name in group_names {
        if let Some(dto) = nodes.get(&name) {
            groups.push(dto.clone());
        }
    }

    (groups, nodes)
}

fn build_provider_subscriptions(raw: RawProvidersResp) -> Vec<SubscriptionCardDto> {
    let mut cards: Vec<SubscriptionCardDto> = raw
        .providers
        .into_iter()
        .filter(|(_, p)| p.vehicle_type.eq_ignore_ascii_case("http"))
        .map(|(key, p)| {
            let id = if p.name.trim().is_empty() {
                key
            } else {
                p.name
            };
            let updated_at = p
                .updated_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp())
                .filter(|&ts| ts > 0);
            let node_count = p.proxies.as_ref().map(|v| v.len() as u32);
            let subscription_info = p.subscription_info.and_then(|info| {
                let expire = (info.expire > 0).then_some(info.expire);
                if info.total == 0 && info.upload == 0 && info.download == 0 && expire.is_none() {
                    None
                } else {
                    Some(SubscriptionInfoDto {
                        upload: info.upload,
                        download: info.download,
                        total: info.total,
                        expire,
                    })
                }
            });

            SubscriptionCardDto {
                id: id.clone(),
                name: id,
                source: "mihomo_provider".to_string(),
                is_active: true,
                can_native_update: true,
                updated_at,
                node_count,
                subscription_info,
            }
        })
        .collect();

    cards.sort_by(|a, b| a.name.cmp(&b.name));
    cards
}

async fn fetch_proxies_snapshot_inner(
    app_handle: &AppHandle,
    state: &Arc<AppState>,
) -> Result<ProxiesSnapshotDto, String> {
    let (url, secret) = {
        let cfg = state.settings.read();
        (cfg.controller_url.clone(), cfg.secret.clone())
    };

    let (configs_res, proxies_res, providers_res, local_meta_res) = tokio::join!(
        state.rest_client.fetch_configs(&url, &secret),
        state.rest_client.fetch_proxies(&url, &secret),
        state.rest_client.fetch_proxy_providers(&url, &secret),
        tokio::task::spawn_blocking(|| {
            (
                read_clash_verge_remote_profiles(),
                detect_clash_client_app(),
            )
        })
    );

    let raw_proxies = proxies_res?;
    let mode = configs_res
        .ok()
        .and_then(|c| normalize_proxy_mode(&c.mode))
        .unwrap_or("rule")
        .to_string();

    // Sync detected mode back to live state and native tray
    let display_mode = format_display_mode(&mode);
    *state.backend_mode.write() = display_mode.clone();
    {
        let mut rt = state.runtime.write();
        rt.latest_tick.backend_mode = display_mode;
    }
    refresh_tray_presentation(app_handle, state);

    let (groups, nodes) = build_proxies_and_groups(raw_proxies, &mode);
    let (verge_profiles, client_app_detected) = local_meta_res.unwrap_or_default();

    let native_subs = providers_res
        .map(build_provider_subscriptions)
        .unwrap_or_default();

    let subscriptions = if !native_subs.is_empty() {
        native_subs
    } else {
        let mut live_quotas = state.live_profile_quotas.write();
        verge_profiles
            .into_iter()
            .map(|p| {
                let mut card = p.card;
                if let Some(live) = live_quotas.get(&card.id) {
                    let profile_is_newer = card.updated_at.is_some_and(|ts| ts > live.fetched_at);
                    if profile_is_newer {
                        live_quotas.remove(&card.id);
                    } else {
                        card.subscription_info = Some(live.info.clone());
                    }
                }
                card
            })
            .collect()
    };

    Ok(ProxiesSnapshotDto {
        mode,
        groups,
        nodes,
        subscriptions,
        client_app_detected,
    })
}

#[tauri::command]
pub async fn get_proxies_snapshot(
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ProxiesSnapshotDto, String> {
    fetch_proxies_snapshot_inner(&app_handle, state.inner()).await
}

#[tauri::command]
pub async fn select_proxy_node(
    state: State<'_, Arc<AppState>>,
    group: String,
    node: String,
) -> Result<(), String> {
    let (url, secret) = {
        let cfg = state.settings.read();
        (cfg.controller_url.clone(), cfg.secret.clone())
    };
    state
        .rest_client
        .select_proxy(&url, &secret, &group, &node)
        .await
}

#[tauri::command]
pub async fn test_proxy_delay(
    state: State<'_, Arc<AppState>>,
    node: String,
) -> Result<Option<u32>, String> {
    let (url, secret, test_url, timeout_ms) = {
        let cfg = state.settings.read();
        (
            cfg.controller_url.clone(),
            cfg.secret.clone(),
            cfg.delay_test_url.clone(),
            cfg.delay_test_timeout_ms.clamp(1000, 15000),
        )
    };
    state
        .rest_client
        .test_proxy_delay(&url, &secret, &node, &test_url, timeout_ms)
        .await
}

#[tauri::command]
pub async fn test_group_delay(
    state: State<'_, Arc<AppState>>,
    group: String,
) -> Result<HashMap<String, u32>, String> {
    let (url, secret, test_url, timeout_ms) = {
        let cfg = state.settings.read();
        (
            cfg.controller_url.clone(),
            cfg.secret.clone(),
            cfg.delay_test_url.clone(),
            cfg.delay_test_timeout_ms.clamp(1000, 15000),
        )
    };
    state
        .rest_client
        .test_group_delay(&url, &secret, &group, &test_url, timeout_ms)
        .await
}

#[tauri::command]
pub async fn update_proxy_provider(
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
    name: String,
) -> Result<ProxiesSnapshotDto, String> {
    let (url, secret) = {
        let cfg = state.settings.read();
        (cfg.controller_url.clone(), cfg.secret.clone())
    };
    state
        .rest_client
        .update_proxy_provider(&url, &secret, &name)
        .await?;
    fetch_proxies_snapshot_inner(&app_handle, state.inner()).await
}

#[tauri::command]
pub async fn refresh_profile_userinfo(
    state: State<'_, Arc<AppState>>,
    profile_id: String,
) -> Result<Option<SubscriptionInfoDto>, String> {
    let profiles = tokio::task::spawn_blocking(read_clash_verge_remote_profiles)
        .await
        .map_err(|e| e.to_string())?;
    let target = profiles
        .into_iter()
        .find(|p| p.card.id == profile_id)
        .ok_or_else(|| "未找到对应的本地订阅配置".to_string())?;
    if target.url.trim().is_empty() {
        return Err("该订阅配置缺少远程链接".to_string());
    }

    let (controller_url, secret) = {
        let cfg = state.settings.read();
        (cfg.controller_url.clone(), cfg.secret.clone())
    };
    let local_proxy_port = state
        .rest_client
        .fetch_configs(&controller_url, &secret)
        .await
        .ok()
        .and_then(|c| {
            if c.mixed_port > 0 {
                Some(c.mixed_port)
            } else if c.port > 0 {
                Some(c.port)
            } else {
                None
            }
        });

    let result =
        fetch_subscription_userinfo(&target.url, target.prefer_proxy, local_proxy_port).await?;
    if let Some(ref info) = result {
        state.live_profile_quotas.write().insert(
            profile_id,
            LiveProfileQuota {
                info: info.clone(),
                fetched_at: chrono::Utc::now().timestamp(),
            },
        );
    }
    Ok(result)
}

#[tauri::command]
pub fn open_clash_client(client_name: String) -> Result<(), String> {
    launch_clash_client(&client_name)
}
