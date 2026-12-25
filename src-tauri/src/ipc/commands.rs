use crate::config::{persist_settings, AppSettings};
use crate::db::query::{
    query_app_processes, query_domain_children, query_overview_snapshot, query_storage_stats,
    OverviewSnapshot, RankItem, StorageStats, TrafficFilter,
};
use crate::db::{open_reader_connection, open_writer_connection};
use crate::discovery::{discover_local_backends, DiscoveredBackend};
use crate::macos::tray::refresh_tray_presentation;
use crate::state::AppState;
use std::fs;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;
use url::Url;

#[tauri::command]
pub async fn get_overview_snapshot(
    state: State<'_, Arc<AppState>>,
    filter: TrafficFilter,
    domain_mode: String,
    proxy_mode: String,
) -> Result<OverviewSnapshot, String> {
    // Sub-2-minute windows (e.g., "Last 1m") serve genuine 1-second resolution from memory
    if filter.end_ts - filter.start_ts <= 120 {
        let rt = state.runtime.read();
        return Ok(rt.second_ring.query_overview(
            &filter,
            &domain_mode,
            &proxy_mode,
            &rt.app_icons,
        ));
    }

    let db_path = state.db_path.clone();
    let (retention_minute_days, retention_hour_days) = {
        let cfg = state.settings.read();
        (cfg.retention_minute_days, cfg.retention_hour_days)
    };
    tokio::task::spawn_blocking(move || {
        let mut conn = open_reader_connection(&db_path)?;
        query_overview_snapshot(
            &mut conn,
            &filter,
            &domain_mode,
            &proxy_mode,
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
) -> Result<Vec<RankItem>, String> {
    if filter.end_ts - filter.start_ts <= 120 {
        let rt = state.runtime.read();
        return Ok(rt.second_ring.query_domain_children(&filter, &root_domain));
    }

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
) -> Result<Vec<RankItem>, String> {
    if filter.end_ts - filter.start_ts <= 120 {
        let rt = state.runtime.read();
        return Ok(rt.second_ring.query_app_processes(&filter, app_id));
    }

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

    persist_settings(&state.app_data_dir, &settings)?;
    {
        let mut guard = state.settings.write();
        *guard = settings.clone();
    }
    let _ = state.settings_tx.send(settings.clone());

    if settings.auto_start {
        if let Err(e) = app_handle.autolaunch().enable() {
            eprintln!("[pico] failed to enable autolaunch: {e}");
        }
    } else if let Err(e) = app_handle.autolaunch().disable() {
        eprintln!("[pico] failed to disable autolaunch: {e}");
    }

    refresh_tray_presentation(&app_handle, &state);
    Ok(settings)
}
