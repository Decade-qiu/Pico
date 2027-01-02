pub(crate) mod digest;
pub(crate) mod geo;
mod process;
pub(crate) mod profile;
pub(crate) mod service;
pub mod storage;
pub(crate) mod tun;
mod verify;

use crate::{
    config::{persist_settings, AppSettings, Source},
    mihomo::{client::format_display_mode, transport::Endpoint},
    state::AppState,
};
use parking_lot::RwLock;
use process::Running;
pub use profile::read_profile;
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    time::Duration,
};
use storage::*;
use tokio::sync::{mpsc, watch, Mutex};

type Result<T> = std::result::Result<T, String>;
#[cfg(test)]
type GeoHook = fn(&Path) -> Result<()>;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub seq: u64,
    pub generation: u64,
    pub source: Source,
    pub version: String,
    pub instance: Option<String>,
    pub revision: Option<String>,
    pub draft: Option<Draft>,
    pub active: Option<Draft>,
    pub port: Option<u16>,
    pub candidate_port: Option<u16>,
    pub owner_conflict: bool,
    pub owner_orphan: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub statistics_offline: bool,
    pub can_return: bool,
    pub diagnostics: Vec<String>,
    pub service: service::ServiceStatus,
    pub tun: tun::TunStatus,
}

pub struct Core {
    status: RwLock<Status>,
    pub changed: watch::Sender<u64>,
    pub endpoint: watch::Sender<Option<Endpoint>>,
    running: Mutex<Option<Running>>,
    exited: mpsc::UnboundedSender<String>,
    events: Mutex<mpsc::UnboundedReceiver<String>>,
    pub bundle: RwLock<PathBuf>,
    log: process::Diagnostics,
    pub discovered: RwLock<Vec<crate::discovery::DiscoveredBackend>>,
    imports: tokio::sync::Semaphore,
    #[cfg(test)]
    fault: parking_lot::Mutex<Option<&'static str>>,
    #[cfg(test)]
    fault_for_version: parking_lot::Mutex<Option<(String, &'static str)>>,
    #[cfg(test)]
    pub geo_hook: parking_lot::Mutex<Option<GeoHook>>,
}

impl Core {
    pub fn new(root: &Path, cfg: &AppSettings) -> Self {
        let index = Index::load(root);
        let mut error = index.as_ref().err().cloned();
        let index = index.unwrap_or_default();
        let endpoint = if cfg.source == Source::External {
            Endpoint::external(cfg.controller_url.clone(), cfg.secret.clone())
                .map_err(|e| error = Some(e))
                .ok()
        } else {
            None
        };
        let (exited, rx) = mpsc::unbounded_channel();
        Self {
            status: RwLock::new(Status {
                seq: 0,
                generation: 1,
                source: cfg.source,
                version: verify::include_version(),
                instance: None,
                revision: index.active.as_ref().map(|a| a.id.clone()),
                active: index.active.map(|a| a.draft),
                draft: index.draft,
                port: None,
                candidate_port: None,
                owner_conflict: false,
                owner_orphan: false,
                busy: false,
                error,
                statistics_offline: false,
                can_return: cfg.source == Source::Managed && !cfg.controller_url.is_empty(),
                diagnostics: vec![],
                service: Default::default(),
                tun: Default::default(),
            }),
            changed: watch::channel(0).0,
            endpoint: watch::channel(endpoint).0,
            running: Mutex::new(None),
            exited,
            events: Mutex::new(rx),
            bundle: Default::default(),
            log: Default::default(),
            discovered: Default::default(),
            imports: tokio::sync::Semaphore::new(1),
            #[cfg(test)]
            fault: Default::default(),
            #[cfg(test)]
            fault_for_version: Default::default(),
            #[cfg(test)]
            geo_hook: Default::default(),
        }
    }
    pub fn status(&self) -> Status {
        let mut status = self.status.read().clone();
        status.diagnostics = self.log.lock().iter().rev().take(12).cloned().collect();
        status
    }
    pub(crate) fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut s = self.status.write();
        f(&mut s);
        s.seq += 1;
        self.changed.send_replace(s.seq);
    }
    fn record_failure(&self, error: &str) {
        // Preflight can fail before a child has written anything to its pipes.
        let code = match error {
            "tcp_conflict" | "udp_conflict" | "port_owner" => "port_conflict",
            "child_exited" | "launch" | "rollback_failed" => "fatal",
            _ => "error",
        };
        process::record(&self.log, code);
    }
    pub fn offline(&self, offline: bool) {
        if self.status.read().statistics_offline != offline {
            self.update(|s| s.statistics_offline = offline)
        }
    }
    pub fn tray_status(&self) -> (Source, Option<u16>, bool) {
        let s = self.status.read();
        (s.source, s.port, s.statistics_offline)
    }
    pub fn ready(&self) -> bool {
        self.status.read().instance.is_some()
    }
    pub fn generation(&self) -> u64 {
        self.status.read().generation
    }
    pub fn external(&self) -> Result<()> {
        let status = self.status.read();
        if status.busy || !matches!(status.source, Source::External | Source::Unconfigured) {
            return Err("external_only".into());
        }
        Ok(())
    }
    pub fn target(&self) -> Result<Endpoint> {
        self.endpoint.borrow().clone().ok_or("not_connected".into())
    }
    pub fn credentials(
        &self,
        cfg: &AppSettings,
        url: &str,
        secret: &str,
        discovered: bool,
    ) -> String {
        if discovered && secret.is_empty() {
            return self
                .discovered
                .read()
                .iter()
                .find(|d| d.controller_url == url)
                .map(|d| d.secret.clone())
                .unwrap_or_default();
        }
        if secret.is_empty() && cfg.controller_url == url {
            cfg.secret.clone()
        } else {
            secret.into()
        }
    }
    pub async fn stop(&self) {
        let _ = self.stop_checked().await;
    }

    pub async fn stop_checked(&self) -> bool {
        let mut slot = self.running.lock().await;
        if let Some(child) = slot.take() {
            let stopped = child.stop_checked().await;
            if self.status.read().tun.active {
                self.update(|s| s.tun.active = false);
            }
            return stopped;
        }
        true
    }
}

#[derive(Clone, serde::Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRuntimeYaml {
    pub yaml: String,
    pub mode: String,
    pub port: u16,
    pub revision: String,
}

struct TransitionGuard<'a>(&'a crate::sysproxy_mgr::SysProxyManager);

impl<'a> TransitionGuard<'a> {
    fn begin(manager: &'a crate::sysproxy_mgr::SysProxyManager) -> Self {
        manager.set_transition(true);
        Self(manager)
    }
}

impl Drop for TransitionGuard<'_> {
    fn drop(&mut self) {
        self.0.set_transition(false);
    }
}

impl AppState {
    pub fn sync_sysproxy_core_hint(&self) {
        let s = self.core.status();
        self.sysproxy.sync_core_hint(
            s.source == Source::Managed,
            s.instance.is_some() && !s.busy,
            s.port,
        );
    }

    pub async fn set_system_proxy_checked(
        &self,
        generation: u64,
        enabled: bool,
        confirm_token: Option<String>,
    ) -> Result<crate::sysproxy_mgr::SysProxyStatus> {
        let _guard = self.mode_switch_lock.lock().await;
        if enabled {
            self.expect_core(generation)?;
            let status = self.core.status();
            if status.source != Source::Managed || status.instance.is_none() || status.busy {
                return Err("core_not_ready".into());
            }
            let port = status.port.ok_or("core_not_ready")?;
            let bypass = self.settings.read().sysproxy_bypass.clone();
            self.sync_sysproxy_core_hint();
            self.sysproxy
                .enable(port, bypass, confirm_token, true)
                .await
        } else {
            // Turning off & restoring must stay available even when statistics are offline
            // or settings/core experienced a fault.
            self.sync_sysproxy_core_hint();
            self.sysproxy.disable(None).await
        }
    }

    pub async fn restore_system_proxy_checked(
        &self,
        force_restore_ambiguous: Option<bool>,
    ) -> Result<crate::sysproxy_mgr::SysProxyStatus> {
        let _guard = self.mode_switch_lock.lock().await;
        self.sync_sysproxy_core_hint();
        self.sysproxy
            .restore_or_repair(force_restore_ambiguous)
            .await
    }

    pub async fn reset_sysproxy_bypass_checked(
        &self,
        generation: u64,
    ) -> Result<crate::sysproxy_mgr::SysProxyStatus> {
        let _guard = self.mode_switch_lock.lock().await;
        self.expect_core(generation)?;
        let defaults = crate::config::default_sysproxy_bypass();
        {
            let mut cfg = self.settings.write();
            let mut next = cfg.clone();
            next.sysproxy_bypass = defaults.clone();
            next.revision += 1;
            persist_settings(&self.app_data_dir, &next)?;
            *cfg = next;
        }
        self.sysproxy.sync_preferences(&self.settings.read());
        self.sysproxy.apply_bypass_if_active(&defaults).await
    }

    fn stage_refreshed_provider_caches(
        &self,
        active: &Version,
        yaml_bytes: &[u8],
    ) -> Result<Vec<(usize, String, Vec<u8>)>> {
        let home = self.app_data_dir.join("mihomo");
        let doc: serde_yaml::Value = serde_yaml::from_slice(yaml_bytes).map_err(|_| "yaml")?;
        let mut promoted = Vec::new();
        for (idx, cache) in active.caches.iter().enumerate() {
            let provider = &doc[cache.kind.as_str()][cache.name.as_str()];
            if provider["type"] != "http" {
                continue;
            }
            let runtime_file = home.join("providers").join(&active.id).join(&cache.key);
            if !runtime_file.exists() && !runtime_file.is_symlink() {
                return Err("missing_file".into());
            }
            if check(&runtime_file, false).is_err() {
                return Err("modified_file".into());
            }
            let new_bytes = std::fs::read(&runtime_file).map_err(|_| "storage")?;
            let new_hash = digest::digest(&new_bytes);
            if new_hash == cache.hash {
                continue;
            }
            profile::validate_provider_bytes(&doc, cache, &new_bytes)?;
            promoted.push((idx, new_hash, new_bytes));
        }
        Ok(promoted)
    }

    /// Verified rollback after a failed provider refresh: restores the previously verified
    /// provider cache files on disk and runs `run_checked` so saved routing mode and selector
    /// choices are re-applied and verified instead of drifting after a raw reload.
    async fn rollback_provider_refresh_verified(
        &self,
        active: &Version,
        yaml_bytes: &[u8],
        draft: Option<Draft>,
    ) -> Result<()> {
        let mut running = self.core.running.lock().await;
        let prev_instance = self.core.status.read().instance.clone();
        let res = match self.version_bytes(active) {
            Ok(_) => match self.run_checked(&mut running, active, yaml_bytes).await {
                Ok(()) => Ok(()),
                Err(_) => {
                    if let Some(child) = running.take() {
                        child.stop().await;
                    }
                    self.run_checked(&mut running, active, yaml_bytes).await
                }
            },
            Err(err) => Err(err),
        };
        match res {
            Ok(()) => {
                if let Some(child) = running.as_ref() {
                    if prev_instance.as_deref() != Some(child.id.as_str()) {
                        self.publish_version(active, child, draft);
                    } else {
                        self.display_mode(&active.mode);
                    }
                }
                Ok(())
            }
            Err(_) => {
                if let Some(child) = running.take() {
                    child.stop().await;
                }
                self.change_endpoint(None, Source::Managed);
                self.sysproxy
                    .handle_core_lost("rollback_failed_restored")
                    .await;
                self.core
                    .update(|s| s.error = Some("rollback_failed".into()));
                Err("rollback_failed".into())
            }
        }
    }

    /// Finish any previously interrupted index rollback recorded in `recovery/pending`
    /// before using or mutating `index.active`.
    /// Both explicit `rollbackPending: true` markers AND pre-commit multi-step transaction
    /// markers (`migrateSysproxy: true` or `needsSource: true` when `source != Managed`)
    /// are sufficient to recover `profiles.yaml` even if a sustained storage failure prevented
    /// writing a follow-up marker after `undo.commit` failed.
    fn reconcile_pending_rollback(&self, index: &mut Index) -> Result<()> {
        let root = &self.app_data_dir;
        let journal = root.join("recovery/pending");
        if !journal.exists() && !journal.is_symlink() {
            return Ok(());
        }
        if check(&journal, false).is_err() {
            return Err("rollback_failed".into());
        }
        let pending_val: serde_json::Value = std::fs::read(&journal)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| "rollback_failed".to_string())?;

        let rollback_pending = pending_val["rollbackPending"].as_bool() == Some(true);
        let migrate_sysproxy = pending_val["migrateSysproxy"].as_bool() == Some(true);
        let needs_source = pending_val["needsSource"].as_bool() == Some(true);
        let source_uncommitted = needs_source && self.settings.read().source != Source::Managed;

        if !(rollback_pending || migrate_sysproxy || source_uncommitted) {
            return Ok(());
        }

        let old_id = pending_val["old"].as_str();
        let Some(new_id) = pending_val["new"].as_str() else {
            return Err("rollback_failed".into());
        };

        let active_id = index.active.as_ref().map(|a| a.id.as_str());
        if active_id == old_id {
            let _ = std::fs::remove_file(&journal);
            return Ok(());
        }
        if active_id == Some(new_id) {
            match old_id {
                Some(expected_old)
                    if index.previous.as_ref().map(|p| p.id.as_str()) == Some(expected_old) =>
                {
                    index.active = index.previous.take();
                    index.commit(root)?;
                    let _ = std::fs::remove_file(&journal);
                    return Ok(());
                }
                None if index.previous.is_none() => {
                    index.active = None;
                    index.commit(root)?;
                    let _ = std::fs::remove_file(&journal);
                    return Ok(());
                }
                _ => {
                    // Retain the inconsistent recovery record until it can be resolved safely.
                    return Err("rollback_failed".into());
                }
            }
        }
        Err("rollback_failed".into())
    }

    pub async fn check_providers(&self, e: &Endpoint) -> Result<()> {
        if e.ipc.is_none() {
            return Ok(());
        }
        let mut index = Index::load(&self.app_data_dir)?;
        self.reconcile_pending_rollback(&mut index)?;
        let active = index.active.as_ref().ok_or("no_version")?.clone();
        // Validate read-only first so freshly refreshed runtime provider files are never
        // overwritten back to the previous snapshot before promotion.
        let yaml_bytes = self.runtime_yaml_bytes(&active)?;
        let validation: Result<Vec<(usize, String, Vec<u8>)>> = async {
            verify::providers_and_groups(e, &active, &yaml_bytes).await?;
            self.stage_refreshed_provider_caches(&active, &yaml_bytes)
        }
        .await;

        let promoted = match validation {
            Ok(promoted) => promoted,
            Err(orig_err) => {
                self.rollback_provider_refresh_verified(&active, &yaml_bytes, index.draft.clone())
                    .await?;
                self.core.update(|s| s.error = Some(orig_err.clone()));
                return Err(orig_err);
            }
        };

        if !promoted.is_empty() {
            let home = self.app_data_dir.join("mihomo");
            let rev_dir = home.join("revisions").join(&active.id);
            check(&rev_dir, true)?;
            let mut created_paths = Vec::new();
            for (idx, new_hash, new_bytes) in &promoted {
                let cache = &active.caches[*idx];
                let versioned_path =
                    Self::versioned_snapshot_path(&home, &active.id, &cache.key, new_hash);
                let existed = versioned_path.exists();
                if let Err(err) = atomic(&versioned_path, new_bytes) {
                    for p in &created_paths {
                        let _ = std::fs::remove_file(p);
                    }
                    self.rollback_provider_refresh_verified(
                        &active,
                        &yaml_bytes,
                        index.draft.clone(),
                    )
                    .await?;
                    self.core.update(|s| s.error = Some(err.clone()));
                    return Err(err);
                }
                if !existed {
                    created_paths.push(versioned_path);
                }
            }
            if let Some(active_mut) = index.active.as_mut() {
                for (idx, new_hash, _) in promoted {
                    let prev = active_mut.caches[idx].hash.clone();
                    active_mut.caches[idx].prev_hash = (!prev.is_empty()).then_some(prev);
                    active_mut.caches[idx].hash = new_hash;
                }
            }
            if let Err(err) = index.commit(&self.app_data_dir) {
                for p in &created_paths {
                    let _ = std::fs::remove_file(p);
                }
                self.rollback_provider_refresh_verified(&active, &yaml_bytes, index.draft.clone())
                    .await?;
                self.core.update(|s| s.error = Some(err.clone()));
                return Err(err);
            }
            index.prune_cache_snapshots(&self.app_data_dir);
        }

        self.core.update(|s| s.error = None);
        Ok(())
    }

    pub fn expect_core(&self, generation: u64) -> Result<()> {
        if self.explicit_quit.load(Ordering::Acquire) || self.core.generation() != generation {
            return Err("stale".into());
        }
        if self.settings.read().source == Source::Repair {
            return Err("repair_settings".into());
        }
        Ok(())
    }
    pub fn change_endpoint(&self, endpoint: Option<Endpoint>, source: Source) {
        self.invalidate_switch_check_on_reconnect();
        self.backend_mode_epoch.fetch_add(1, Ordering::AcqRel);
        self.core.endpoint.send_replace(endpoint);
        self.core.update(|s| {
            s.source = source;
            s.instance = None;
            s.tun.active = false;
            s.port = None;
            s.error = None;
            s.generation += 1;
        });
        self.sync_sysproxy_core_hint();
    }
    pub fn display_mode(&self, mode: &str) {
        self.backend_mode_epoch.fetch_add(1, Ordering::AcqRel);
        let display = format_display_mode(mode);
        *self.backend_mode.write() = display.clone();
        let tick = {
            let mut rt = self.runtime.write();
            rt.latest_tick.backend_mode = display;
            rt.latest_tick.clone()
        };
        self.dispatch_wave_tick(&tick);
    }
    pub async fn import(
        &self,
        local: Option<String>,
        url: Option<String>,
        generation: u64,
    ) -> Result<Status> {
        self.expect_core(generation)?;
        let _permit = self.core.imports.try_acquire().map_err(|_| "busy")?;
        let (bytes, source) = match (local, url) {
            (Some(text), None) => (
                text.trim_start_matches('\u{feff}').as_bytes().to_vec(),
                "local",
            ),
            (None, Some(link)) => (
                profile::decode_subscription(&profile::download(&link).await?)?,
                "remote",
            ),
            _ => return Err("invalid_source".into()),
        };
        let force_always = self.settings.read().core_find_process_mode != "profile";
        let (bytes, draft) = tokio::task::spawn_blocking(move || {
            profile::preview(&bytes, source, force_always).map(|d| (bytes, d))
        })
        .await
        .map_err(|_| "yaml")??;
        let _guard = self.mode_switch_lock.lock().await;
        self.expect_core(generation)?;
        let root = &self.app_data_dir;
        init_dirs(root)?;
        crate::profiles::migrate_legacy(root)?;
        let mut index = Index::load(root)?;
        profile::store(root, &draft, &bytes)?;
        index.draft = Some(draft.clone());
        index.commit(root)?;
        index.gc(root);
        self.core.update(|s| s.draft = Some(draft));
        Ok(self.core.status())
    }

    fn save_source(&self, source: Source) -> Result<()> {
        let mut cfg = self.settings.write();
        if source == cfg.source {
            return Ok(());
        }
        let mut next = cfg.clone();
        next.source = source;
        next.revision += 1;
        persist_settings(&self.app_data_dir, &next)?;
        *cfg = next;
        Ok(())
    }
    pub async fn leave_core(&self, generation: u64, resume: bool) -> Result<Status> {
        let _guard = self.mode_switch_lock.lock().await;
        self.expect_core(generation)?;
        let cfg = self.settings.read().clone();
        if cfg.source != Source::Managed {
            return Err("managed_only".into());
        }
        let (target, source) = if resume {
            let target = Endpoint::external(cfg.controller_url, cfg.secret)?;
            target
                .client
                .fetch_version(&target.url, &target.secret)
                .await
                .map_err(|_| "external_offline")?;
            (Some(target), Source::External)
        } else {
            (None, Source::Unconfigured)
        };
        // Restore any taken-over system proxy BEFORE stopping the managed core or switching mode.
        // If restore fails while OS still points to Pico, keep forwarding alive so the user can retry.
        self.sysproxy.set_transition(true);
        let disable_res = self.sysproxy.disable(Some("core_stopped")).await;
        self.sysproxy.set_transition(false);
        disable_res?;
        self.save_source(source)?;
        self.change_endpoint(target, source);
        self.core.stop().await;
        self.sync_sysproxy_core_hint();
        Ok(self.core.status())
    }

    pub async fn activate(
        &self,
        generation: u64,
        draft: Option<String>,
        restart: bool,
        requested_port: Option<u16>,
    ) -> Result<Status> {
        let _guard = self.mode_switch_lock.lock().await;
        self.activate_locked(generation, draft, restart, requested_port, None)
            .await
    }

    // Caller holds mode_switch_lock from the live snapshot through both commits.
    pub(crate) async fn activate_locked(
        &self,
        generation: u64,
        draft: Option<String>,
        restart: bool,
        requested_port: Option<u16>,
        mut saved: Option<(Draft, &mut crate::profiles::Catalog)>,
    ) -> Result<Status> {
        self.expect_core(generation)?;
        let mut choices = verify::ProfileSelections::default();
        let previous = if let Some((draft, catalog)) = &saved {
            let previous = crate::profiles::Catalog::load(&self.app_data_dir)?;
            let uid = catalog.current.as_deref().ok_or("missing_profile")?;
            let item = catalog.get(uid)?;
            choices.saved = item.selected.clone();
            // A URL replacement deliberately resets selections even if the UID
            // and group names match. Never read choices from an external core.
            let status = self.core.status();
            let same_source = previous.current.as_deref() == Some(uid)
                && previous
                    .get(uid)
                    .is_ok_and(|old| !old.runtime_outdated && old.url == item.url);
            if same_source
                && status.source == Source::Managed
                && status.instance.is_some()
                && previous.materialized.as_ref().is_some_and(|m| {
                    m.uid == uid
                        && m.draft_id != draft.id
                        && status.active.as_ref().is_some_and(|d| d.id == m.draft_id)
                })
            {
                choices.capture(&self.core.target()?).await?;
            }
            Some(previous)
        } else {
            None
        };
        self.core.update(|s| {
            s.busy = true;
            s.error = None;
            s.candidate_port = None;
            s.owner_conflict = false;
            s.owner_orphan = false;
        });
        let mut result = self
            .apply_version(draft, restart, requested_port, &mut saved, &mut choices)
            .await;
        if let (Err(_), Some(mut old), Some((_, catalog))) = (&result, previous, saved) {
            if old.serial != catalog.serial {
                old.serial = catalog.serial;
                if old.commit(&self.app_data_dir).is_err() {
                    result = Err("rollback_failed".into());
                }
            }
        }
        if let Err(error) = &result {
            self.core.record_failure(error);
        }
        let (candidate_port, owner_conflict, owner_orphan) = match &result {
            Err(err) => {
                if let Ok(index) = Index::load(&self.app_data_dir) {
                    index.gc(&self.app_data_dir);
                }
                let suggested =
                    if matches!(err.as_str(), "tcp_conflict" | "udp_conflict" | "port_owner") {
                        verify::available(0).ok()
                    } else {
                        None
                    };
                let orphan = if err == "owner" {
                    process::is_verified_orphan(&self.app_data_dir).await
                } else {
                    false
                };
                (suggested, err == "owner", orphan)
            }
            Ok(()) => (None, false, false),
        };
        self.core.update(|s| {
            s.busy = false;
            s.candidate_port = candidate_port;
            s.owner_conflict = owner_conflict;
            s.owner_orphan = owner_orphan;
            s.error = result.as_ref().err().cloned();
        });
        self.sync_sysproxy_core_hint();
        result?;
        // A missing group/member is a warning about a successful activation.
        if choices.partial {
            return Err("selection_partial".into());
        }
        Ok(self.core.status())
    }

    pub async fn clear_owner_conflict(&self, generation: u64) -> Result<Status> {
        let _guard = self.mode_switch_lock.lock().await;
        self.expect_core(generation)?;
        if self.core.running.lock().await.is_some() {
            return Err("busy".into());
        }
        process::clear_owner_record(&self.app_data_dir).await?;
        self.sysproxy.recover_on_startup(false).await;
        self.core.update(|s| {
            s.owner_conflict = false;
            s.owner_orphan = false;
            if s.error.as_deref() == Some("owner") {
                s.error = None;
            }
        });
        Ok(self.core.status())
    }

    pub async fn reclaim_owner_conflict(&self, generation: u64) -> Result<Status> {
        let has_active = {
            let _guard = self.mode_switch_lock.lock().await;
            self.expect_core(generation)?;
            if self.core.running.lock().await.is_some() {
                return Err("busy".into());
            }
            process::stop_verified_orphan(&self.app_data_dir).await?;
            self.sysproxy.recover_on_startup(false).await;
            self.core.update(|s| {
                s.owner_conflict = false;
                s.owner_orphan = false;
                if s.error.as_deref() == Some("owner") {
                    s.error = None;
                }
            });
            Index::load(&self.app_data_dir)
                .ok()
                .and_then(|i| i.active)
                .is_some()
        };
        if has_active {
            return self.activate(generation, None, false, None).await;
        }
        Ok(self.core.status())
    }
    fn versioned_snapshot_path(home: &Path, vid: &str, key: &str, hash: &str) -> PathBuf {
        let prefix = &hash[..hash.len().min(16)];
        home.join("revisions")
            .join(vid)
            .join(format!("{key}.{prefix}"))
    }

    fn read_cache_snapshot(home: &Path, vid: &str, cache: &Cache) -> Result<Vec<u8>> {
        let versioned = Self::versioned_snapshot_path(home, vid, &cache.key, &cache.hash);
        if versioned.exists() || versioned.is_symlink() {
            return checked_bytes(&versioned, &cache.hash);
        }
        let legacy = home.join("revisions").join(vid).join(&cache.key);
        checked_bytes(&legacy, &cache.hash)
    }

    /// Read-only integrity check for a version's original and rendered runtime YAML
    /// without mutating or reverting runtime provider cache files.
    fn runtime_yaml_bytes(&self, v: &Version) -> Result<Vec<u8>> {
        if v.manifest != env!("PICO_MANIFEST_HASH") {
            return Err("binary".into());
        }
        let home = self.app_data_dir.join("mihomo");
        check(&home.join("revisions").join(&v.id), true)?;
        let raw = self.app_data_dir.join("profiles").join(&v.draft.id);
        check(&raw, true)?;
        checked_bytes(&raw.join("original.yaml"), &v.draft.id)?;
        checked_bytes(&runtime(&home, &v.id), &v.yaml_hash)
    }

    /// Return the exact rendered runtime YAML currently handed to the managed Mihomo core (read-only).
    pub fn read_active_runtime_yaml(&self) -> Result<ActiveRuntimeYaml> {
        let index = Index::load(&self.app_data_dir)?;
        let active = index.active.ok_or("no_version")?;
        let bytes = self.runtime_yaml_bytes(&active)?;
        let yaml = String::from_utf8(bytes).map_err(|_| "yaml")?;
        Ok(ActiveRuntimeYaml {
            yaml,
            mode: active.mode,
            port: active.port,
            revision: active.id,
        })
    }

    fn version_bytes(&self, v: &Version) -> Result<Vec<u8>> {
        let yaml = self.runtime_yaml_bytes(v)?;
        let home = self.app_data_dir.join("mihomo");
        for cache in &v.caches {
            if cache.hash.is_empty() {
                continue;
            }
            let dir = home.join("providers").join(&v.id);
            check(&dir, true)?;
            let bytes = Self::read_cache_snapshot(&home, &v.id, cache)?;
            if checked_bytes(&dir.join(&cache.key), &cache.hash).is_err() {
                atomic(&dir.join(&cache.key), &bytes)?
            }
        }
        Ok(yaml)
    }

    fn rehydrate_caches(home: &Path, from: &Version, to: &mut Version) -> Result<()> {
        let has_files = to.caches.iter().any(|c| {
            from.caches
                .iter()
                .any(|old| old.key == c.key && !old.hash.is_empty())
        });
        if has_files {
            private_dir(&home.join("providers").join(&to.id))?;
        }
        for cache in &mut to.caches {
            let Some(old_cache) = from
                .caches
                .iter()
                .find(|old| old.key == cache.key && !old.hash.is_empty())
            else {
                continue;
            };
            let data = Self::read_cache_snapshot(home, &from.id, old_cache)?;
            atomic(&home.join("providers").join(&to.id).join(&cache.key), &data)?;
            atomic(&home.join("revisions").join(&to.id).join(&cache.key), &data)?;
            cache.hash = old_cache.hash.clone();
        }
        Ok(())
    }

    async fn apply_version(
        &self,
        draft: Option<String>,
        restart: bool,
        requested_port: Option<u16>,
        saved: &mut Option<(Draft, &mut crate::profiles::Catalog)>,
        choices: &mut verify::ProfileSelections,
    ) -> Result<()> {
        let root = &self.app_data_dir;
        init_dirs(root)?;
        let home = root.join("mihomo");
        let bundle = self.core.bundle.read().clone();
        let mut index = Index::load(root)?;
        self.reconcile_pending_rollback(&mut index)?;
        let mut next = index.clone();
        let mut running = self.core.running.lock().await;
        let old = running.as_ref().and(index.active.as_ref());
        if running.is_none() {
            #[cfg(target_os = "macos")]
            self.ensure_service().await?;
            process::check_owner(root)?
        }
        let resolved_port = match requested_port {
            Some(0) => Some(verify::available(0)?),
            Some(p) if p < 1024 && !service::required() => return Err("invalid_port".into()),
            other => other,
        };
        let force_always = self.settings.read().core_find_process_mode != "profile";
        let (mut v, bytes) = if let Some(id) = draft {
            let d = saved
                .as_ref()
                .map(|(draft, _)| draft)
                .or(index.draft.as_ref())
                .filter(|d| d.id == id)
                .ok_or("stale")?;
            if let Some(e) = &d.issue {
                return Err(e.clone());
            }
            if index.active.as_ref().is_some_and(|a| {
                a.draft.id == id
                    && a.manifest == env!("PICO_MANIFEST_HASH")
                    && resolved_port.is_none_or(|p| p == a.port)
            }) {
                let v = index.active.clone().unwrap();
                let bytes = self.runtime_yaml_bytes(&v)?;
                if !profile::needs_process_mode_rerender(root, &v, &bytes, force_always) {
                    if !restart && running.as_ref().is_some_and(Running::alive) {
                        if let Some((_, catalog)) = saved {
                            catalog.commit(root)?;
                            return Ok(());
                        }
                        next.draft = None;
                        next.commit(root)?;
                        self.core.update(|s| s.draft = None);
                        return Ok(());
                    }
                    self.version_bytes(&v)?;
                    (v, bytes)
                } else {
                    self.version_bytes(&v)?;
                    let (mut next_v, next_bytes) = profile::render(root, d, v.port, force_always)?;
                    next_v.mode = v.mode.clone();
                    next_v.selected = v.selected.clone();
                    private_dir(&home.join("revisions").join(&next_v.id))?;
                    Self::rehydrate_caches(&home, &v, &mut next_v)?;
                    process::preflight(root, &bundle, &next_v, &next_bytes, &self.core.log).await?;
                    atomic(&runtime(&home, &next_v.id), &next_bytes)?;
                    next.previous = index.active.clone();
                    (next_v, next_bytes)
                }
            } else {
                let port = match resolved_port {
                    Some(p) => p,
                    None => match index.active.as_ref() {
                        Some(a) => a.port,
                        None => verify::available(0)?,
                    },
                };
                let (mut v, bytes) = profile::render(root, d, port, force_always)?;
                private_dir(&home.join("revisions").join(&v.id))?;
                if let Some(active) = index.active.as_ref().filter(|a| a.draft.id == id) {
                    // Verify retained original profile and rehydrate verified provider snapshots
                    // even when upgrading from an older pinned asset manifest.
                    let raw = root.join("profiles").join(&active.draft.id);
                    check(&raw, true)?;
                    checked_bytes(&raw.join("original.yaml"), &active.draft.id)?;
                    if active.manifest == env!("PICO_MANIFEST_HASH") {
                        self.version_bytes(active)?;
                    }
                    v.mode = active.mode.clone();
                    v.selected = active.selected.clone();
                    Self::rehydrate_caches(&home, active, &mut v)?;
                } else {
                    let mut shutdown = self.shutdown_tx.subscribe();
                    tokio::select! {
                        _ = shutdown.wait_for(|&quit| quit) => return Err("stale".into()),
                        result = tokio::time::timeout(
                            Duration::from_secs(30),
                            profile::prepare_cache(&home, &mut v, &bytes),
                        ) => result.map_err(|_| "provider")??,
                    }
                    for cache in &v.caches {
                        if cache.hash.is_empty() {
                            continue;
                        }
                        let source = home.join("providers").join(&v.id).join(&cache.key);
                        atomic(
                            &home.join("revisions").join(&v.id).join(&cache.key),
                            &checked_bytes(&source, &cache.hash)?,
                        )?;
                    }
                }
                process::preflight(root, &bundle, &v, &bytes, &self.core.log).await?;
                atomic(&runtime(&home, &v.id), &bytes)?;
                next.previous = index.active.clone();
                (v, bytes)
            }
        } else {
            let current = index.active.clone().ok_or("no_version")?;
            let target_port = resolved_port.unwrap_or(current.port);
            let port_changed = target_port != current.port;
            let manifest_upgraded = current.manifest != env!("PICO_MANIFEST_HASH");
            if manifest_upgraded {
                // Explicit transactional upgrade path when bundled Mihomo or Geo assets changed:
                // verify retained original.yaml + cached provider snapshots, render & preflight
                // a fresh candidate against the current pinned assets, then promote atomically.
                let raw_dir = root.join("profiles").join(&current.draft.id);
                check(&raw_dir, true)?;
                let raw = checked_bytes(&raw_dir.join("original.yaml"), &current.draft.id)?;
                let refreshed_draft = profile::preview(&raw, &current.draft.source, force_always)?;
                if let Some(issue) = &refreshed_draft.issue {
                    return Err(issue.clone());
                }
                let (mut v, bytes) =
                    profile::render(root, &refreshed_draft, target_port, force_always)?;
                v.mode = current.mode.clone();
                v.selected = current.selected.clone();
                private_dir(&home.join("revisions").join(&v.id))?;
                Self::rehydrate_caches(&home, &current, &mut v)?;
                process::preflight(root, &bundle, &v, &bytes, &self.core.log).await?;
                atomic(&runtime(&home, &v.id), &bytes)?;
                next.previous = index.active.clone();
                (v, bytes)
            } else {
                let current_bytes = self.version_bytes(&current)?;
                let process_mode_changed = profile::needs_process_mode_rerender(
                    root,
                    &current,
                    &current_bytes,
                    force_always,
                );
                if port_changed || process_mode_changed {
                    let mut refreshed_draft = current.draft.clone();
                    if process_mode_changed {
                        let raw = checked_bytes(
                            &root
                                .join("profiles")
                                .join(&current.draft.id)
                                .join("original.yaml"),
                            &current.draft.id,
                        )?;
                        if let Ok(updated) =
                            profile::preview(&raw, &current.draft.source, force_always)
                        {
                            refreshed_draft = updated;
                        }
                    }
                    let (mut v, bytes) =
                        profile::render(root, &refreshed_draft, target_port, force_always)?;
                    v.mode = current.mode.clone();
                    v.selected = current.selected.clone();
                    private_dir(&home.join("revisions").join(&v.id))?;
                    Self::rehydrate_caches(&home, &current, &mut v)?;
                    process::preflight(root, &bundle, &v, &bytes, &self.core.log).await?;
                    atomic(&runtime(&home, &v.id), &bytes)?;
                    next.previous = index.active.clone();
                    (v, bytes)
                } else {
                    (current, current_bytes)
                }
            }
        };
        if self.explicit_quit.load(Ordering::Acquire) {
            return Err("stale".into());
        }
        // Refuse port changes while any unresolved System Proxy recovery record (e.g. RestoreFailed)
        // or unreconciled in-flight operation (e.g. uncertain bypass write) may reference the old state.
        let port_switching = old.is_some_and(|a| a.port != v.port)
            || index.active.as_ref().is_some_and(|a| a.port != v.port);
        if port_switching {
            if self.sysproxy.has_pending_recovery() {
                return Err("sysproxy_pending_recovery".into());
            }
            self.sysproxy
                .reconcile_active_in_flight_before_port_change()
                .await?;
        }
        if old.is_none_or(|a| a.port != v.port) {
            verify::available(v.port)?;
        }
        process::geo(&home, &bundle, &v, &bytes)?;
        let migrate_from_port = old.and_then(|a| {
            (a.port != v.port && self.sysproxy.is_active_on_port(a.port)).then_some(a.port)
        });
        let _sysproxy_transition = TransitionGuard::begin(&self.sysproxy);

        let prior_active_id = index.active.as_ref().map(|a| a.id.clone());
        let source_needs_managed = self.settings.read().source != Source::Managed;
        let journal = root.join("recovery/pending");
        save(
            &journal,
            &serde_json::json!({
                "old": prior_active_id,
                "new": v.id,
                "serial": index.serial,
                "migrateSysproxy": migrate_from_port.is_some(),
                "needsSource": source_needs_managed,
                "oldPort": old.map(|a| a.port),
                "newPort": v.port,
            }),
        )?;
        self.switch_check.write().take();
        if restart {
            if let Some(child) = running.take() {
                child.stop().await;
            }
        }
        let mut index_rollback_failed = false;
        let result = async {
            self.run_checked_with_choices(
                &mut running,
                &v,
                &bytes,
                saved.as_ref().map(|_| &mut *choices),
            )
            .await?;
            let clear_draft = index.draft.as_ref().is_some_and(|d| d.id == v.draft.id);
            if clear_draft {
                next.draft = None;
            }
            if let Some((_, catalog)) = saved {
                let uid = catalog.current.clone().ok_or("missing_profile")?;
                v.selected = std::mem::take(&mut choices.saved);
                catalog.get_mut(&uid)?.selected.clone_from(&v.selected);
                catalog.commit(root)?;
            }
            next.active = Some(v.clone());
            let committed_index = index
                .active
                .as_ref()
                .is_none_or(|a| a.id != v.id || a.selected != v.selected)
                || clear_draft;
            if committed_index {
                #[cfg(test)]
                self.inject_fault("storage")?;
                next.commit(root)?;
            }
            let save_source_res = {
                #[cfg(test)]
                {
                    self.check_save_source_fault()
                        .and_then(|_| self.save_source(Source::Managed))
                }
                #[cfg(not(test))]
                {
                    self.save_source(Source::Managed)
                }
            };
            if let Err(e) = save_source_res {
                if committed_index {
                    let mut undo = index.clone();
                    undo.serial = next.serial;
                    #[cfg(test)]
                    let rb_res = self.check_rollback_fault().and_then(|_| undo.commit(root));
                    #[cfg(not(test))]
                    let rb_res = undo.commit(root);
                    if rb_res.is_err() {
                        index_rollback_failed = true;
                    }
                }
                return Err(e);
            }
            if let Some(old_port) = migrate_from_port {
                if let Err(e) = self.sysproxy.migrate_port(old_port, v.port).await {
                    if committed_index {
                        let mut undo = index.clone();
                        undo.serial = next.serial;
                        #[cfg(test)]
                        let rb_res = self.check_rollback_fault().and_then(|_| undo.commit(root));
                        #[cfg(not(test))]
                        let rb_res = undo.commit(root);
                        if rb_res.is_err() {
                            index_rollback_failed = true;
                        }
                    }
                    return Err(e);
                }
            }
            self.publish_version(&v, running.as_ref().unwrap(), next.draft.clone());
            Ok(())
        }
        .await;
        if let Err(err) = result {
            let persist_rollback_marker = || {
                #[cfg(test)]
                if self.inject_fault("storage_rollback_sustained").is_err()
                    || self.inject_fault("save_source_rollback_sustained").is_err()
                {
                    return;
                }
                let _ = save(
                    &journal,
                    &serde_json::json!({
                        "old": prior_active_id,
                        "new": v.id,
                        "serial": next.serial,
                        "migrateSysproxy": migrate_from_port.is_some(),
                        "needsSource": source_needs_managed,
                        "rollbackPending": true,
                    }),
                );
            };
            if let Some(old) = old {
                let recovery = async {
                    let bytes = self.version_bytes(old)?;
                    if err == "reload_unknown" || running.as_ref().is_some_and(|r| !r.alive()) {
                        if let Some(child) = running.take() {
                            child.stop().await;
                        }
                    }
                    self.run_checked(&mut running, old, &bytes).await
                }
                .await;
                if recovery.is_ok() {
                    self.publish_version(old, running.as_ref().unwrap(), index.draft.clone());
                    if index_rollback_failed {
                        // Attempt to record explicit `rollbackPending: true`; even if sustained
                        // storage failure prevents writing this marker, the original pre-commit
                        // `recovery/pending` remains on disk with `migrateSysproxy`/`needsSource`
                        // and `old: prior_active_id` so the next startup still rolls back cleanly.
                        persist_rollback_marker();
                        return Err("rollback_failed".into());
                    }
                    let _ = std::fs::remove_file(journal);
                    return Err(err);
                }
                self.change_endpoint(None, Source::Managed);
            }
            if let Some(child) = running.take() {
                child.stop().await;
            }
            if old.is_some() {
                // Core is down after rollback failure; immediately restore Pico-owned system proxy
                // so OS traffic is not stranded on a dead port.
                self.sysproxy
                    .handle_core_lost("rollback_failed_restored")
                    .await;
            }
            if index_rollback_failed {
                persist_rollback_marker();
                return Err("rollback_failed".into());
            }
            if old.is_some() {
                return Err("rollback_failed".into());
            }
            let _ = std::fs::remove_file(journal);
            return Err(err);
        }
        let _ = std::fs::remove_file(journal);
        next.gc(root);
        Ok(())
    }

    #[cfg(test)]
    fn check_save_source_fault(&self) -> Result<()> {
        let mut fault = self.core.fault.lock();
        if *fault == Some("save_source") {
            fault.take();
            return Err("save_source".into());
        }
        if *fault == Some("save_source_rollback_sustained") {
            return Err("save_source_rollback_sustained".into());
        }
        Ok(())
    }

    #[cfg(test)]
    fn check_rollback_fault(&self) -> Result<()> {
        let mut fault = self.core.fault.lock();
        if *fault == Some("storage_rollback") {
            fault.take();
            return Err("storage_rollback".into());
        }
        if matches!(
            *fault,
            Some("storage_rollback_sustained" | "save_source_rollback_sustained")
        ) {
            // Keep fault armed so the follow-up `recovery/pending` save also fails.
            return Err("storage_rollback_sustained".into());
        }
        Ok(())
    }

    #[cfg(test)]
    fn inject_fault(&self, code: &str) -> Result<()> {
        let mut fault = self.core.fault.lock();
        if *fault == Some(code) {
            fault.take();
            return Err(code.into());
        }
        Ok(())
    }

    async fn run_checked(
        &self,
        slot: &mut Option<Running>,
        v: &Version,
        bytes: &[u8],
    ) -> Result<()> {
        self.run_checked_with_choices(slot, v, bytes, None).await
    }

    async fn run_checked_with_choices(
        &self,
        slot: &mut Option<Running>,
        v: &Version,
        bytes: &[u8],
        choices: Option<&mut verify::ProfileSelections>,
    ) -> Result<()> {
        let root = &self.app_data_dir;
        let path = runtime(&root.join("mihomo"), &v.id);
        checked_bytes(&path, &v.yaml_hash)?;
        #[cfg(test)]
        if let Some((target_id, code)) = self.core.fault_for_version.lock().clone() {
            if target_id == v.id {
                return Err(code.into());
            }
        }
        let startup = Arc::new(self.core.log.clone());
        if let Some(child) = slot {
            #[cfg(target_os = "macos")]
            let result = if let Some(session) = &child.endpoint.client.service {
                session
                    .reload(&child.endpoint, root, v, bytes, child.tun.clone())
                    .await
            } else if let Some(tun) = &child.tun {
                child
                    .endpoint
                    .client
                    .reload_payload(tun.render(bytes)?)
                    .await
            } else {
                child.endpoint.client.reload(&path).await
            };
            #[cfg(not(target_os = "macos"))]
            let result = child.endpoint.client.reload(&path).await;
            #[cfg(test)]
            let result = result.and_then(|_| self.inject_fault("reload_unknown"));
            if let Err(e) = result {
                if e == "reload_unknown" {
                    // A lost response may mean ApplyConfig is still running.
                    // Read back once, then recover via a fresh instance. Never retry the PUT blindly.
                    let _ = child
                        .endpoint
                        .client
                        .fetch_configs("http://localhost", "")
                        .await;
                }
                return Err(e);
            }
        } else {
            *slot = Some(
                process::start(
                    root,
                    v,
                    &startup,
                    self.core.exited.clone(),
                    #[cfg(target_os = "macos")]
                    None,
                    #[cfg(target_os = "macos")]
                    bytes,
                )
                .await?,
            );
        }
        tokio::time::timeout(
            Duration::from_secs(12),
            verify::running(slot.as_ref().unwrap(), v, bytes, choices),
        )
        .await
        .map_err(|_| "probe_timeout")??;
        #[cfg(target_os = "macos")]
        if let Some(child) = slot {
            if let Some(tun) = &child.tun {
                tun.verify(child).await.map_err(|_| "reload_unknown")?;
            } else if child.endpoint.client.service.is_some() {
                let cfg = child
                    .endpoint
                    .client
                    .local_json("configs")
                    .await
                    .map_err(|_| "reload_unknown")?;
                if cfg["tun"]["enable"] != false {
                    return Err("reload_unknown".into());
                }
            }
        }
        // Use verified readiness even when the profile suppresses info output.
        process::record(&startup, "ipc");
        process::record(&startup, "mixed_ready");
        Ok(())
    }

    fn publish_version(&self, v: &Version, child: &Running, draft: Option<Draft>) {
        if self.core.status.read().instance.as_ref() != Some(&child.id) {
            self.change_endpoint(Some(child.endpoint.clone()), Source::Managed);
        }
        self.core.discovered.write().clear();
        self.display_mode(&v.mode);
        let can_return = !self.settings.read().controller_url.is_empty();
        self.core.update(|s| {
            s.generation += 1;
            s.revision = Some(v.id.clone());
            s.instance = Some(child.id.clone());
            #[cfg(target_os = "macos")]
            {
                s.tun.active = child.tun.is_some();
            }
            s.port = Some(v.port);
            s.candidate_port = None;
            s.owner_conflict = false;
            s.owner_orphan = false;
            s.active = Some(v.draft.clone());
            s.draft = draft;
            s.can_return = can_return;
        });
        self.sync_sysproxy_core_hint();
    }

    pub async fn set_mode_checked(&self, e: &Endpoint, mode: &str) -> Result<()> {
        if e.ipc.is_some()
            && mode == "rule"
            && self
                .core
                .status
                .read()
                .active
                .as_ref()
                .is_none_or(|d| d.rules == 0)
        {
            return Err("no_rules".into());
        }
        let before = e
            .client
            .fetch_configs(&e.url, &e.secret)
            .await
            .map_err(|_| "ipc_unavailable")?
            .mode;
        self.backend_mode_epoch.fetch_add(1, Ordering::AcqRel);
        let result = async {
            verify::set_mode(e, mode).await?;
            if e.ipc.is_some() {
                let mut index = Index::load(&self.app_data_dir)?;
                self.reconcile_pending_rollback(&mut index)?;
                index.active.as_mut().ok_or("no_version")?.mode = mode.into();
                index.commit(&self.app_data_dir)?;
            }
            Ok(())
        }
        .await;
        if let Err(err) = result {
            if verify::set_mode(e, &before).await.is_err() {
                self.core
                    .update(|s| s.error = Some("rollback_failed".into()));
                return Err("rollback_failed".into());
            }
            return Err(err);
        }
        self.display_mode(mode);
        Ok(())
    }
    pub async fn select_checked(&self, e: &Endpoint, group: &str, node: &str) -> Result<()> {
        if e.ipc.is_none() {
            return e.client.select_proxy(&e.url, &e.secret, group, node).await;
        }
        let before = verify::member(
            &e.client
                .fetch_proxies(&e.url, &e.secret)
                .await
                .map_err(|_| "ipc_unavailable")?,
            group,
            node,
        )?;
        let mut index = Index::load(&self.app_data_dir)?;
        self.reconcile_pending_rollback(&mut index)?;
        let mut candidate = index.active.as_ref().ok_or("no_version")?.clone();
        candidate.selected.insert(group.into(), node.into());

        // Reconcile any background/scheduled Mihomo provider refresh before committing a
        // selection that may depend on newly introduced nodes, so offline restart stays valid.
        let mut created_snapshots = Vec::new();
        let mut promoted_any = false;
        let yaml_bytes = self.runtime_yaml_bytes(&candidate)?;
        let staged = self.stage_refreshed_provider_caches(&candidate, &yaml_bytes)?;
        if !staged.is_empty() {
            verify::providers_and_groups(e, &candidate, &yaml_bytes).await?;
            let home = self.app_data_dir.join("mihomo");
            let rev_dir = home.join("revisions").join(&candidate.id);
            check(&rev_dir, true)?;
            for (idx, new_hash, new_bytes) in &staged {
                let cache = &candidate.caches[*idx];
                let versioned_path =
                    Self::versioned_snapshot_path(&home, &candidate.id, &cache.key, new_hash);
                let existed = versioned_path.exists();
                if let Err(err) = atomic(&versioned_path, new_bytes) {
                    for p in &created_snapshots {
                        let _ = std::fs::remove_file(p);
                    }
                    return Err(err);
                }
                if !existed {
                    created_snapshots.push(versioned_path);
                }
            }
            for (idx, new_hash, _) in staged {
                let prev = candidate.caches[idx].hash.clone();
                candidate.caches[idx].prev_hash = (!prev.is_empty()).then_some(prev);
                candidate.caches[idx].hash = new_hash;
            }
            promoted_any = true;
        }

        index.active = Some(candidate);
        let result = async {
            verify::set_member(e, group, node).await?;
            index.commit(&self.app_data_dir)
        }
        .await;
        if result.is_err() {
            for p in &created_snapshots {
                let _ = std::fs::remove_file(p);
            }
            if verify::set_member(e, group, &before).await.is_err() {
                self.core
                    .update(|s| s.error = Some("rollback_failed".into()));
                return Err("rollback_failed".into());
            }
        } else if promoted_any {
            index.prune_cache_snapshots(&self.app_data_dir);
        }
        result
    }

    pub fn geo_status(&self) -> geo::GeoStatus {
        let home = self.app_data_dir.join("mihomo");
        let can_update = self.settings.read().source == Source::Managed && self.core.ready();
        geo::status(&home, can_update, vec![])
    }

    async fn invoke_geo_updater(&self, home: &Path) -> Result<()> {
        #[cfg(test)]
        if let Some(hook) = *self.core.geo_hook.lock() {
            return hook(home);
        }
        if service::required() {
            // Download on the unprivileged side so snapshot, verification and
            // rollback all refer to the same user-owned files.
            let manifest: serde_json::Value =
                serde_json::from_str(include_str!("../../core-assets.json")).map_err(|_| "geo")?;
            for name in geo::FILES {
                let path = home.join(name);
                let file = manifest["geo"][name]["file"].as_str().ok_or("geo")?;
                let url = format!(
                    "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/release/{file}"
                );
                let data = profile::download_bounded(&url, 128 * 1024 * 1024)
                    .await
                    .map_err(|_| "geo_update")?;
                atomic(&path, &data)?;
            }
            return Ok(());
        }
        let endpoint = self.core.target()?;
        endpoint
            .client
            .update_geo()
            .await
            .map_err(|_| "geo_update".into())
    }

    async fn reload_after_geo(&self, version: &Version, bytes: &[u8]) -> Result<()> {
        let mut slot = self.core.running.lock().await;
        tokio::time::timeout(
            Duration::from_secs(12),
            self.run_checked(&mut slot, version, bytes),
        )
        .await
        .map_err(|_| "probe_timeout")??;
        Ok(())
    }

    pub async fn update_geo(&self, generation: u64) -> Result<geo::GeoStatus> {
        let _guard = self.mode_switch_lock.lock().await;
        self.expect_core(generation)?;
        if self.settings.read().source != Source::Managed {
            return Err("geo_core_required".into());
        }
        if !self.core.ready() {
            return Err("geo_core_required".into());
        }
        let root = &self.app_data_dir;
        let home = root.join("mihomo");
        let index = Index::load(root)?;
        let version = index
            .active
            .clone()
            .ok_or_else(|| "no_version".to_string())?;
        let bytes = self.runtime_yaml_bytes(&version)?;
        let required = geo::required_files(&bytes);
        let snapshot = geo::snapshot(&home)?;
        self.core.update(|s| {
            s.busy = true;
            s.error = None;
        });
        let outcome: Result<Vec<String>> = async {
            self.invoke_geo_updater(&home).await?;
            let changed = geo::inspect_after_update(&home, &required)?;
            self.reload_after_geo(&version, &bytes).await?;
            geo::commit_update(&home, &changed)?;
            Ok(changed)
        }
        .await;
        let result = match outcome {
            Ok(changed) => Ok(geo::status(&home, true, changed)),
            Err(err) => {
                let restored = geo::restore(&home, &snapshot);
                let reloaded = if restored.is_ok() {
                    self.reload_after_geo(&version, &bytes).await
                } else {
                    Err("rollback_failed".into())
                };
                let _ = geo::set_error(&home, err.as_str());
                if restored.is_err() || reloaded.is_err() {
                    self.core.update(|s| {
                        s.busy = false;
                        s.error = Some("rollback_failed".into());
                    });
                    return Err("rollback_failed".into());
                }
                Err(err)
            }
        };
        self.core.update(|s| s.busy = false);
        result
    }

    async fn activate_previous(&self, generation: u64) -> Result<()> {
        let _guard = self.mode_switch_lock.lock().await;
        self.expect_core(generation)?;
        let root = &self.app_data_dir;
        let mut index = Index::load(root)?;
        self.reconcile_pending_rollback(&mut index)?;
        let Some(prev) = index.previous.clone() else {
            return Err("no_version".into());
        };
        if index.active.as_ref().is_some_and(|a| a.id == prev.id) {
            return Err("no_version".into());
        }
        self.core.update(|s| {
            s.busy = true;
            s.error = None;
            s.candidate_port = None;
            s.owner_conflict = false;
            s.owner_orphan = false;
        });
        let result = async {
            let mut running = self.core.running.lock().await;
            if running.is_none() {
                #[cfg(target_os = "macos")]
                self.ensure_service().await?;
                process::check_owner(root)?;
            }
            let home = root.join("mihomo");
            let bundle = self.core.bundle.read().clone();
            let bytes = self.version_bytes(&prev)?;
            verify::available(prev.port)?;
            process::geo(&home, &bundle, &prev, &bytes)?;
            let journal = root.join("recovery/pending");
            save(
                &journal,
                &serde_json::json!({"old":index.active.as_ref().map(|v|&v.id),"new":prev.id,"serial":index.serial}),
            )?;
            let run_res = async {
                self.run_checked(&mut running, &prev, &bytes).await?;
                let mut next = index.clone();
                next.active = Some(prev.clone());
                next.previous = None;
                next.commit(root)?;
                // Never tear down a recovered core because its catalog is
                // unavailable. Reconciliation retries on the next catalog read.
                let _ = crate::profiles::bind_active(root, &prev.draft.id);
                self.publish_version(&prev, running.as_ref().unwrap(), next.draft.clone());
                Ok::<Index, String>(next)
            }
            .await;
            match run_res {
                Ok(next) => {
                    let _ = std::fs::remove_file(journal);
                    next.gc(root);
                    Ok(())
                }
                Err(e) => {
                    if let Some(child) = running.take() {
                        child.stop().await;
                    }
                    let _ = std::fs::remove_file(journal);
                    Err(e)
                }
            }
        }
        .await;
        if let Err(error) = &result {
            self.core.record_failure(error);
        }
        let (candidate_port, owner_conflict, owner_orphan) = match &result {
            Err(err) => (
                matches!(err.as_str(), "tcp_conflict" | "udp_conflict" | "port_owner")
                    .then(|| verify::available(0).ok())
                    .flatten(),
                err == "owner",
                if err == "owner" {
                    process::is_verified_orphan(&self.app_data_dir).await
                } else {
                    false
                },
            ),
            Ok(()) => (None, false, false),
        };
        self.core.update(|s| {
            s.busy = false;
            s.candidate_port = candidate_port;
            s.owner_conflict = owner_conflict;
            s.owner_orphan = owner_orphan;
            s.error = result.as_ref().err().cloned();
        });
        result
    }

    async fn wait_backoff(
        &self,
        delay: Duration,
        generation: u64,
        shutdown: &mut watch::Receiver<bool>,
        changed: &mut watch::Receiver<u64>,
    ) -> bool {
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            if *shutdown.borrow() || self.core.generation() != generation {
                return false;
            }
            tokio::select! {
                _ = &mut sleep => return !*shutdown.borrow() && self.core.generation() == generation,
                res = shutdown.changed() => {
                    if res.is_err() || *shutdown.borrow() {
                        return false;
                    }
                }
                res = changed.changed() => {
                    if res.is_err() || self.core.generation() != generation {
                        return false;
                    }
                }
            }
        }
    }

    pub async fn supervise(self: Arc<Self>) {
        self.sync_sysproxy_core_hint();
        let has_live_owner = process::has_live_owner_record(&self.app_data_dir);
        self.sysproxy.recover_on_startup(has_live_owner).await;

        if self.settings.read().source == Source::Managed {
            let activated = self
                .activate(self.core.generation(), None, false, None)
                .await;
            if activated.is_ok() {
                let cfg = self.settings.read().clone();
                let status = self.core.status();
                if cfg.source == Source::Managed
                    && cfg.sysproxy_auto_enable
                    && !self.sysproxy.has_pending_recovery()
                    && status.instance.is_some()
                {
                    if let Some(port) = status.port {
                        let _ = self
                            .sysproxy
                            .enable(port, cfg.sysproxy_bypass, None, true)
                            .await;
                    }
                }
            }
        }
        let mut events = self.core.events.lock().await;
        let mut shutdown = self.shutdown_tx.subscribe();
        let mut changed = self.core.changed.subscribe();
        let delays = if cfg!(test) {
            [
                Duration::from_millis(40),
                Duration::from_millis(80),
                Duration::from_millis(120),
            ]
        } else {
            [
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(5),
            ]
        };
        let mut next_health = tokio::time::Instant::now();
        let mut was_active = false;
        loop {
            let active = self.core.status.read().tun.active;
            if active && !was_active {
                next_health = tokio::time::Instant::now() + Duration::from_secs(5);
            }
            was_active = active;
            let next_id = tokio::select! {
                _ = changed.changed(), if cfg!(target_os="macos") => continue,
                _ = tokio::time::sleep_until(next_health), if active => {
                    next_health = tokio::time::Instant::now() + Duration::from_secs(5);
                    #[cfg(target_os="macos")]
                    self.poll_tun().await;
                    continue;
                }
                _ = async { let _ = shutdown.wait_for(|&quit| quit).await; } => None,
                ev = events.recv() => ev,
            };
            let Some(id) = next_id else {
                break;
            };
            if *shutdown.borrow() {
                break;
            }
            let generation = {
                let _guard = self.mode_switch_lock.lock().await;
                if self.explicit_quit.load(Ordering::Acquire)
                    || self.core.status.read().instance.as_ref() != Some(&id)
                {
                    continue;
                }
                if self.core.status.read().tun.active {
                    self.core.update(|s| {
                        s.tun.error.get_or_insert_with(|| "listener".into());
                    });
                }
                self.core.stop().await;
                self.change_endpoint(None, Source::Managed);
                self.core.record_failure("child_exited");
                self.core.update(|s| s.error = Some("child_exited".into()));
                // Immediately restore Pico-owned system proxy on unexpected core exit
                // so OS apps are not pointed at a dead port during retry backoff.
                self.sysproxy.handle_core_lost("core_exited_restored").await;
                self.core.generation()
            };
            let mut recovered = false;
            let mut retryable_exhausted = false;
            for delay in delays {
                if !self
                    .wait_backoff(delay, generation, &mut shutdown, &mut changed)
                    .await
                {
                    retryable_exhausted = false;
                    break;
                }
                match self.activate(generation, None, false, None).await {
                    Ok(_) => {
                        recovered = true;
                        break;
                    }
                    Err(e)
                        if matches!(
                            e.as_str(),
                            "child_exited" | "ipc_unavailable" | "launch" | "probe_timeout"
                        ) =>
                    {
                        retryable_exhausted = true;
                        continue;
                    }
                    Err(_) => {
                        retryable_exhausted = false;
                        break;
                    }
                }
            }
            if !recovered
                && retryable_exhausted
                && !*shutdown.borrow()
                && self.core.generation() == generation
            {
                let _ = self.activate_previous(generation).await;
            }
        }
    }
}

#[cfg(test)]
mod tests;
