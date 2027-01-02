use crate::api::core_profiles::validate_and_normalize_controller_url;
use crate::config::{
    default_delay_test_url, persist_settings, AppSettings, RecentProxySwitch, Source,
};
use crate::mihomo::client::{format_display_mode, normalize_proxy_mode};
use crate::mihomo::models::{
    ProxiesSnapshotDto, ProxyNodeDto, RawProvidersResp, RawProxiesResp, SubscriptionCardDto,
    SubscriptionInfoDto,
};
use crate::mihomo::transport::Endpoint;
use crate::runtime::host::HostEvent;
use crate::state::{
    build_proxy_switch_check, classify_switch_connections, AppState, SwitchCheckReportDto,
    SwitchCheckSummaryDto,
};
use crate::sysproxy_mgr::SysProxyStatus;
use chrono::DateTime;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

// --- System Proxy ---

pub async fn get_system_proxy_status(state: &Arc<AppState>) -> Result<SysProxyStatus, String> {
    state.sync_sysproxy_core_hint();
    Ok(state.sysproxy.refresh_status().await)
}

pub async fn cancel_system_proxy_pac_confirmation(
    state: &Arc<AppState>,
) -> Result<SysProxyStatus, String> {
    state.sync_sysproxy_core_hint();
    Ok(state.sysproxy.cancel_pac_confirmation().await)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSystemProxyParams {
    pub generation: u64,
    pub enabled: bool,
    #[serde(default)]
    pub confirm_token: Option<String>,
}

pub async fn set_system_proxy(
    state: &Arc<AppState>,
    params: SetSystemProxyParams,
) -> Result<SysProxyStatus, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state
        .set_system_proxy_checked(params.generation, params.enabled, params.confirm_token)
        .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSystemProxyParams {
    #[serde(default)]
    pub force_restore_ambiguous: Option<bool>,
}

pub async fn restore_system_proxy(
    state: &Arc<AppState>,
    params: RestoreSystemProxyParams,
) -> Result<SysProxyStatus, String> {
    state
        .restore_system_proxy_checked(params.force_restore_ambiguous)
        .await
}

pub async fn reset_sysproxy_bypass(
    state: &Arc<AppState>,
    generation: u64,
) -> Result<SysProxyStatus, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    state.reset_sysproxy_bypass_checked(generation).await
}

// --- Settings ---

pub fn public_settings(mut cfg: AppSettings) -> AppSettings {
    cfg.secret.clear();
    cfg.socket_path = None;
    cfg
}

pub fn get_settings(state: &AppState) -> Result<AppSettings, String> {
    Ok(public_settings(state.settings.read().clone()))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSettingsParams {
    pub patch: serde_json::Map<String, serde_json::Value>,
    pub revision: u64,
    #[serde(default)]
    pub discovered: bool,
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

pub async fn save_settings(
    state: &Arc<AppState>,
    params: SaveSettingsParams,
) -> Result<AppSettings, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let SaveSettingsParams {
        patch,
        revision,
        discovered,
    } = params;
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
    let settings_unchanged;
    {
        let mut guard = state.settings.write();
        settings.recent_proxy_switches = guard.recent_proxy_switches.clone();
        settings_unchanged = settings == *guard;
        let needs_bypass_retry =
            patch_has_bypass && state.sysproxy.bypass_needs_apply(&settings.sysproxy_bypass);
        if settings_unchanged && !needs_bypass_retry {
            return Ok(public_settings(settings));
        }
        login_changed = settings.auto_start != guard.auto_start;
        window_appearance_changed = guard.appearance_mode != settings.appearance_mode
            || guard.theme_id != settings.theme_id
            || guard.accent_id != settings.accent_id
            || guard.chart_palette_id != settings.chart_palette_id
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

    let pub_committed = public_settings(settings.clone());
    // Emit authoritative committed revision before OS-apply side effects so Swift never
    // retries with a stale revision if a subsequent OS bypass write fails.
    if !settings_unchanged {
        let login_intent = if login_changed && !state.isolated {
            Some(settings.auto_start)
        } else {
            None
        };
        state.emit_host_event(HostEvent::SettingsChanged {
            settings: pub_committed.clone(),
            login_item_intent: login_intent,
            appearance_changed: window_appearance_changed,
        });
    }

    if sysproxy_prefs_changed {
        state.sysproxy.sync_preferences(&settings);
        if sysproxy_bypass_changed {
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

    state.monitor.changed.notify_one();
    state.publish_tray_snapshot();
    drop(_guard);

    if find_process_pref_changed && state.core.ready() && settings.source == Source::Managed {
        if let Err(err) = state
            .activate(state.core.generation(), None, false, None)
            .await
        {
            let _rb_guard = state.mode_switch_lock.lock().await;
            let mut rolled_pub = None;
            {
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
                        *guard = rolled.clone();
                        rolled_pub = Some(public_settings(rolled));
                    }
                }
            }
            if let Some(rolled) = rolled_pub {
                state.emit_host_event(HostEvent::SettingsChanged {
                    settings: rolled,
                    login_item_intent: None,
                    appearance_changed: false,
                });
            }
            return Err(err);
        }
    }
    Ok(pub_committed)
}

// --- Proxies, Switch Check, Delay & Providers ---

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
                updated_at,
                node_count,
                subscription_info,
            }
        })
        .collect();

    cards.sort_by(|a, b| a.name.cmp(&b.name));
    cards
}

async fn fetch_proxies_snapshot_inner(state: &Arc<AppState>) -> Result<ProxiesSnapshotDto, String> {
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
        let display_mode = format_display_mode(&m);
        *state.backend_mode.write() = display_mode.clone();
        {
            let mut rt = state.runtime.write();
            rt.latest_tick.backend_mode = display_mode;
        }
        state.publish_tray_snapshot();
        m
    } else {
        normalize_proxy_mode(&state.backend_mode.read())
            .unwrap_or("rule")
            .to_string()
    };

    let (groups, nodes) = build_proxies_and_groups(raw_proxies, &mode);
    let subscriptions = providers_res
        .map(build_provider_subscriptions)
        .unwrap_or_default();

    Ok(ProxiesSnapshotDto {
        mode,
        groups,
        nodes,
        subscriptions,
    })
}

pub async fn get_proxies_snapshot(state: &Arc<AppState>) -> Result<ProxiesSnapshotDto, String> {
    let _guard = state.mode_switch_lock.lock().await;
    fetch_proxies_snapshot_inner(state).await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetProxyModeParams {
    pub generation: u64,
    pub mode: String,
}

pub async fn set_proxy_mode(
    state: &Arc<AppState>,
    params: SetProxyModeParams,
) -> Result<String, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let canonical = normalize_proxy_mode(&params.mode)
        .ok_or_else(|| format!("不支持的路由模式: {}", params.mode))?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(params.generation)?;
    let endpoint = state.core.target()?;
    state.set_mode_checked(&endpoint, canonical).await?;
    let display_mode = format_display_mode(canonical);
    state.publish_tray_snapshot();
    Ok(display_mode)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectProxyNodeParams {
    pub generation: u64,
    pub group: String,
    pub node: String,
    #[serde(default)]
    pub from_node: Option<String>,
}

pub async fn select_proxy_node(
    state: &Arc<AppState>,
    params: SelectProxyNodeParams,
) -> Result<Option<SwitchCheckSummaryDto>, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let SelectProxyNodeParams {
        generation,
        group,
        node,
        from_node,
    } = params;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;

    let target = state.core.target()?;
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

    {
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
            eprintln!("[pico] could not persist recent proxy switch: {err}");
        }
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

pub async fn inspect_switch_connections(
    state: &Arc<AppState>,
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseSwitchConnectionsParams {
    pub generation: u64,
    pub check_id: u64,
    pub ids: Vec<String>,
}

pub async fn close_switch_connections(
    state: &Arc<AppState>,
    params: CloseSwitchConnectionsParams,
) -> Result<u32, String> {
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(params.generation)?;

    let live = state
        .request_live_conns_snapshot(Duration::from_millis(500))
        .await
        .ok_or("switch_check_invalid")?;
    {
        let current = state.switch_check.read();
        let check = current.as_ref().ok_or("switch_check_invalid")?;
        check.validate_close(
            params.check_id,
            state.ws_session_epoch.load(Ordering::Acquire),
            chrono::Utc::now().timestamp(),
            live,
            &params.ids,
        )?;
    }
    let e = state.core.target()?;
    e.client
        .close_connections(&e.url, &e.secret, Some(params.ids))
        .await
}

pub fn dismiss_switch_check(state: &AppState) {
    state.switch_check.write().take();
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProxyDelayParams {
    pub generation: u64,
    pub node: String,
}

pub async fn test_proxy_delay(
    state: &Arc<AppState>,
    params: TestProxyDelayParams,
) -> Result<Option<u32>, String> {
    state.expect_core(params.generation)?;
    let target = state.core.target()?;
    let cfg = state.settings.read().clone();
    let result = target
        .client
        .test_proxy_delay(
            &target.url,
            &target.secret,
            &params.node,
            &cfg.delay_test_url,
            cfg.delay_test_timeout_ms.clamp(1000, 15000),
        )
        .await;
    state.expect_core(params.generation)?;
    result
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestGroupDelayParams {
    pub generation: u64,
    pub group: String,
}

pub async fn test_group_delay(
    state: &Arc<AppState>,
    params: TestGroupDelayParams,
) -> Result<HashMap<String, u32>, String> {
    state.expect_core(params.generation)?;
    let target = state.core.target()?;
    let cfg = state.settings.read().clone();
    let result = target
        .client
        .test_group_delay(
            &target.url,
            &target.secret,
            &params.group,
            &cfg.delay_test_url,
            cfg.delay_test_timeout_ms.clamp(1000, 15000),
        )
        .await;
    state.expect_core(params.generation)?;
    result
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProxyProviderParams {
    pub generation: u64,
    pub name: String,
}

pub async fn update_proxy_provider(
    state: &Arc<AppState>,
    params: UpdateProxyProviderParams,
) -> Result<ProxiesSnapshotDto, String> {
    if state.explicit_quit.load(Ordering::Acquire) {
        return Err("shutting_down".into());
    }
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(params.generation)?;
    let target = state.core.target()?;
    target
        .client
        .update_proxy_provider(&target.url, &target.secret, &params.name)
        .await?;
    state.check_providers(&target).await?;
    fetch_proxies_snapshot_inner(state).await
}
