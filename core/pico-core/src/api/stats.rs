use crate::collector::second_ring::is_live_preset;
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
use crate::runtime::host::HostEvent;
use crate::state::AppState;
use serde::Deserialize;
use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

const FOREGROUND_FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

fn sqlite_filter(mut filter: TrafficFilter, now_ts: i64) -> TrafficFilter {
    if is_live_preset(&filter, now_ts) {
        filter.end_ts += 1;
    }
    filter
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewSnapshotParams {
    pub filter: TrafficFilter,
    pub domain_mode: String,
    pub proxy_mode: String,
    #[serde(default)]
    pub automatic: Option<bool>,
}

pub async fn get_overview_snapshot(
    state: &Arc<AppState>,
    params: OverviewSnapshotParams,
) -> Result<OverviewSnapshot, String> {
    let OverviewSnapshotParams {
        filter,
        domain_mode,
        proxy_mode,
        automatic,
    } = params;
    let now_ts = chrono::Utc::now().timestamp();
    let partial_series = {
        let (ring, icons) = state.live_snapshot();
        if ring.covers_range(filter.start_ts, filter.end_ts, now_ts) {
            return Ok(ring.query_overview(&filter, &domain_mode, &proxy_mode, &icons));
        }
        ring.partial_live_series(&filter, now_ts)
    };

    let filter = sqlite_filter(filter, now_ts);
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidateCustomRangeParams {
    pub start_date: String,
    #[serde(default)]
    pub start_time: Option<String>,
    #[serde(default)]
    pub start_utc_offset_sec: Option<i32>,
    pub end_date: String,
    #[serde(default)]
    pub end_time: Option<String>,
    #[serde(default)]
    pub end_utc_offset_sec: Option<i32>,
    #[serde(default)]
    pub anchor_ts: Option<i64>,
}

pub fn validate_custom_range(params: ValidateCustomRangeParams) -> LocalTimeValidation {
    let now_ts = params
        .anchor_ts
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    validate_custom_local_range(
        &params.start_date,
        params.start_time.as_deref(),
        params.start_utc_offset_sec,
        &params.end_date,
        params.end_time.as_deref(),
        params.end_utc_offset_sec,
        now_ts,
    )
}

pub async fn get_history_overview(
    state: &Arc<AppState>,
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

pub async fn get_history_dimension_page(
    state: &Arc<AppState>,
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

pub async fn inspect_time_bucket(
    state: &Arc<AppState>,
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

pub async fn get_entity_profile(
    state: &Arc<AppState>,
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

pub async fn get_routing_audit(
    state: &Arc<AppState>,
    request: RoutingAuditRequest,
) -> Result<RoutingAuditResponse, String> {
    run_audit(
        state,
        request,
        routing_audit_from_ring,
        query_routing_audit_with_plan,
    )
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingAuditDetailParams {
    pub request: RoutingAuditRequest,
    pub detail: AuditDetail,
}

pub async fn get_routing_audit_detail(
    state: &Arc<AppState>,
    params: RoutingAuditDetailParams,
) -> Result<AuditDetailResponse, String> {
    let RoutingAuditDetailParams { request, detail } = params;
    let live_detail = detail.clone();
    run_audit(
        state,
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainChildrenParams {
    pub filter: TrafficFilter,
    pub root_domain: String,
    #[serde(default)]
    pub explicit_half_open: Option<bool>,
}

pub async fn get_domain_children(
    state: &Arc<AppState>,
    params: DomainChildrenParams,
) -> Result<Vec<RankItem>, String> {
    let DomainChildrenParams {
        filter,
        root_domain,
        explicit_half_open,
    } = params;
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppProcessesParams {
    pub filter: TrafficFilter,
    pub app_id: u32,
    #[serde(default)]
    pub explicit_half_open: Option<bool>,
}

pub async fn get_app_processes(
    state: &Arc<AppState>,
    params: AppProcessesParams,
) -> Result<Vec<RankItem>, String> {
    let AppProcessesParams {
        filter,
        app_id,
        explicit_half_open,
    } = params;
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

pub async fn get_storage_stats(state: &Arc<AppState>) -> Result<StorageStats, String> {
    let db_path = state.db_path.clone();
    let icons_dir = state.icons_dir.clone();
    state
        .readers
        .read(move |conn| query_storage_stats(conn, &db_path, &icons_dir))
        .await
}

pub async fn compact_database(state: &Arc<AppState>) -> Result<StorageStats, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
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

pub async fn clear_icon_cache(state: &Arc<AppState>) -> Result<StorageStats, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let db_path = state.db_path.clone();
    let icons_dir = state.icons_dir.clone();
    let state_arc = Arc::clone(state);
    let (stats, epoch) =
        tokio::task::spawn_blocking(move || -> Result<(StorageStats, u64), String> {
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
            let next_epoch = state_arc.icon_cache_epoch.fetch_add(1, Ordering::AcqRel) + 1;
            state_arc.runtime.write().app_icons = Arc::default();
            let stats = query_storage_stats(&conn, &db_path, &icons_dir)?;
            Ok((stats, next_epoch))
        })
        .await
        .map_err(|e| e.to_string())??;
    state.emit_host_event(HostEvent::IconCacheInvalidated { epoch });
    Ok(stats)
}

pub async fn list_saved_views(state: &Arc<AppState>) -> Result<Vec<SavedViewDto>, String> {
    state.readers.read(|conn| db_list_saved_views(conn)).await
}

pub async fn save_saved_view(
    state: &Arc<AppState>,
    view: SavedViewDto,
) -> Result<SavedViewDto, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let db_path = state.db_path.clone();
    let now_ts = chrono::Utc::now().timestamp();
    tokio::task::spawn_blocking(move || {
        let conn = open_writer_connection(&db_path)?;
        db_upsert_saved_view(&conn, view, now_ts)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn delete_saved_view(state: &Arc<AppState>, id: String) -> Result<bool, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let db_path = state.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_writer_connection(&db_path)?;
        db_delete_saved_view(&conn, &id)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn resolve_saved_view_chips(
    state: &Arc<AppState>,
    chips: Vec<SavedFilterChip>,
) -> Result<ResolvedSavedViewChipsDto, String> {
    state
        .readers
        .read(move |conn| db_resolve_saved_view_chips(conn, &chips))
        .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSearchParams {
    pub query: String,
    #[serde(default)]
    pub kind_filter: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

pub async fn quick_search_entities(
    state: &Arc<AppState>,
    params: QuickSearchParams,
) -> Result<Vec<QuickSearchItemDto>, String> {
    let cap = params.limit.unwrap_or(MAX_QUICK_SEARCH_LIMIT);
    let query = params.query;
    let kind_filter = params.kind_filter;
    state
        .readers
        .read(move |conn| db_quick_search_entities(conn, &query, kind_filter.as_deref(), cap))
        .await
}
