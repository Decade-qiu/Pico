use crate::collector::second_ring::is_live_preset;
use crate::config::{default_delay_test_url, persist_settings, AppSettings, RecentProxySwitch};
use crate::db::history::{
    history_dimension_page_from_ring, history_overview_from_ring, inspect_bucket_from_ring,
    inspect_bucket_from_sqlite, query_history_dimension_page_with_plan,
    query_history_overview_with_plan, BucketInspectRequest, BucketInspectionDto,
    HistoryDimensionPageRequest, HistoryOverviewRequest, HistoryOverviewSnapshot,
    RankedDimensionPage,
};
use crate::db::open_writer_connection;
use crate::db::query::{
    query_app_processes, query_domain_children, query_overview_snapshot, query_storage_stats,
    OverviewSnapshot, RankItem, StorageStats, TrafficFilter,
};
use crate::db::routing::{
    audit_detail_from_ring, entity_profile_from_ring, query_audit_detail_with_plan,
    query_entity_profile_with_plan, query_routing_audit_with_plan, routing_audit_from_ring,
    AuditDetail, AuditDetailResponse, EntityProfileRequest, EntityProfileResponse,
    RoutingAuditRequest, RoutingAuditResponse,
};
use crate::db::saved_views::{
    delete_saved_view as db_delete_saved_view, list_saved_views as db_list_saved_views,
    quick_search_entities as db_quick_search_entities,
    resolve_saved_view_chips as db_resolve_saved_view_chips,
    upsert_saved_view as db_upsert_saved_view, QuickSearchItemDto, ResolvedSavedViewChipsDto,
    SavedFilterChip, SavedViewDto, MAX_QUICK_SEARCH_LIMIT,
};
use crate::db::time_range::{resolve_time_plan, validate_custom_local_range, LocalTimeValidation};
use crate::discovery::{discover_local_backends, DiscoveredBackend};
use crate::macos::tray::refresh_tray_presentation;
use crate::macos::window::{MainWindow, WindowSession};
use crate::mihomo::client::{format_display_mode, normalize_proxy_mode};
use crate::mihomo::logs::{Action as LogAction, Batch as LogBatch, Cursor as LogCursor};
use crate::mihomo::models::{
    ProxiesSnapshotDto, ProxyNodeDto, RawProvidersResp, RawProxiesResp, SubscriptionCardDto,
    SubscriptionInfoDto,
};
use crate::state::{
    build_proxy_switch_check, classify_switch_connections, AppState, SwitchCheckReportDto,
    SwitchCheckSummaryDto,
};
use crate::{config::Source, core_manager::Status, mihomo::transport::Endpoint};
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

#[tauri::command]
pub async fn open_log_view(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<Option<LogBatch>, String> {
    require_main(&window)?;
    Ok(state.monitor.is_visible().then(|| state.logs.open_view()))
}

#[tauri::command]
pub async fn detach_log_view(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    view: u64,
) -> Result<(), String> {
    require_main(&window)?;
    state.logs.detach(Some(view));
    Ok(())
}

#[tauri::command]
pub async fn control_logs(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    cursor: LogCursor,
    action: LogAction,
) -> Result<Option<LogBatch>, String> {
    require_main(&window)?;
    if state.explicit_quit.load(Ordering::Acquire) {
        return Ok(None);
    }
    Ok(state.logs.control(cursor, action, &state.core.endpoint))
}

#[tauri::command]
pub async fn next_log_batch(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    cursor: LogCursor,
) -> Result<Option<LogBatch>, String> {
    require_main(&window)?;
    Ok(state.logs.next(cursor).await)
}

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
    automatic: Option<bool>,
) -> Result<OverviewSnapshot, String> {
    // A fully buffered window can serve both the chart and the rankings from memory.
    let now_ts = chrono::Utc::now().timestamp();
    let partial_series = {
        let (ring, icons) = state.live_snapshot();
        if ring.covers_range(filter.start_ts, filter.end_ts, now_ts) {
            return Ok(ring.query_overview(&filter, &domain_mode, &proxy_mode, &icons));
        }
        ring.partial_live_series(&filter, now_ts)
    };

    let filter = sqlite_filter(filter, now_ts);
    // While a live preset is warming up, the chart already comes from the
    // ring. Only automatic ticks may reuse rankings committed <5 seconds ago.
    let age = now_ts.saturating_sub(state.last_minute_commit_ts.load(Ordering::Acquire));
    if automatic != Some(true)
        || partial_series.is_none()
        || !(0..crate::collector::engine::FOREGROUND_FLUSH_INTERVAL_SEC).contains(&age)
    {
        state.request_flush_and_wait(FOREGROUND_FLUSH_TIMEOUT).await;
    }

    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    state
        .readers
        .read(move |conn| {
            let mut snapshot = query_overview_snapshot(
                conn,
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
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn validate_custom_range(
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
        let (ring, icons) = state.live_snapshot();
        if ring.covers_range(plan.display_start_ts, inclusive_end, now_ts) {
            return Ok(history_overview_from_ring(&ring, &icons, &plan, &request));
        }
    }

    // Flush at most once, and skip flushing completely for pure past intervals with no pending write dependency.
    let flushed_ok = state
        .request_flush_for_query_end(plan.query_end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;
    let stale_flush_timeout = !flushed_ok;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);

    state
        .readers
        .read(move |conn| {
            query_history_overview_with_plan(
                conn,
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
        let (ring, icons) = state.live_snapshot();
        if ring.covers_range(plan.display_start_ts, inclusive_end, now_ts) {
            return history_dimension_page_from_ring(&ring, &icons, &plan, &request);
        }
    }

    let _ = state
        .request_flush_for_query_end(plan.query_end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);

    state
        .readers
        .read(move |conn| {
            query_history_dimension_page_with_plan(
                conn,
                &plan,
                &request,
                &live_coverage,
                live_active_last_ts,
                retention_minute_days,
                retention_hour_days,
            )
        })
        .await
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
        let (ring, icons) = state.live_snapshot();
        let inclusive_end = (request.end_ts - 1).max(request.start_ts);
        if ring.covers_range(request.start_ts, inclusive_end, now_ts) {
            return Ok(inspect_bucket_from_ring(&ring, &icons, &request));
        }
    }

    let _ = state
        .request_flush_for_query_end(request.end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };

    state
        .readers
        .read(move |conn| {
            inspect_bucket_from_sqlite(
                conn,
                &request,
                &live_coverage,
                live_active_last_ts,
                retention_minute_days,
                retention_hour_days,
            )
        })
        .await
}

#[tauri::command]
pub async fn get_entity_profile(
    state: State<'_, Arc<AppState>>,
    request: EntityProfileRequest,
) -> Result<EntityProfileResponse, String> {
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    let plan = resolve_time_plan(
        &request.intent,
        request.zoom,
        &crate::db::time_range::CompareConfig::default(),
        request.anchor_ts,
        retention_minute_days,
        retention_hour_days,
    )?;

    if plan.display_end_ts - plan.display_start_ts <= 300 {
        let now_ts = chrono::Utc::now().timestamp();
        let inclusive_end = (plan.display_end_ts - 1).max(plan.display_start_ts);
        let (ring, icons) = state.live_snapshot();
        if ring.covers_range(plan.display_start_ts, inclusive_end, now_ts) {
            return Ok(entity_profile_from_ring(&ring, &icons, &plan, &request));
        }
    }

    let _ = state
        .request_flush_for_query_end(plan.query_end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    let live_coverage = state.live_coverage.read().clone();
    let live_active_last_ts = state.live_coverage_last_frame_ts.load(Ordering::Acquire);

    state
        .readers
        .read(move |conn| {
            query_entity_profile_with_plan(
                conn,
                &plan,
                &request,
                &live_coverage,
                live_active_last_ts,
                retention_minute_days,
                retention_hour_days,
            )
        })
        .await
}

#[tauri::command]
pub async fn get_routing_audit(
    state: State<'_, Arc<AppState>>,
    request: RoutingAuditRequest,
) -> Result<RoutingAuditResponse, String> {
    run_audit(
        &state,
        request,
        routing_audit_from_ring,
        query_routing_audit_with_plan,
    )
    .await
}

#[tauri::command]
pub async fn get_routing_audit_detail(
    state: State<'_, Arc<AppState>>,
    request: RoutingAuditRequest,
    detail: AuditDetail,
) -> Result<AuditDetailResponse, String> {
    let live_detail = detail.clone();
    run_audit(
        &state,
        request,
        move |ring, icons, plan, req| audit_detail_from_ring(ring, icons, plan, req, &live_detail),
        move |conn, plan, req| query_audit_detail_with_plan(conn, plan, req, &detail),
    )
    .await
}

async fn run_audit<T: Send + 'static>(
    state: &AppState,
    request: RoutingAuditRequest,
    live: impl FnOnce(
            &crate::collector::second_ring::SecondRingBuffer,
            &rustc_hash::FxHashMap<u32, String>,
            &crate::db::time_range::ResolvedTimePlan,
            &RoutingAuditRequest,
        ) -> Result<T, String>
        + Send,
    history: impl FnOnce(
            &mut rusqlite::Connection,
            &crate::db::time_range::ResolvedTimePlan,
            &RoutingAuditRequest,
        ) -> Result<T, String>
        + Send
        + 'static,
) -> Result<T, String> {
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    let plan = resolve_time_plan(
        &request.intent,
        request.zoom,
        &crate::db::time_range::CompareConfig::default(),
        request.anchor_ts,
        retention_minute_days,
        retention_hour_days,
    )?;

    if plan.display_end_ts - plan.display_start_ts <= 300 {
        let now_ts = chrono::Utc::now().timestamp();
        let inclusive_end = (plan.display_end_ts - 1).max(plan.display_start_ts);
        let (ring, icons) = state.live_snapshot();
        if ring.covers_range(plan.display_start_ts, inclusive_end, now_ts) {
            return live(&ring, &icons, &plan, &request);
        }
    }

    let _ = state
        .request_flush_for_query_end(plan.query_end_ts, FOREGROUND_FLUSH_TIMEOUT)
        .await;

    state
        .readers
        .read(move |conn| history(conn, &plan, &request))
        .await
}

#[tauri::command]
pub async fn close_connections(
    window: tauri::WebviewWindow,
    generation: u64,
    state: State<'_, Arc<AppState>>,
    ids: Option<Vec<String>>,
) -> Result<u32, String> {
    require_main(&window)?;

    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let e = state.core.target()?;
    e.client.close_connections(&e.url, &e.secret, ids).await
}

#[tauri::command]
pub async fn discover_controllers(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<DiscoveredBackend>, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    state.core.external()?;
    let results = discover_local_backends().await?;
    *state.core.discovered.write() = results.clone();
    Ok(results)
}

#[tauri::command]
pub async fn manage_core_service(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    action: crate::core_manager::service::Action,
    generation: u64,
) -> Result<Status, String> {
    require_main(&window)?;
    state.manage_service(action, generation).await
}

#[tauri::command]
pub async fn manage_tun(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    action: crate::core_manager::tun::Action,
    generation: u64,
) -> Result<Status, String> {
    require_main(&window)?;
    state.tun_action(action, generation).await
}

#[tauri::command]
pub async fn get_core_status(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<Status, String> {
    require_main(&window)?;
    Ok(state.core.status())
}
#[tauri::command]
pub async fn import_core_profile(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    url: Option<String>,
    generation: u64,
) -> Result<Status, String> {
    require_main(&window)?;
    state.expect_core(generation)?;
    if let Some(url) = url {
        return state.import(None, Some(url), generation).await;
    }
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Mihomo YAML", &["yaml", "yml"])
        .pick_file()
        .await
    else {
        return Ok(state.core.status());
    };
    let path = file.path().to_owned();
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local")
        .to_owned();
    let text = tokio::task::spawn_blocking(move || crate::core_manager::read_profile(&path))
        .await
        .map_err(|_| "missing_file")??;
    let status = state.import(Some(text.clone()), None, generation).await?;
    {
        let _guard = state.mode_switch_lock.lock().await;
        let _ = crate::profiles::sync_legacy_import(&state.app_data_dir, &name, text.as_bytes());
    }
    Ok(status)
}
#[tauri::command]
pub async fn activate_profile(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    draft: String,
    generation: u64,
    port: Option<u16>,
) -> Result<Status, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    let status = state
        .activate_locked(generation, Some(draft.clone()), false, port, None)
        .await?;
    let _ = crate::profiles::bind_active(&state.app_data_dir, &draft);
    let _ = crate::profiles::restore_selections(&state).await;
    Ok(status)
}
#[tauri::command]
pub async fn list_profiles(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::migrate_legacy(&state.app_data_dir)?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn import_remote_profile(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    url: String,
    options: crate::profiles::ProfileOptions,
    copy: bool,
    generation: u64,
) -> Result<String, String> {
    require_main(&window)?;
    state.expect_core(generation)?;
    crate::profiles::create_remote(&state, &url, options, copy, generation).await
}
#[tauri::command]
pub async fn import_local_profile_file(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    state.expect_core(generation)?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Mihomo YAML", &["yaml", "yml"])
        .pick_file()
        .await
    else {
        return Ok(
            crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir)
        );
    };
    let path = file.path().to_owned();
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local")
        .to_owned();
    let text = tokio::task::spawn_blocking(move || crate::core_manager::read_profile(&path))
        .await
        .map_err(|_| "missing_file")??;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::import_local_bytes(&state.app_data_dir, &name, text.as_bytes())?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn update_profile(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    generation: u64,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    state.expect_core(generation)?;
    crate::profiles::refresh(&state, &uid, generation, false).await?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn set_profile_editing(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    session: String,
    editing: bool,
) -> Result<(), String> {
    require_main(&window)?;
    crate::profiles::set_editing(&state, &uid, &session, editing).await
}
#[tauri::command]
pub async fn read_profile_document(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
) -> Result<crate::profiles::Document, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::read_document(&state.app_data_dir, &uid)
}
#[tauri::command]
pub async fn save_profile_draft(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    version: String,
    body: Option<String>,
) -> Result<crate::profiles::Document, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::save_draft(&state.app_data_dir, &uid, &version, body)
}
#[tauri::command]
pub async fn copy_profile_local(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    version: String,
    body: String,
) -> Result<String, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::copy_local(&state.app_data_dir, &uid, &version, &body)
}
#[tauri::command]
pub async fn preview_profile_change(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    version: String,
    change: crate::profiles::Change,
    generation: u64,
) -> Result<crate::profiles::PreviewRuntime, String> {
    require_main(&window)?;
    crate::profiles::preview_change(&state, &uid, &version, change, generation).await
}
#[tauri::command]
pub async fn update_profile_meta(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    options: crate::profiles::ProfileOptions,
    version: String,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::Catalog::load(&state.app_data_dir)?
        .get(&uid)?
        .expect(&version)?;
    crate::profiles::update_meta(
        &state.app_data_dir,
        &uid,
        options.name,
        options.download,
        options.user_interval_min,
        options.auto_update,
    )?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn delete_profile(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    version: String,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::Catalog::load(&state.app_data_dir)?
        .get(&uid)?
        .expect(&version)?;
    crate::profiles::delete_profile(&state.app_data_dir, &uid)?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn preview_runtime_config(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    current: bool,
) -> Result<crate::profiles::PreviewRuntime, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    let force_always = state.settings.read().core_find_process_mode != "profile";
    if current {
        return crate::profiles::current_preview(&state, &uid);
    }
    crate::profiles::preview_saved(
        &state.app_data_dir,
        &uid,
        force_always,
        state.core.generation(),
    )
    .await
}
#[tauri::command]
pub async fn read_active_runtime_yaml(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<crate::core_manager::ActiveRuntimeYaml, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    state.read_active_runtime_yaml()
}
#[tauri::command]
pub async fn authorize_profile_script(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    scope: String,
    uid: Option<String>,
    digest: String,
    version: String,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    let catalog = crate::profiles::Catalog::load(&state.app_data_dir)?;
    if let Some(uid) = uid.as_deref() {
        catalog.get(uid)?.expect(&version)?;
    } else if scope == "global" {
        if catalog.global_version() != version {
            return Err("stale".into());
        }
    } else {
        return Err("missing_profile".into());
    }
    crate::profiles::authorize_script(&state.app_data_dir, &scope, uid.as_deref(), &digest)?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn revoke_profile_script_authorization(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    scope: String,
    uid: Option<String>,
    digest: Option<String>,
) -> Result<crate::profiles::ProfileList, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::revoke_script_authorization(
        &state.app_data_dir,
        &scope,
        uid.as_deref(),
        digest.as_deref(),
    )?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}
#[tauri::command]
pub async fn read_profile_workspace(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    scope: String,
    uid: Option<String>,
) -> Result<crate::profiles::EditorWorkspace, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::migrate_legacy(&state.app_data_dir)?;
    crate::profiles::read_workspace(&state.app_data_dir, &scope, uid.as_deref()).await
}
#[tauri::command]
pub async fn save_profile_workspace_draft(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    request: crate::profiles::DraftSaveRequest,
) -> Result<crate::profiles::EditorWorkspace, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::save_workspace_draft(
        &state.app_data_dir,
        &request.scope,
        request.uid.as_deref(),
        &request.version,
        &request.doc_kind,
        request.body,
        request.pico_rules,
    )
    .await
}
#[tauri::command]
pub async fn preview_profile_workspace(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    scope: String,
    uid: Option<String>,
    version: String,
    payload: crate::profiles::EditorPayload,
    generation: u64,
) -> Result<crate::profiles::EditorPreview, String> {
    require_main(&window)?;
    crate::profiles::preview_workspace(
        &state,
        &scope,
        uid.as_deref(),
        &version,
        payload,
        generation,
    )
    .await
}
#[tauri::command]
pub async fn apply_profile_workspace(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    preview_token: String,
    generation: u64,
) -> Result<Status, String> {
    require_main(&window)?;
    crate::profiles::apply_workspace(&state, &preview_token, generation).await
}
#[tauri::command]
pub async fn test_profile_workspace_script(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    scope: String,
    uid: Option<String>,
    sample_uid: String,
    body: String,
    generation: u64,
) -> Result<crate::profiles::ScriptTestResult, String> {
    require_main(&window)?;
    crate::profiles::test_workspace_script(
        &state,
        &scope,
        uid.as_deref(),
        &sample_uid,
        &body,
        generation,
    )
    .await
}
#[tauri::command]
pub async fn test_profile_script(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
) -> Result<crate::profiles::PreviewRuntime, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    let force_always = state.settings.read().core_find_process_mode != "profile";
    let preview = crate::profiles::preview_saved(
        &state.app_data_dir,
        &uid,
        force_always,
        state.core.generation(),
    )
    .await?;
    if preview.scripts.iter().any(|script| !script.authorized) {
        return Err("script_unauthorized".into());
    }
    Ok(preview)
}
#[tauri::command]
pub async fn activate_saved_profile(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    uid: String,
    generation: u64,
    preview_token: String,
    revision: String,
) -> Result<Status, String> {
    require_main(&window)?;
    crate::profiles::confirm(&state, &uid, &preview_token, &revision, generation).await
}
#[tauri::command]
pub async fn get_geo_status(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<crate::core_manager::geo::GeoStatus, String> {
    require_main(&window)?;
    let state = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || state.geo_status())
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn update_geo(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
) -> Result<crate::core_manager::geo::GeoStatus, String> {
    require_main(&window)?;
    state.update_geo(generation).await
}
#[tauri::command]
pub async fn restart_core(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
    port: Option<u16>,
) -> Result<Status, String> {
    require_main(&window)?;
    state.activate(generation, None, true, port).await
}
#[tauri::command]
pub async fn clear_core_owner_conflict(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
) -> Result<Status, String> {
    require_main(&window)?;
    state.clear_owner_conflict(generation).await
}
#[tauri::command]
pub async fn reclaim_core_owner_conflict(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
) -> Result<Status, String> {
    require_main(&window)?;
    state.reclaim_owner_conflict(generation).await
}
#[tauri::command]
pub async fn leave_managed_core(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
    resume: bool,
) -> Result<Status, String> {
    require_main(&window)?;
    state.leave_core(generation, resume).await
}

#[tauri::command]
pub async fn get_system_proxy_status(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<crate::sysproxy_mgr::SysProxyStatus, String> {
    require_main(&window)?;
    state.sync_sysproxy_core_hint();
    Ok(state.sysproxy.refresh_status().await)
}

#[tauri::command]
pub async fn cancel_system_proxy_pac_confirmation(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<crate::sysproxy_mgr::SysProxyStatus, String> {
    require_main(&window)?;
    state.sync_sysproxy_core_hint();
    Ok(state.sysproxy.cancel_pac_confirmation().await)
}

#[tauri::command]
pub async fn set_system_proxy(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
    enabled: bool,
    confirm_token: Option<String>,
) -> Result<crate::sysproxy_mgr::SysProxyStatus, String> {
    require_main(&window)?;
    state
        .set_system_proxy_checked(generation, enabled, confirm_token)
        .await
}

#[tauri::command]
pub async fn restore_system_proxy(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    force_restore_ambiguous: Option<bool>,
) -> Result<crate::sysproxy_mgr::SysProxyStatus, String> {
    require_main(&window)?;
    state
        .restore_system_proxy_checked(force_restore_ambiguous)
        .await
}

#[tauri::command]
pub async fn reset_sysproxy_bypass(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    generation: u64,
) -> Result<crate::sysproxy_mgr::SysProxyStatus, String> {
    require_main(&window)?;
    state.reset_sysproxy_bypass_checked(generation).await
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
        let ring = state.runtime.read().second_ring.clone();
        if ring.covers_range(filter.start_ts, filter.end_ts, now_ts) {
            return Ok(ring.query_domain_children(&filter, &root_domain));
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

    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    state
        .readers
        .read(move |conn| {
            query_domain_children(
                conn,
                &filter,
                &root_domain,
                retention_minute_days,
                retention_hour_days,
            )
        })
        .await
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
        let ring = state.runtime.read().second_ring.clone();
        if ring.covers_range(filter.start_ts, filter.end_ts, now_ts) {
            return Ok(ring.query_app_processes(&filter, app_id));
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

    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    state
        .readers
        .read(move |conn| {
            query_app_processes(
                conn,
                &filter,
                app_id,
                retention_minute_days,
                retention_hour_days,
            )
        })
        .await
}

#[tauri::command]
pub async fn get_storage_stats(state: State<'_, Arc<AppState>>) -> Result<StorageStats, String> {
    let db_path = state.db_path.clone();
    let icons_dir = state.icons_dir.clone();
    state
        .readers
        .read(move |conn| query_storage_stats(conn, &db_path, &icons_dir))
        .await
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
    window: tauri::WebviewWindow,
    discovered: bool,
    state: State<'_, Arc<AppState>>,
    controller_url: String,
    secret: String,
) -> Result<String, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;

    state.core.external()?;
    let normalized = validate_and_normalize_controller_url(&controller_url)?;
    let secret = state
        .core
        .credentials(&state.settings.read(), &normalized, &secret, discovered);
    let e = Endpoint::external(normalized, secret)?;
    e.client
        .fetch_version(&e.url, &e.secret)
        .await
        .map_err(|_| "external_offline".into())
}

fn public_settings(mut cfg: AppSettings) -> AppSettings {
    cfg.secret.clear();
    cfg.socket_path = None;
    cfg
}

#[tauri::command]
pub async fn get_settings(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<AppSettings, String> {
    require_main(&window)?;
    Ok(public_settings(state.settings.read().clone()))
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
        "http" | "https"
            if parsed.host_str().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.query().is_none()
                && parsed.fragment().is_none() =>
        {
            Ok(normalized.trim_end_matches('/').to_string())
        }
        _ => Err("Controller 地址必须为有效的 http:// 或 https:// 地址".to_string()),
    }
}

#[tauri::command]
pub async fn save_settings(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
    patch: serde_json::Map<String, serde_json::Value>,
    revision: u64,
    discovered: bool,
) -> Result<AppSettings, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(state.core.generation())?;
    let current = state.settings.read().clone();
    if current.revision != revision {
        return Err("stale".into());
    }
    let edit_connection = patch.contains_key("controllerUrl");
    let patch_has_bypass = patch.contains_key("sysproxyBypass");
    if edit_connection {
        state.core.external()?;
    }
    let mut value = serde_json::to_value(&current).map_err(|_| "settings")?;
    if edit_connection {
        // A retained secret is only eligible for the same normalized origin.
        value["secret"] = "".into();
    }
    for (key, val) in patch {
        if !matches!(
            key.as_str(),
            "source" | "schemaVersion" | "revision" | "recentProxySwitches" | "socketPath"
        ) && (key != "secret" || edit_connection)
        {
            value[&key] = val;
        }
    }
    let mut settings = serde_json::from_value::<AppSettings>(value).map_err(|_| "settings")?;
    let next_endpoint = if edit_connection {
        settings.controller_url = validate_and_normalize_controller_url(&settings.controller_url)?;
        settings.secret = state.core.credentials(
            &current,
            &settings.controller_url,
            &settings.secret,
            discovered,
        );
        settings.source = Source::External;
        settings.socket_path = None;
        let e = Endpoint::external(settings.controller_url.clone(), settings.secret.clone())?;
        e.client
            .fetch_version(&e.url, &e.secret)
            .await
            .map_err(|_| "external_offline")?;
        Some(e)
    } else {
        None
    };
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
    settings.sysproxy_guard_interval_sec = settings.sysproxy_guard_interval_sec.clamp(10, 300);
    settings.sysproxy_bypass =
        crate::sysproxy_mgr::sanitize_bypass_list(&settings.sysproxy_bypass)?;
    settings.core_find_process_mode = if settings.core_find_process_mode == "profile" {
        "profile".to_string()
    } else {
        "always".to_string()
    };
    settings.proxy_sort_mode = match settings.proxy_sort_mode.as_str() {
        "delay_asc" | "name_asc" => settings.proxy_sort_mode,
        _ => "default".to_string(),
    };
    crate::appearance::normalize_settings(&mut settings);
    let mut seen_favs = std::collections::HashSet::new();
    settings.favorite_nodes.retain(|n| {
        let trimmed = n.trim();
        !trimmed.is_empty() && seen_favs.insert(trimmed.to_string())
    });
    settings.favorite_nodes.truncate(200);
    settings.show_tray_speed = settings.monitor.mihomo();
    let login_changed;
    let window_appearance_changed;
    let sysproxy_prefs_changed;
    let sysproxy_bypass_changed;
    let find_process_pref_changed;
    let only_find_process_changed;
    // `recent_proxy_switches` is backend-owned (recorded by `select_proxy_node`), so preserve
    // the authoritative server copy to avoid overwriting freshly recorded switches with a stale
    // frontend snapshot during concurrent `save_settings` calls.
    {
        let mut guard = state.settings.write();
        settings.recent_proxy_switches = guard.recent_proxy_switches.clone();
        let settings_unchanged = settings == *guard;
        let needs_bypass_retry =
            patch_has_bypass && state.sysproxy.bypass_needs_apply(&settings.sysproxy_bypass);
        if settings_unchanged && !needs_bypass_retry {
            return Ok(public_settings(settings));
        }
        login_changed = settings.auto_start != guard.auto_start;
        window_appearance_changed = guard.appearance_mode != settings.appearance_mode
            || guard.theme_id != settings.theme_id
            || guard.vibrancy != settings.vibrancy;
        sysproxy_bypass_changed =
            guard.sysproxy_bypass != settings.sysproxy_bypass || needs_bypass_retry;
        sysproxy_prefs_changed = sysproxy_bypass_changed
            || guard.sysproxy_guard != settings.sysproxy_guard
            || guard.sysproxy_guard_interval_sec != settings.sysproxy_guard_interval_sec
            || guard.sysproxy_auto_enable != settings.sysproxy_auto_enable;
        find_process_pref_changed = guard.core_find_process_mode != settings.core_find_process_mode;
        only_find_process_changed = find_process_pref_changed && {
            let mut probe = guard.clone();
            probe.core_find_process_mode = settings.core_find_process_mode.clone();
            probe == settings
        };
        if !settings_unchanged {
            settings.revision += 1;
            persist_settings(&state.app_data_dir, &settings)?;
            if guard.privacy_mode != settings.privacy_mode {
                state.logs.privacy(settings.privacy_mode);
            }
            *guard = settings.clone();
        }
    }
    if sysproxy_prefs_changed {
        state.sysproxy.sync_preferences(&settings);
        if sysproxy_bypass_changed {
            // Pure OS bypass update never reloads Mihomo core. Surface OS apply errors so the UI
            // does not report success and can retry the exact same bypass list.
            state
                .sysproxy
                .apply_bypass_if_active(&settings.sysproxy_bypass)
                .await?;
        }
    }
    if let Some(e) = next_endpoint
        .filter(|_| crate::collector::engine::connection_settings_changed(&current, &settings))
    {
        state.change_endpoint(Some(e), Source::External);
    }
    if window_appearance_changed {
        crate::appearance::apply_to_app(&app_handle, &settings);
    }

    // Never mutate OS login items / LaunchAgents from debug or isolated dev instances,
    // otherwise `target/debug/pico` creates a duplicate login item alongside `/Applications/Pico.app`.
    let is_isolated_dev = cfg!(debug_assertions) || std::env::var_os("PICO_DATA_DIR").is_some();
    state.monitor.changed.notify_one();
    if login_changed && !is_isolated_dev {
        if settings.auto_start {
            if let Err(e) = app_handle.autolaunch().enable() {
                eprintln!("[pico] failed to enable autolaunch: {e}");
            }
        } else if let Err(e) = app_handle.autolaunch().disable() {
            eprintln!("[pico] failed to disable autolaunch: {e}");
        }
    }

    refresh_tray_presentation(&app_handle, &state);
    drop(_guard);
    if find_process_pref_changed && state.core.ready() && settings.source == Source::Managed {
        if let Err(err) = state
            .activate(state.core.generation(), None, false, None)
            .await
        {
            // Roll back `core_find_process_mode` (and restore `revision` when it was the sole
            // modified field with no concurrent save) so callers never get stuck with a stale revision.
            let _rb_guard = state.mode_switch_lock.lock().await;
            let mut guard = state.settings.write();
            if guard.revision == settings.revision {
                let mut rolled = guard.clone();
                rolled.core_find_process_mode = current.core_find_process_mode.clone();
                if only_find_process_changed {
                    rolled.revision = current.revision;
                } else {
                    rolled.revision += 1;
                }
                if persist_settings(&state.app_data_dir, &rolled).is_ok() {
                    *guard = rolled;
                }
            }
            return Err(err);
        }
    }
    Ok(public_settings(settings))
}

#[tauri::command]
pub fn apply_window_appearance(
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
    appearance_mode: Option<String>,
    theme_id: Option<String>,
    vibrancy: Option<String>,
) -> Result<(), String> {
    let mut settings = state.settings.read().clone();
    if let Some(mode) = appearance_mode {
        settings.appearance_mode = mode;
    }
    if let Some(theme) = theme_id {
        settings.theme_id = theme;
    }
    if let Some(vibrancy_mode) = vibrancy {
        settings.vibrancy = vibrancy_mode;
    }
    crate::appearance::normalize_settings(&mut settings);
    crate::appearance::apply_to_app(&app_handle, &settings);
    Ok(())
}

fn validate_and_normalize_delay_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(default_delay_test_url());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("无效的测速 URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https"
            if parsed.host_str().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.query().is_none()
                && parsed.fragment().is_none() =>
        {
            Ok(trimmed.to_string())
        }
        _ => Err("测速 URL 必须为有效的 http:// 或 https:// 地址".to_string()),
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
        // Preserve a failed probe (0) separately from an untested node (None).
        let delay = entry
            .history
            .as_ref()
            .and_then(|h| h.last())
            .map(|h| h.delay);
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

fn build_provider_subscriptions(raw: RawProvidersResp, staged: bool) -> Vec<SubscriptionCardDto> {
    let mut cards: Vec<SubscriptionCardDto> = raw
        .providers
        .into_iter()
        .filter(|(_, p)| {
            p.vehicle_type.eq_ignore_ascii_case("http")
                || (staged && p.vehicle_type.eq_ignore_ascii_case("file"))
        })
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
    let generation = state.core.generation();
    let target = state.core.target()?;
    let (url, secret) = (target.url, target.secret);
    let mode_epoch = state.backend_mode_epoch.load(Ordering::Acquire);
    let (configs_res, proxies_res, providers_res) = tokio::join!(
        target.client.fetch_configs(&url, &secret),
        target.client.fetch_proxies(&url, &secret),
        target.client.fetch_proxy_providers(&url, &secret),
    );
    state.expect_core(generation)?;
    let raw_proxies = proxies_res?;
    let fetched_mode = configs_res.ok().and_then(|c| normalize_proxy_mode(&c.mode));

    let mode = if state.backend_mode_epoch.load(Ordering::Acquire) == mode_epoch {
        let m = fetched_mode.unwrap_or("rule").to_string();
        // Sync detected mode back to live state and native tray
        let display_mode = format_display_mode(&m);
        *state.backend_mode.write() = display_mode.clone();
        {
            let mut rt = state.runtime.write();
            rt.latest_tick.backend_mode = display_mode;
        }
        refresh_tray_presentation(app_handle, state);
        m
    } else {
        normalize_proxy_mode(&state.backend_mode.read())
            .unwrap_or("rule")
            .to_string()
    };

    let (groups, nodes) = build_proxies_and_groups(raw_proxies, &mode);
    let subscriptions = providers_res
        .map(|raw| {
            build_provider_subscriptions(
                raw,
                target.ipc.is_some() && crate::core_manager::service::required(),
            )
        })
        .unwrap_or_default();

    Ok(ProxiesSnapshotDto {
        mode,
        groups,
        nodes,
        subscriptions,
    })
}

pub async fn apply_proxy_mode(
    app_handle: &AppHandle,
    state: &Arc<AppState>,
    raw_mode: &str,
    generation: u64,
) -> Result<String, String> {
    let canonical =
        normalize_proxy_mode(raw_mode).ok_or_else(|| format!("不支持的路由模式: {raw_mode}"))?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let endpoint = state.core.target()?;
    state.set_mode_checked(&endpoint, canonical).await?;
    let display_mode = format_display_mode(canonical);
    refresh_tray_presentation(app_handle, state);
    Ok(display_mode)
}

#[tauri::command]
pub async fn set_proxy_mode(
    window: tauri::WebviewWindow,
    generation: u64,
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
    mode: String,
) -> Result<String, String> {
    require_main(&window)?;

    apply_proxy_mode(&app_handle, state.inner(), &mode, generation).await
}

#[tauri::command]
pub async fn get_proxies_snapshot(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ProxiesSnapshotDto, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;

    fetch_proxies_snapshot_inner(&app_handle, state.inner()).await
}

#[tauri::command]
pub async fn select_proxy_node(
    window: tauri::WebviewWindow,
    generation: u64,
    state: State<'_, Arc<AppState>>,
    group: String,
    node: String,
    from_node: Option<String>,
) -> Result<Option<SwitchCheckSummaryDto>, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;

    let target = state.core.target()?;
    // Take an on-demand in-memory snapshot right before the switch confirmation so idle
    // frames carry zero snapshot overhead.
    let ws_epoch_before = state.ws_session_epoch.load(Ordering::Acquire);
    let pre_snapshot = state
        .request_live_conns_snapshot(Duration::from_millis(500))
        .await;

    state.select_checked(&target, &group, &node).await?;
    if target.ipc.is_some() {
        if let Some(uid) = crate::profiles::Catalog::load(&state.app_data_dir)?.current {
            crate::profiles::save_selection(&state.app_data_dir, &uid, &group, &node)?;
        }
    }
    let switched_at = chrono::Utc::now().timestamp();

    // Record recent switch in settings (bounded to 12 deduplicated entries)
    let mut cfg = state.settings.write();
    cfg.recent_proxy_switches
        .retain(|entry| !(entry.group == group && entry.node == node));
    cfg.recent_proxy_switches.insert(
        0,
        RecentProxySwitch {
            group: group.clone(),
            node: node.clone(),
            switched_at,
        },
    );
    cfg.recent_proxy_switches.truncate(12);
    if let Err(err) = persist_settings(&state.app_data_dir, &cfg) {
        // The controller has already switched. Keep the in-memory record.
        eprintln!("[pico] could not persist recent proxy switch: {err}");
    }
    let mut current = state.switch_check.write();
    let ws_epoch_after = state.ws_session_epoch.load(Ordering::Acquire);
    if ws_epoch_after == ws_epoch_before {
        if let Some(snapshot) = pre_snapshot {
            let check_id = state.next_switch_check_id.fetch_add(1, Ordering::Relaxed);
            let check = build_proxy_switch_check(
                check_id,
                group,
                from_node,
                node,
                switched_at,
                ws_epoch_after,
                snapshot,
            );
            let summary = check.summary();
            *current = Some(check);
            return Ok(Some(summary));
        }
    }

    current.take();
    Ok(None)
}

#[tauri::command]
pub async fn close_switch_connections(
    window: tauri::WebviewWindow,
    generation: u64,
    state: State<'_, Arc<AppState>>,
    check_id: u64,
    ids: Vec<String>,
) -> Result<u32, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;

    let live = state
        .request_live_conns_snapshot(Duration::from_millis(500))
        .await
        .ok_or("switch_check_invalid")?;
    {
        let current = state.switch_check.read();
        let check = current.as_ref().ok_or("switch_check_invalid")?;
        check.validate_close(
            check_id,
            state.ws_session_epoch.load(Ordering::Acquire),
            chrono::Utc::now().timestamp(),
            live,
            &ids,
        )?;
    }
    let e = state.core.target()?;
    e.client
        .close_connections(&e.url, &e.secret, Some(ids))
        .await
}

#[tauri::command]
pub async fn inspect_switch_connections(
    state: State<'_, Arc<AppState>>,
) -> Result<SwitchCheckReportDto, String> {
    let now_ts = chrono::Utc::now().timestamp();
    let check_opt = state.switch_check.read().clone();
    let Some(check) = check_opt else {
        return Ok(SwitchCheckReportDto {
            status: "none".to_string(),
            summary: None,
            stale_connections: Vec::new(),
            new_connections: Vec::new(),
            stale_total_count: 0,
            new_total_count: 0,
            truncated: false,
            checked_at: now_ts,
        });
    };

    let invalid_report = |status: &str| {
        let mut current = state.switch_check.write();
        if current.as_ref().is_some_and(|c| c.id == check.id) {
            current.take();
        }
        SwitchCheckReportDto {
            status: status.to_string(),
            summary: Some(check.summary()),
            stale_connections: Vec::new(),
            new_connections: Vec::new(),
            stale_total_count: 0,
            new_total_count: 0,
            truncated: check.truncated,
            checked_at: chrono::Utc::now().timestamp(),
        }
    };
    if state.ws_session_epoch.load(Ordering::Acquire) != check.ws_epoch {
        return Ok(invalid_report("reconnected"));
    }
    if now_ts >= check.expires_at {
        return Ok(invalid_report("expired"));
    }
    let Some(live_conns) = state
        .request_live_conns_snapshot(Duration::from_millis(500))
        .await
    else {
        return Ok(invalid_report("reconnected"));
    };

    // Neither a reconnect nor a newer switch may reuse this pending inspection.
    let checked_at = chrono::Utc::now().timestamp();
    if state.ws_session_epoch.load(Ordering::Acquire) != check.ws_epoch {
        return Ok(invalid_report("reconnected"));
    }
    if checked_at >= check.expires_at {
        return Ok(invalid_report("expired"));
    }
    if state.switch_check.read().as_ref().map(|c| c.id) != Some(check.id) {
        return Err("switch_check_invalid".into());
    }
    Ok(classify_switch_connections(&check, live_conns, checked_at))
}

#[tauri::command]
pub async fn dismiss_switch_check(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.switch_check.write().take();
    Ok(())
}

#[tauri::command]
pub async fn list_saved_views(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<SavedViewDto>, String> {
    state
        .readers
        .read(move |conn| db_list_saved_views(conn))
        .await
}

#[tauri::command]
pub async fn save_saved_view(
    state: State<'_, Arc<AppState>>,
    view: SavedViewDto,
) -> Result<SavedViewDto, String> {
    let db_path = state.db_path.clone();
    let now_ts = chrono::Utc::now().timestamp();
    tokio::task::spawn_blocking(move || {
        let conn = open_writer_connection(&db_path)?;
        db_upsert_saved_view(&conn, view, now_ts)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn delete_saved_view(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<bool, String> {
    let db_path = state.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_writer_connection(&db_path)?;
        db_delete_saved_view(&conn, &id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn resolve_saved_view_chips(
    state: State<'_, Arc<AppState>>,
    chips: Vec<SavedFilterChip>,
) -> Result<ResolvedSavedViewChipsDto, String> {
    state
        .readers
        .read(move |conn| db_resolve_saved_view_chips(conn, &chips))
        .await
}

#[tauri::command]
pub async fn quick_search_entities(
    state: State<'_, Arc<AppState>>,
    query: String,
    kind_filter: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<QuickSearchItemDto>, String> {
    let cap = limit.unwrap_or(MAX_QUICK_SEARCH_LIMIT);
    state
        .readers
        .read(move |conn| db_quick_search_entities(conn, &query, kind_filter.as_deref(), cap))
        .await
}

#[tauri::command]
pub async fn test_proxy_delay(
    window: tauri::WebviewWindow,
    generation: u64,
    state: State<'_, Arc<AppState>>,
    node: String,
) -> Result<Option<u32>, String> {
    require_main(&window)?;
    state.expect_core(generation)?;

    let target = state.core.target()?;
    let cfg = state.settings.read().clone();
    let result = target
        .client
        .test_proxy_delay(
            &target.url,
            &target.secret,
            &node,
            &cfg.delay_test_url,
            cfg.delay_test_timeout_ms.clamp(1000, 15000),
        )
        .await;
    state.expect_core(generation)?;
    result
}

#[tauri::command]
pub async fn test_group_delay(
    window: tauri::WebviewWindow,
    generation: u64,
    state: State<'_, Arc<AppState>>,
    group: String,
) -> Result<HashMap<String, u32>, String> {
    require_main(&window)?;
    state.expect_core(generation)?;

    let target = state.core.target()?;
    let cfg = state.settings.read().clone();
    let result = target
        .client
        .test_group_delay(
            &target.url,
            &target.secret,
            &group,
            &cfg.delay_test_url,
            cfg.delay_test_timeout_ms.clamp(1000, 15000),
        )
        .await;
    state.expect_core(generation)?;
    result
}

#[tauri::command]
pub async fn update_proxy_provider(
    window: tauri::WebviewWindow,
    generation: u64,
    app_handle: AppHandle,
    state: State<'_, Arc<AppState>>,
    name: String,
) -> Result<ProxiesSnapshotDto, String> {
    require_main(&window)?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;

    let target = state.core.target()?;
    if target.ipc.is_some() && crate::core_manager::service::required() {
        state
            .refresh_service_provider("proxy-providers", &name)
            .await?;
    } else {
        target
            .client
            .update_proxy_provider(&target.url, &target.secret, &name)
            .await?;
        state.check_providers(&target).await?;
    }
    fetch_proxies_snapshot_inner(&app_handle, state.inner()).await
}

#[tauri::command]
pub async fn get_window_session(
    window: tauri::WebviewWindow,
    main: State<'_, MainWindow>,
) -> Result<WindowSession, String> {
    require_main(&window)?;
    Ok(main.session())
}

#[tauri::command]
pub async fn save_window_session(
    window: tauri::WebviewWindow,
    main: State<'_, MainWindow>,
    session: WindowSession,
) -> Result<(), String> {
    require_main(&window)?;
    main.save(session)
}

#[tauri::command]
pub fn main_window_ready(
    window: tauri::WebviewWindow,
    app: AppHandle,
    generation: u64,
) -> Result<(), String> {
    require_main(&window)?;
    crate::macos::window::main_window_ready(app, generation);
    Ok(())
}

pub(super) fn require_main(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("denied".into())
    }
}
#[tauri::command]
pub async fn set_process_monitor(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    sub_id: u64,
    control: crate::system_monitor::ProcessControl,
) -> Result<(), String> {
    require_main(&window)?;
    if !state.monitor.has_subscription(sub_id) {
        return Err("stale".into());
    }
    if control.active
        && (!window.is_focused().unwrap_or(false)
            || !window.is_visible().unwrap_or(false)
            || window.is_minimized().unwrap_or(true))
    {
        return Err("hidden".into());
    }
    state.monitor.set_processes(sub_id, control)
}

#[tauri::command]
pub async fn set_process_query(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    sub_id: u64,
    query: crate::system_monitor::ProcessQuery,
) -> Result<(), String> {
    require_main(&window)?;
    if !state.monitor.has_subscription(sub_id) {
        return Err("stale".into());
    }
    state.monitor.set_process_query(sub_id, query)
}

#[tauri::command]
pub async fn get_system_capabilities(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    retry: bool,
) -> Result<serde_json::Value, String> {
    require_main(&window)?;
    if retry {
        state.monitor.redetect();
    }
    let generation = state.monitor.reset.load(Ordering::Relaxed);
    let mut cache = state.monitor.probes.lock().await;
    if let Some((id, time, value)) = cache.as_ref() {
        if generation == *id && time.elapsed() < Duration::from_secs(60) {
            return Ok(value.clone());
        }
    }
    let caps = tokio::task::spawn_blocking(move || crate::system_monitor::probe(generation))
        .await
        .map_err(|_| "error".to_string())?;
    *cache = Some((generation, std::time::Instant::now(), caps.clone()));
    Ok(caps)
}
#[tauri::command]
pub async fn take_pending_navigation(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
) -> Result<Option<serde_json::Value>, String> {
    require_main(&window)?;
    Ok(state.monitor.navigation.lock().take())
}
