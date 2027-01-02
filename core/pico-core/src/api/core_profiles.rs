use crate::core_manager::Status;
use crate::discovery::{discover_local_backends, DiscoveredBackend};
use crate::mihomo::logs::{Action as LogAction, Batch as LogBatch, Cursor as LogCursor};
use crate::mihomo::transport::Endpoint;
use crate::state::AppState;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

pub fn validate_and_normalize_controller_url(raw: &str) -> Result<String, String> {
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

// --- Controller & Connections ---

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestControllerParams {
    pub controller_url: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub discovered: bool,
}

pub async fn test_controller_connection(
    state: &Arc<AppState>,
    params: TestControllerParams,
) -> Result<String, String> {
    let _guard = state.mode_switch_lock.lock().await;
    state.core.external()?;
    let normalized = validate_and_normalize_controller_url(&params.controller_url)?;
    let secret = state.core.credentials(
        &state.settings.read(),
        &normalized,
        &params.secret,
        params.discovered,
    );
    let e = Endpoint::external(normalized, secret)?;
    e.client
        .fetch_version(&e.url, &e.secret)
        .await
        .map_err(|_| "external_offline".into())
}

pub async fn discover_controllers(state: &Arc<AppState>) -> Result<Vec<DiscoveredBackend>, String> {
    let _guard = state.mode_switch_lock.lock().await;
    state.core.external()?;
    let results = discover_local_backends().await?;
    *state.core.discovered.write() = results.clone();
    Ok(results)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseConnectionsParams {
    pub generation: u64,
    #[serde(default)]
    pub ids: Option<Vec<String>>,
}

pub async fn close_connections(
    state: &Arc<AppState>,
    params: CloseConnectionsParams,
) -> Result<u32, String> {
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(params.generation)?;
    let e = state.core.target()?;
    e.client
        .close_connections(&e.url, &e.secret, params.ids)
        .await
}

// --- System Monitor Panel Controls ---

pub async fn get_system_capabilities(
    state: &Arc<AppState>,
    retry: bool,
) -> Result<serde_json::Value, String> {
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetProcessMonitorParams {
    pub sub_id: u64,
    pub control: crate::system_monitor::ProcessControl,
}

pub fn set_process_monitor(
    state: &AppState,
    params: SetProcessMonitorParams,
) -> Result<(), String> {
    if !state.monitor.has_subscription(params.sub_id) {
        return Err("stale".into());
    }
    if params.control.active && (!state.panel.is_visible() || !state.panel.is_focused()) {
        return Err("hidden".into());
    }
    state.monitor.set_processes(params.sub_id, params.control)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetProcessQueryParams {
    pub sub_id: u64,
    pub query: crate::system_monitor::ProcessQuery,
}

pub fn set_process_query(state: &AppState, params: SetProcessQueryParams) -> Result<(), String> {
    if !state.monitor.has_subscription(params.sub_id) {
        return Err("stale".into());
    }
    state.monitor.set_process_query(params.sub_id, params.query)
}

// --- Logs Pull + ACK ---

pub fn open_log_view(state: &AppState) -> Result<Option<LogBatch>, String> {
    Ok(state.monitor.is_visible().then(|| state.logs.open_view()))
}

pub fn detach_log_view(state: &AppState, view: u64) -> Result<(), String> {
    state.logs.detach(Some(view));
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlLogsParams {
    pub cursor: LogCursor,
    pub action: LogAction,
}

pub fn control_logs(
    state: &AppState,
    rt: &tokio::runtime::Handle,
    params: ControlLogsParams,
) -> Result<Option<LogBatch>, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Ok(None);
    }
    Ok(state
        .logs
        .control_on(rt, params.cursor, params.action, &state.core.endpoint))
}

pub async fn next_log_batch(
    state: &Arc<AppState>,
    cursor: LogCursor,
) -> Result<Option<LogBatch>, String> {
    Ok(state.logs.next(cursor).await)
}

// --- Core & TUN & Geo & Ownership ---

pub fn get_core_status(state: &AppState) -> Result<Status, String> {
    Ok(state.core.status())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManageTunParams {
    pub action: crate::core_manager::tun::Action,
    pub generation: u64,
}

pub async fn manage_tun(state: &Arc<AppState>, params: ManageTunParams) -> Result<Status, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.tun_action(params.action, params.generation).await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCoreProfileParams {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
    pub generation: u64,
}

pub async fn import_core_profile(
    state: &Arc<AppState>,
    params: ImportCoreProfileParams,
) -> Result<Status, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.expect_core(params.generation)?;
    if let Some(url) = params.url {
        return state.import(None, Some(url), params.generation).await;
    }
    let Some(file_path) = params.file_path.filter(|p| !p.trim().is_empty()) else {
        return Ok(state.core.status());
    };
    let path = PathBuf::from(file_path);
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local")
        .to_owned();
    let text = tokio::task::spawn_blocking(move || crate::core_manager::read_profile(&path))
        .await
        .map_err(|_| "missing_file")??;
    let status = state
        .import(Some(text.clone()), None, params.generation)
        .await?;
    {
        let _guard = state.mode_switch_lock.lock().await;
        let _ = crate::profiles::sync_legacy_import(&state.app_data_dir, &name, text.as_bytes());
    }
    Ok(status)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivateProfileParams {
    pub draft: String,
    pub generation: u64,
    #[serde(default)]
    pub port: Option<u16>,
}

pub async fn activate_profile(
    state: &Arc<AppState>,
    params: ActivateProfileParams,
) -> Result<Status, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    let status = state
        .activate_locked(
            params.generation,
            Some(params.draft.clone()),
            false,
            params.port,
            None,
        )
        .await?;
    let _ = crate::profiles::bind_active(&state.app_data_dir, &params.draft);
    let _ = crate::profiles::restore_selections(state).await;
    Ok(status)
}

pub async fn read_active_runtime_yaml(
    state: &Arc<AppState>,
) -> Result<crate::core_manager::ActiveRuntimeYaml, String> {
    let _guard = state.mode_switch_lock.lock().await;
    state.read_active_runtime_yaml()
}

pub fn get_geo_status(state: &AppState) -> Result<crate::core_manager::geo::GeoStatus, String> {
    Ok(state.geo_status())
}

pub async fn update_geo(
    state: &Arc<AppState>,
    generation: u64,
) -> Result<crate::core_manager::geo::GeoStatus, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.update_geo(generation).await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestartCoreParams {
    pub generation: u64,
    #[serde(default)]
    pub port: Option<u16>,
}

pub async fn restart_core(
    state: &Arc<AppState>,
    params: RestartCoreParams,
) -> Result<Status, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state
        .activate(params.generation, None, true, params.port)
        .await
}

pub async fn clear_core_owner_conflict(
    state: &Arc<AppState>,
    generation: u64,
) -> Result<Status, String> {
    state.clear_owner_conflict(generation).await
}

pub async fn reclaim_core_owner_conflict(
    state: &Arc<AppState>,
    generation: u64,
) -> Result<Status, String> {
    state.reclaim_owner_conflict(generation).await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaveManagedCoreParams {
    pub generation: u64,
    pub resume: bool,
}

pub async fn leave_managed_core(
    state: &Arc<AppState>,
    params: LeaveManagedCoreParams,
) -> Result<Status, String> {
    state.leave_core(params.generation, params.resume).await
}

// --- Profiles, Workspaces & Script Authorization ---

pub async fn list_profiles(state: &Arc<AppState>) -> Result<crate::profiles::ProfileList, String> {
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::migrate_legacy(&state.app_data_dir)?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRemoteProfileParams {
    pub url: String,
    pub options: crate::profiles::ProfileOptions,
    #[serde(default)]
    pub copy: bool,
    pub generation: u64,
}

pub async fn import_remote_profile(
    state: &Arc<AppState>,
    params: ImportRemoteProfileParams,
) -> Result<String, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.expect_core(params.generation)?;
    crate::profiles::create_remote(
        state,
        &params.url,
        params.options,
        params.copy,
        params.generation,
    )
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportLocalProfileFileParams {
    pub file_path: String,
    pub generation: u64,
}

pub async fn import_local_profile_file(
    state: &Arc<AppState>,
    params: ImportLocalProfileFileParams,
) -> Result<crate::profiles::ProfileList, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.expect_core(params.generation)?;
    if params.file_path.trim().is_empty() {
        return Ok(
            crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir)
        );
    }
    let path = PathBuf::from(params.file_path);
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local")
        .to_owned();
    let text = tokio::task::spawn_blocking(move || crate::core_manager::read_profile(&path))
        .await
        .map_err(|_| "missing_file")??;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(params.generation)?;
    crate::profiles::import_local_bytes(&state.app_data_dir, &name, text.as_bytes())?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProfileParams {
    pub uid: String,
    pub generation: u64,
}

pub async fn update_profile(
    state: &Arc<AppState>,
    params: UpdateProfileParams,
) -> Result<crate::profiles::ProfileList, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.expect_core(params.generation)?;
    crate::profiles::refresh(state, &params.uid, params.generation, false).await?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetProfileEditingParams {
    pub uid: String,
    pub session: String,
    pub editing: bool,
}

pub async fn set_profile_editing(
    state: &Arc<AppState>,
    params: SetProfileEditingParams,
) -> Result<(), String> {
    crate::profiles::set_editing(state, &params.uid, &params.session, params.editing).await
}

pub async fn read_profile_document(
    state: &Arc<AppState>,
    uid: String,
) -> Result<crate::profiles::Document, String> {
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::read_document(&state.app_data_dir, &uid)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProfileDraftParams {
    pub uid: String,
    pub version: String,
    #[serde(default)]
    pub body: Option<String>,
}

pub async fn save_profile_draft(
    state: &Arc<AppState>,
    params: SaveProfileDraftParams,
) -> Result<crate::profiles::Document, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::save_draft(
        &state.app_data_dir,
        &params.uid,
        &params.version,
        params.body,
    )
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyProfileLocalParams {
    pub uid: String,
    pub version: String,
    pub body: String,
}

pub async fn copy_profile_local(
    state: &Arc<AppState>,
    params: CopyProfileLocalParams,
) -> Result<String, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::copy_local(
        &state.app_data_dir,
        &params.uid,
        &params.version,
        &params.body,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewProfileChangeParams {
    pub uid: String,
    pub version: String,
    pub change: crate::profiles::Change,
    pub generation: u64,
}

pub async fn preview_profile_change(
    state: &Arc<AppState>,
    params: PreviewProfileChangeParams,
) -> Result<crate::profiles::PreviewRuntime, String> {
    crate::profiles::preview_change(
        state,
        &params.uid,
        &params.version,
        params.change,
        params.generation,
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProfileMetaParams {
    pub uid: String,
    pub options: crate::profiles::ProfileOptions,
    pub version: String,
}

pub async fn update_profile_meta(
    state: &Arc<AppState>,
    params: UpdateProfileMetaParams,
) -> Result<crate::profiles::ProfileList, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::Catalog::load(&state.app_data_dir)?
        .get(&params.uid)?
        .expect(&params.version)?;
    crate::profiles::update_meta(
        &state.app_data_dir,
        &params.uid,
        params.options.name,
        params.options.download,
        params.options.user_interval_min,
        params.options.auto_update,
    )?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProfileParams {
    pub uid: String,
    pub version: String,
}

pub async fn delete_profile(
    state: &Arc<AppState>,
    params: DeleteProfileParams,
) -> Result<crate::profiles::ProfileList, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::Catalog::load(&state.app_data_dir)?
        .get(&params.uid)?
        .expect(&params.version)?;
    crate::profiles::delete_profile(&state.app_data_dir, &params.uid)?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRuntimeConfigParams {
    pub uid: String,
    #[serde(default)]
    pub current: bool,
}

pub async fn preview_runtime_config(
    state: &Arc<AppState>,
    params: PreviewRuntimeConfigParams,
) -> Result<crate::profiles::PreviewRuntime, String> {
    let _guard = state.mode_switch_lock.lock().await;
    let force_always = state.settings.read().core_find_process_mode != "profile";
    if params.current {
        return crate::profiles::current_preview(state, &params.uid);
    }
    crate::profiles::preview_saved(
        &state.app_data_dir,
        &params.uid,
        force_always,
        state.core.generation(),
    )
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizeProfileScriptParams {
    pub scope: String,
    #[serde(default)]
    pub uid: Option<String>,
    pub digest: String,
    pub version: String,
}

pub async fn authorize_profile_script(
    state: &Arc<AppState>,
    params: AuthorizeProfileScriptParams,
) -> Result<crate::profiles::ProfileList, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    let catalog = crate::profiles::Catalog::load(&state.app_data_dir)?;
    if let Some(uid) = params.uid.as_deref() {
        catalog.get(uid)?.expect(&params.version)?;
    } else if params.scope == "global" {
        if catalog.global_version() != params.version {
            return Err("stale".into());
        }
    } else {
        return Err("missing_profile".into());
    }
    crate::profiles::authorize_script(
        &state.app_data_dir,
        &params.scope,
        params.uid.as_deref(),
        &params.digest,
    )?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokeProfileScriptAuthParams {
    pub scope: String,
    #[serde(default)]
    pub uid: Option<String>,
    #[serde(default)]
    pub digest: Option<String>,
}

pub async fn revoke_profile_script_authorization(
    state: &Arc<AppState>,
    params: RevokeProfileScriptAuthParams,
) -> Result<crate::profiles::ProfileList, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::revoke_script_authorization(
        &state.app_data_dir,
        &params.scope,
        params.uid.as_deref(),
        params.digest.as_deref(),
    )?;
    Ok(crate::profiles::Catalog::load(&state.app_data_dir)?.summaries(&state.app_data_dir))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadProfileWorkspaceParams {
    pub scope: String,
    #[serde(default)]
    pub uid: Option<String>,
}

pub async fn read_profile_workspace(
    state: &Arc<AppState>,
    params: ReadProfileWorkspaceParams,
) -> Result<crate::profiles::EditorWorkspace, String> {
    let _guard = state.mode_switch_lock.lock().await;
    crate::profiles::migrate_legacy(&state.app_data_dir)?;
    crate::profiles::read_workspace(&state.app_data_dir, &params.scope, params.uid.as_deref()).await
}

pub async fn save_profile_workspace_draft(
    state: &Arc<AppState>,
    request: crate::profiles::DraftSaveRequest,
) -> Result<crate::profiles::EditorWorkspace, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewProfileWorkspaceParams {
    pub scope: String,
    #[serde(default)]
    pub uid: Option<String>,
    pub version: String,
    pub payload: crate::profiles::EditorPayload,
    pub generation: u64,
}

pub async fn preview_profile_workspace(
    state: &Arc<AppState>,
    params: PreviewProfileWorkspaceParams,
) -> Result<crate::profiles::EditorPreview, String> {
    crate::profiles::preview_workspace(
        state,
        &params.scope,
        params.uid.as_deref(),
        &params.version,
        params.payload,
        params.generation,
    )
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyProfileWorkspaceParams {
    pub preview_token: String,
    pub generation: u64,
}

pub async fn apply_profile_workspace(
    state: &Arc<AppState>,
    params: ApplyProfileWorkspaceParams,
) -> Result<Status, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    crate::profiles::apply_workspace(state, &params.preview_token, params.generation).await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProfileWorkspaceScriptParams {
    pub scope: String,
    #[serde(default)]
    pub uid: Option<String>,
    pub sample_uid: String,
    pub body: String,
    pub generation: u64,
}

pub async fn test_profile_workspace_script(
    state: &Arc<AppState>,
    params: TestProfileWorkspaceScriptParams,
) -> Result<crate::profiles::ScriptTestResult, String> {
    crate::profiles::test_workspace_script(
        state,
        &params.scope,
        params.uid.as_deref(),
        &params.sample_uid,
        &params.body,
        params.generation,
    )
    .await
}

pub async fn test_profile_script(
    state: &Arc<AppState>,
    uid: String,
) -> Result<crate::profiles::PreviewRuntime, String> {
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivateSavedProfileParams {
    pub uid: String,
    pub generation: u64,
    pub preview_token: String,
    pub revision: String,
}

pub async fn activate_saved_profile(
    state: &Arc<AppState>,
    params: ActivateSavedProfileParams,
) -> Result<Status, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    crate::profiles::confirm(
        state,
        &params.uid,
        &params.preview_token,
        &params.revision,
        params.generation,
    )
    .await
}
