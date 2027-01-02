pub mod backend;
#[cfg(target_os = "macos")]
pub(crate) mod crash_recovery;
#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(test)]
mod tests;

use crate::config::{default_sysproxy_bypass, AppSettings, Source};
use crate::core_manager::storage::{check, private_dir, save, unique_id};
use crate::state::AppState;
use backend::{
    normalize_bypass_cmp, OsNetworkState, ProtocolProxy, ProxyStep, ServiceProxySnapshot,
    SimulatedBackend, SysProxyBackend, UnsupportedBackend,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch, Mutex, Notify};

pub fn is_isolated_runtime() -> bool {
    cfg!(test) || cfg!(debug_assertions) || std::env::var_os("PICO_DATA_DIR").is_some()
}

pub fn sanitize_bypass_list(items: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in items {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        if s.starts_with('-')
            || s.len() > 253
            || s.chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\'' || c == '"')
        {
            return Err("invalid_bypass".into());
        }
        if seen.insert(s.to_string()) {
            out.push(s.to_string());
        }
        if out.len() >= 128 {
            break;
        }
    }
    Ok(out)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SysProxyOsEvent {
    SystemWake,
    NetworkOrProxyChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardCheckReason {
    Periodic,
    SystemWake,
    NetworkOrProxyChanged,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecordPhase {
    Applying,
    Active,
    Migrating,
    Restoring,
    RestoreFailed,
    NeedsConfirmation,
}

/// Persisted strictly in backend-private `<app_data_dir>/recovery/sysproxy.json` (0600).
/// Never serialized directly to frontend IPC or logs (may contain PAC URLs / original proxy settings).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTakeoverRecord {
    pub takeover_id: String,
    pub service_id: String,
    pub service_name: String,
    pub observed_primary_service_id: Option<String>,
    /// True pre-Pico user settings for this service. Never overwritten during port migration.
    pub original: ServiceProxySnapshot,
    /// Exact target settings Pico wrote (or intends to write).
    pub target: ServiceProxySnapshot,
    /// Previous Pico target during a port migration so rollback restores old_port while keeping `original`.
    pub previous_target: Option<ServiceProxySnapshot>,
    pub planned_steps: Vec<ProxyStep>,
    pub written_steps: Vec<ProxyStep>,
    pub in_flight_step: Option<ProxyStep>,
    pub active_port: Option<u16>,
    pub target_port: u16,
    pub phase: RecordPhase,
    pub pending_restore_steps: Vec<ProxyStep>,
    #[serde(default)]
    pub ambiguous_steps: Vec<ProxyStep>,
    pub external_modified_steps: Vec<ProxyStep>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SysProxyJournal {
    pub version: u32,
    pub records: Vec<ServiceTakeoverRecord>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SysProxyDisplayState {
    Unsupported,
    Off,
    Busy,
    Active,
    ExternalModified,
    NeedsRepair,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SysProxyConflictInfo {
    pub kind: String,
    pub service_name: String,
    pub new_service_name: Option<String>,
    pub has_pac: bool,
    pub has_auto_discovery: bool,
    pub changed_fields: Vec<String>,
    pub failed_steps: Vec<String>,
    #[serde(default)]
    pub confirm_token: Option<String>,
}

/// Sanitized status snapshot sent to frontend and native tray.
/// Contains ZERO credentials, ZERO PAC URLs, and ZERO raw external proxy addresses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SysProxyStatus {
    pub seq: u64,
    pub supported: bool,
    pub simulated: bool,
    pub desired: bool,
    pub state: SysProxyDisplayState,
    pub can_enable: bool,
    pub core_port: Option<u16>,
    pub active_port: Option<u16>,
    pub service_name: Option<String>,
    pub os_http_enabled: bool,
    pub os_https_enabled: bool,
    pub os_socks_enabled: bool,
    pub os_pac_enabled: bool,
    pub os_auto_discovery: bool,
    pub os_matches_pico: bool,
    pub guard_enabled: bool,
    pub guard_interval_sec: u32,
    pub guard_paused: bool,
    pub auto_enable_on_start: bool,
    pub bypass: Vec<String>,
    pub has_pending_recovery: bool,
    pub last_notice: Option<String>,
    pub error: Option<String>,
    pub conflict: Option<SysProxyConflictInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingPacConfirmation {
    token: String,
    service_id: String,
    pac_enabled: bool,
    pac_url: String,
    auto_discovery: bool,
}

struct RuntimeMeta {
    desired: bool,
    busy: bool,
    guard_enabled: bool,
    guard_interval_sec: u32,
    guard_paused: bool,
    auto_enable_on_start: bool,
    bypass: Vec<String>,
    bypass_sync_pending: bool,
    journal: SysProxyJournal,
    journal_corrupt: bool,
    last_os: OsNetworkState,
    last_notice: Option<String>,
    error: Option<String>,
    conflict: Option<SysProxyConflictInfo>,
    pending_pac_confirm: Option<PendingPacConfirmation>,
    ignore_events_until: Option<Instant>,
    core_ready: bool,
    core_managed: bool,
    core_port: Option<u16>,
    seq: u64,
}

pub struct SysProxyManager {
    #[cfg(target_os = "macos")]
    watcher: crash_recovery::Watcher,
    app_data_dir: PathBuf,
    journal_path: PathBuf,
    backend: Arc<dyn SysProxyBackend>,
    op_lock: Mutex<()>,
    meta: RwLock<RuntimeMeta>,
    in_transition: AtomicBool,
    shutting_down: AtomicBool,
    #[cfg(test)]
    persist_fault: AtomicBool,
    pub changed: watch::Sender<u64>,
    guard_wake: Notify,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    os_event_tx: mpsc::UnboundedSender<SysProxyOsEvent>,
    os_event_rx: Mutex<Option<mpsc::UnboundedReceiver<SysProxyOsEvent>>>,
}

impl SysProxyManager {
    pub fn new(app_data_dir: &Path, cfg: &AppSettings) -> Self {
        let backend: Arc<dyn SysProxyBackend> = if is_isolated_runtime() {
            if cfg!(target_os = "macos") || cfg!(test) {
                Arc::new(SimulatedBackend::for_isolated_dir(app_data_dir))
            } else {
                Arc::new(UnsupportedBackend)
            }
        } else {
            #[cfg(target_os = "macos")]
            {
                Arc::new(macos::MacOsBackend)
            }
            #[cfg(not(target_os = "macos"))]
            {
                Arc::new(UnsupportedBackend)
            }
        };
        Self::with_backend(app_data_dir, cfg, backend)
    }

    pub fn with_backend(
        app_data_dir: &Path,
        cfg: &AppSettings,
        backend: Arc<dyn SysProxyBackend>,
    ) -> Self {
        let journal_path = app_data_dir.join("recovery/sysproxy.json");
        let (journal, journal_corrupt) = load_journal(&journal_path);
        let (changed, _) = watch::channel(0);
        let (os_event_tx, os_event_rx) = mpsc::unbounded_channel();
        let bypass = sanitize_bypass_list(&cfg.sysproxy_bypass)
            .unwrap_or_else(|_| default_sysproxy_bypass());
        Self {
            #[cfg(target_os = "macos")]
            watcher: Default::default(),
            app_data_dir: app_data_dir.to_owned(),
            journal_path,
            backend,
            op_lock: Mutex::new(()),
            meta: RwLock::new(RuntimeMeta {
                desired: false,
                busy: false,
                guard_enabled: cfg.sysproxy_guard,
                guard_interval_sec: cfg.sysproxy_guard_interval_sec.clamp(10, 300),
                guard_paused: false,
                auto_enable_on_start: cfg.sysproxy_auto_enable,
                bypass,
                bypass_sync_pending: false,
                journal,
                journal_corrupt,
                last_os: OsNetworkState::default(),
                last_notice: None,
                error: journal_corrupt.then(|| "sysproxy_journal_corrupt".to_string()),
                conflict: None,
                pending_pac_confirm: None,
                ignore_events_until: None,
                core_ready: false,
                core_managed: cfg.source == Source::Managed,
                core_port: None,
                seq: 0,
            }),
            in_transition: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            #[cfg(test)]
            persist_fault: AtomicBool::new(false),
            changed,
            guard_wake: Notify::new(),
            os_event_tx,
            os_event_rx: Mutex::new(Some(os_event_rx)),
        }
    }

    pub fn supported(&self) -> bool {
        self.backend.supported()
    }

    pub fn simulated(&self) -> bool {
        self.backend.simulated()
    }

    pub fn set_transition(&self, active: bool) {
        self.in_transition.store(active, Ordering::SeqCst);
        if !active {
            self.guard_wake.notify_one();
        }
    }

    pub fn sync_core_hint(&self, managed: bool, ready: bool, port: Option<u16>) {
        let mut m = self.meta.write();
        if m.core_managed == managed && m.core_ready == ready && m.core_port == port {
            return;
        }
        m.core_managed = managed;
        m.core_ready = ready;
        m.core_port = port;
        m.seq += 1;
        let seq = m.seq;
        drop(m);
        self.changed.send_replace(seq);
        self.guard_wake.notify_one();
    }

    pub fn sync_preferences(&self, cfg: &AppSettings) {
        let bypass = sanitize_bypass_list(&cfg.sysproxy_bypass)
            .unwrap_or_else(|_| default_sysproxy_bypass());
        let mut m = self.meta.write();
        m.guard_enabled = cfg.sysproxy_guard;
        m.guard_interval_sec = cfg.sysproxy_guard_interval_sec.clamp(10, 300);
        m.auto_enable_on_start = cfg.sysproxy_auto_enable;
        m.bypass = bypass;
        m.seq += 1;
        let seq = m.seq;
        drop(m);
        self.changed.send_replace(seq);
        self.guard_wake.notify_one();
    }

    pub fn has_pending_recovery(&self) -> bool {
        let m = self.meta.read();
        m.journal_corrupt
            || m.journal.records.iter().any(|r| {
                matches!(
                    r.phase,
                    RecordPhase::RestoreFailed
                        | RecordPhase::NeedsConfirmation
                        | RecordPhase::Applying
                        | RecordPhase::Migrating
                        | RecordPhase::Restoring
                )
            })
    }

    pub fn has_unresolved_in_flight(&self) -> bool {
        let m = self.meta.read();
        m.journal
            .records
            .iter()
            .any(|r| r.in_flight_step.is_some() || r.previous_target.is_some())
    }

    /// Reconcile any uncertain `in_flight_step` on an `Active` record (such as an uncertain
    /// bypass write) against fresh OS readback before a port change or migration starts.
    /// Returns `Ok(())` only if no unresolved in-flight operation remains.
    pub async fn reconcile_active_in_flight_before_port_change(&self) -> Result<(), String> {
        if !self.backend.supported() || !self.has_unresolved_in_flight() {
            return Ok(());
        }
        let _op = self.op_lock.lock().await;
        self.reconcile_active_in_flight_locked().await
    }

    async fn reconcile_active_in_flight_locked(&self) -> Result<(), String> {
        let candidates: Vec<ServiceTakeoverRecord> = {
            let m = self.meta.read();
            m.journal
                .records
                .iter()
                .filter(|r| {
                    r.phase == RecordPhase::Active
                        && (r.in_flight_step.is_some() || r.previous_target.is_some())
                })
                .cloned()
                .collect()
        };
        if candidates.is_empty() {
            return Ok(());
        }
        let os = self
            .backend
            .read_state()
            .await
            .map_err(|_| "sysproxy_pending_recovery".to_string())?;
        self.meta.write().last_os = os.clone();

        for mut record in candidates {
            let Some(svc) = os.find_service(&record.service_id) else {
                return Err("sysproxy_pending_recovery".into());
            };
            let step = record.in_flight_step.unwrap_or(ProxyStep::Bypass);
            if svc.snapshot.step_matches_written(step, &record.target) {
                record.in_flight_step = None;
                record.previous_target = None;
                record.updated_at = chrono::Utc::now().timestamp();
                self.upsert_and_persist_record(record)
                    .map_err(|_| "sysproxy_pending_recovery".to_string())?;
                self.meta.write().bypass_sync_pending = false;
            } else if let Some(prev) = record.previous_target.clone() {
                if svc.snapshot.step_matches_written(step, &prev) {
                    record.target.apply_step_from(step, &prev);
                    record.in_flight_step = None;
                    record.previous_target = None;
                    record.updated_at = chrono::Utc::now().timestamp();
                    self.upsert_and_persist_record(record)
                        .map_err(|_| "sysproxy_pending_recovery".to_string())?;
                    if step == ProxyStep::Bypass {
                        self.meta.write().bypass_sync_pending = true;
                    }
                } else {
                    return Err("sysproxy_pending_recovery".into());
                }
            } else {
                return Err("sysproxy_pending_recovery".into());
            }
        }
        Ok(())
    }

    pub fn is_active_on_port(&self, port: u16) -> bool {
        let m = self.meta.read();
        m.journal
            .records
            .iter()
            .any(|r| r.phase == RecordPhase::Active && r.active_port == Some(port))
    }

    pub fn bypass_needs_apply(&self, desired_bypass: &[String]) -> bool {
        let Ok(sanitized) = sanitize_bypass_list(desired_bypass) else {
            return false;
        };
        let m = self.meta.read();
        if m.bypass_sync_pending {
            return true;
        }
        m.journal.records.iter().any(|r| {
            r.phase == RecordPhase::Active
                && r.written_steps.contains(&ProxyStep::Bypass)
                && (normalize_bypass_cmp(&r.target.bypass) != normalize_bypass_cmp(&sanitized)
                    || r.in_flight_step == Some(ProxyStep::Bypass))
        })
    }

    #[cfg(test)]
    pub fn inject_next_persist_fault(&self) {
        self.persist_fault.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn push_test_os_event(&self, ev: SysProxyOsEvent) {
        let _ = self.os_event_tx.send(ev);
    }

    #[cfg(test)]
    pub fn journal_snapshot(&self) -> SysProxyJournal {
        self.meta.read().journal.clone()
    }

    pub fn status(&self) -> SysProxyStatus {
        let m = self.meta.read();
        build_status(&m, self.backend.supported(), self.backend.simulated())
    }

    fn emit_change(&self) {
        let seq = {
            let mut m = self.meta.write();
            m.seq += 1;
            m.seq
        };
        self.changed.send_replace(seq);
        self.guard_wake.notify_one();
    }

    fn persist_journal_locked(&self, journal: &SysProxyJournal) -> Result<(), String> {
        #[cfg(test)]
        if self.persist_fault.swap(false, Ordering::SeqCst) {
            return Err("storage".into());
        }
        if journal.records.is_empty() {
            if self.journal_path.exists() {
                std::fs::remove_file(&self.journal_path).map_err(|_| "storage".to_string())?;
            }
            return Ok(());
        }
        private_dir(&self.app_data_dir.join("recovery"))?;
        let mut to_save = journal.clone();
        to_save.version = 1;
        save(&self.journal_path, &to_save)
    }

    fn note_own_write_window(&self) {
        let mut m = self.meta.write();
        m.ignore_events_until = Some(Instant::now() + Duration::from_millis(600));
    }

    pub async fn refresh_status(&self) -> SysProxyStatus {
        if !self.backend.supported() {
            return self.status();
        }
        let _op = self.op_lock.lock().await;
        match self.backend.read_state().await {
            Ok(os) => {
                {
                    let mut m = self.meta.write();
                    m.last_os = os;
                    reconcile_conflict_locked(&mut m);
                }
                self.emit_change();
            }
            Err(err) => {
                {
                    let mut m = self.meta.write();
                    m.error = Some(err);
                }
                self.emit_change();
            }
        }
        self.status()
    }

    /// Explicitly cancel a pending PAC/AutoDiscovery confirmation prompt without mutating OS settings:
    /// invalidates the confirmation token, clears the PAC prompt, and recomputes any underlying conflict.
    pub async fn cancel_pac_confirmation(&self) -> SysProxyStatus {
        if !self.backend.supported() {
            return self.status();
        }
        let _op = self.op_lock.lock().await;
        let fresh_os = self.backend.read_state().await.ok();
        {
            let mut m = self.meta.write();
            m.pending_pac_confirm = None;
            if m.conflict
                .as_ref()
                .is_some_and(|c| c.kind == "pac_conflict")
            {
                m.conflict = None;
            }
            if m.error.as_deref() == Some("pac_conflict") {
                m.error = None;
            }
            if let Some(os) = fresh_os {
                m.last_os = os;
            }
            reconcile_conflict_locked(&mut m);
        }
        self.emit_change();
        self.status()
    }

    fn validate_target_preconditions(
        &self,
        target_svc: &backend::NetworkServiceInfo,
        provided_token: Option<&str>,
        consume_token: bool,
    ) -> Result<(), String> {
        if target_svc.snapshot.has_authenticated_proxy() {
            let mut m = self.meta.write();
            m.pending_pac_confirm = None;
            m.conflict = Some(SysProxyConflictInfo {
                kind: "authenticated_proxy".into(),
                service_name: target_svc.name.clone(),
                new_service_name: None,
                has_pac: target_svc.snapshot.pac.enabled,
                has_auto_discovery: target_svc.snapshot.auto_discovery,
                changed_fields: vec![],
                failed_steps: vec![],
                confirm_token: None,
            });
            return Err("authenticated_proxy".into());
        }
        if target_svc.snapshot.has_unreadable_pac() {
            let mut m = self.meta.write();
            m.pending_pac_confirm = None;
            m.conflict = Some(SysProxyConflictInfo {
                kind: "unreadable_pac".into(),
                service_name: target_svc.name.clone(),
                new_service_name: None,
                has_pac: true,
                has_auto_discovery: target_svc.snapshot.auto_discovery,
                changed_fields: vec![],
                failed_steps: vec![],
                confirm_token: None,
            });
            return Err("unreadable_pac".into());
        }
        let token_matches_current = {
            let m = self.meta.read();
            match (provided_token, m.pending_pac_confirm.as_ref()) {
                (Some(provided), Some(pending)) => {
                    pending.token == provided
                        && pending.service_id == target_svc.service_id
                        && pending.pac_enabled == target_svc.snapshot.pac.enabled
                        && pending.pac_url == target_svc.snapshot.pac.url
                        && pending.auto_discovery == target_svc.snapshot.auto_discovery
                }
                _ => false,
            }
        };

        if target_svc.snapshot.pac.enabled || target_svc.snapshot.auto_discovery {
            if !token_matches_current {
                let fresh_token = unique_id();
                let mut m = self.meta.write();
                m.pending_pac_confirm = Some(PendingPacConfirmation {
                    token: fresh_token.clone(),
                    service_id: target_svc.service_id.clone(),
                    pac_enabled: target_svc.snapshot.pac.enabled,
                    pac_url: target_svc.snapshot.pac.url.clone(),
                    auto_discovery: target_svc.snapshot.auto_discovery,
                });
                m.conflict = Some(SysProxyConflictInfo {
                    kind: "pac_conflict".into(),
                    service_name: target_svc.name.clone(),
                    new_service_name: None,
                    has_pac: target_svc.snapshot.pac.enabled,
                    has_auto_discovery: target_svc.snapshot.auto_discovery,
                    changed_fields: vec![],
                    failed_steps: vec![],
                    confirm_token: Some(fresh_token),
                });
                return Err("pac_conflict".into());
            }
            if consume_token {
                self.meta.write().pending_pac_confirm = None;
            }
        } else if provided_token.is_some() {
            // A confirmation token was explicitly provided for a previously inspected PAC service,
            // but the currently selected service no longer has PAC/AutoDiscovery (e.g. primary
            // switched from Wi-Fi-with-PAC to Ethernet-without-PAC, or PAC disappeared). Never
            // authorize takeover, mutate an existing service, or take the fast path with a stale token.
            let mut m = self.meta.write();
            m.pending_pac_confirm = None;
            if m.conflict
                .as_ref()
                .is_some_and(|c| c.kind == "pac_conflict")
            {
                m.conflict = None;
            }
            reconcile_conflict_locked(&mut m);
            return Err("stale_confirmation".into());
        } else if consume_token {
            self.meta.write().pending_pac_confirm = None;
        }
        Ok(())
    }

    pub async fn enable(
        &self,
        port: u16,
        bypass: Vec<String>,
        confirm_token: Option<String>,
        core_ready: bool,
    ) -> Result<SysProxyStatus, String> {
        if !self.backend.supported() {
            return Err("unsupported_platform".into());
        }
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("shutting_down".into());
        }
        if !core_ready || port == 0 || (port < 1024 && !crate::core_manager::service::required()) {
            return Err("core_not_ready".into());
        }
        let bypass = sanitize_bypass_list(&bypass)?;
        let _op = self.op_lock.lock().await;
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("shutting_down".into());
        }
        if self.meta.read().journal_corrupt {
            return Err("sysproxy_journal_corrupt".into());
        }
        {
            let mut m = self.meta.write();
            m.busy = true;
            m.error = None;
            m.last_notice = None;
        }
        self.emit_change();

        #[cfg(target_os = "macos")]
        let armed = self.watcher.arm(&self.app_data_dir);
        #[cfg(not(target_os = "macos"))]
        let armed: Result<(), String> = Ok(());
        let res = match armed {
            Ok(()) => self.enable_inner(port, bypass, confirm_token).await,
            Err(e) => Err(e),
        };
        #[cfg(target_os = "macos")]
        if res.is_err() && self.meta.read().journal.records.is_empty() {
            self.watcher.disarm();
        }

        {
            let mut m = self.meta.write();
            m.busy = false;
            if let Err(ref err) = res {
                m.error = Some(err.clone());
            } else {
                m.error = None;
            }
        }
        self.emit_change();
        res.map(|()| self.status())
    }

    async fn enable_inner(
        &self,
        port: u16,
        bypass: Vec<String>,
        confirm_token: Option<String>,
    ) -> Result<(), String> {
        let mut os = self.backend.read_state().await?;
        {
            self.meta.write().last_os = os.clone();
        }

        // Refuse to start a new takeover if any unresolved restore failure or ambiguous state exists.
        {
            let m = self.meta.read();
            if m.journal.records.iter().any(|r| {
                matches!(
                    r.phase,
                    RecordPhase::RestoreFailed
                        | RecordPhase::NeedsConfirmation
                        | RecordPhase::Applying
                        | RecordPhase::Migrating
                        | RecordPhase::Restoring
                )
            }) {
                return Err("sysproxy_pending_recovery".into());
            }
        }

        let target_svc = os
            .select_target_service()
            .cloned()
            .ok_or_else(|| "no_network_service".to_string())?;
        let provided_token = confirm_token.as_deref().filter(|s| !s.is_empty());

        // Validate auth/PAC preconditions and any supplied confirmation token BEFORE mutating
        // or restoring any already-owned service or returning via the same-service fast path.
        self.validate_target_preconditions(&target_svc, provided_token, false)?;

        // Check existing active record(s).
        let mut existing_same = {
            let m = self.meta.read();
            m.journal
                .records
                .iter()
                .find(|r| r.phase == RecordPhase::Active && r.service_id == target_svc.service_id)
                .cloned()
        };
        let existing_other: Vec<String> = {
            let m = self.meta.read();
            m.journal
                .records
                .iter()
                .filter(|r| r.phase == RecordPhase::Active && r.service_id != target_svc.service_id)
                .map(|r| r.service_id.clone())
                .collect()
        };

        // If switching from another service (e.g. Wi-Fi -> Ethernet), restore old service first
        // using its OWN original snapshot so the new service never inherits old restore values.
        let mut reread_needed = false;
        if !existing_other.is_empty() {
            let restore_ok = self
                .restore_specific_services(&existing_other, None)
                .await?;
            if !restore_ok {
                return Err("sysproxy_restore_failed".into());
            }
            reread_needed = true;
        }

        // Reconcile any uncertain in-flight operation on the same active service (e.g. uncertain
        // bypass write) before constructing a replacement takeover record so `previous_target`
        // reflects the confirmed OS target and never loses ownership on compensation.
        if existing_same
            .as_ref()
            .is_some_and(|r| r.in_flight_step.is_some() || r.previous_target.is_some())
        {
            self.reconcile_active_in_flight_locked().await?;
            existing_same = {
                let m = self.meta.read();
                m.journal
                    .records
                    .iter()
                    .find(|r| {
                        r.phase == RecordPhase::Active && r.service_id == target_svc.service_id
                    })
                    .cloned()
            };
            reread_needed = true;
        }

        if reread_needed {
            os = self.backend.read_state().await?;
            self.meta.write().last_os = os.clone();
        }

        let target_svc = os
            .find_service(&target_svc.service_id)
            .cloned()
            .ok_or_else(|| "service_missing".to_string())?;

        // Revalidate after any intervening asynchronous restore/reconciliation and consume token.
        self.validate_target_preconditions(&target_svc, provided_token, true)?;

        // If already active on this exact service, check whether everything already matches
        // AND no external conflict (including newly enabled PAC, AutoDiscovery, or auth proxy) exists.
        if let Some(ref existing) = existing_same {
            let same_port = existing.active_port == Some(port);
            let same_bypass =
                normalize_bypass_cmp(&existing.target.bypass) == normalize_bypass_cmp(&bypass);
            let active_conflict = detect_active_conflict(existing, &os);
            let has_external_pac_or_auth = target_svc.snapshot.has_authenticated_proxy()
                || target_svc.snapshot.has_unreadable_pac()
                || target_svc.snapshot.pac.enabled
                || target_svc.snapshot.auto_discovery;
            let no_uncertain_step =
                existing.in_flight_step.is_none() && existing.previous_target.is_none();
            if same_port
                && same_bypass
                && active_conflict.is_none()
                && !has_external_pac_or_auth
                && no_uncertain_step
            {
                let mut m = self.meta.write();
                m.desired = true;
                m.guard_paused = false;
                m.conflict = None;
                m.pending_pac_confirm = None;
                m.bypass_sync_pending = false;
                return Ok(());
            }
        }

        // Build `original` snapshot:
        // On fresh takeover, snapshot the exact current OS values.
        // On re-takeover over an externally-modified active record on the SAME service,
        // keep Pico's original pre-Pico backup for steps that STILL point to Pico's old target
        // (never overwrite original with Pico's own pointer!), while capturing any externally
        // changed fields as the new restore target.
        let pre_write_os = target_svc.snapshot.clone();
        let original = if let Some(ref prev) = existing_same {
            let mut merged = pre_write_os.clone();
            for step in ProxyStep::ALL_TAKEOVER_ORDER {
                if prev.written_steps.contains(&step)
                    && (pre_write_os.step_matches_written(step, &prev.target)
                        || prev
                            .previous_target
                            .as_ref()
                            .is_some_and(|p| pre_write_os.step_matches_written(step, p)))
                {
                    merged.apply_step_from(step, &prev.original);
                }
            }
            merged
        } else {
            pre_write_os.clone()
        };

        let mut planned_steps = Vec::new();
        if pre_write_os.pac.enabled {
            planned_steps.push(ProxyStep::Pac);
        }
        if pre_write_os.auto_discovery {
            planned_steps.push(ProxyStep::AutoDiscovery);
        }
        planned_steps.push(ProxyStep::Bypass);
        planned_steps.push(ProxyStep::Http);
        planned_steps.push(ProxyStep::Https);
        planned_steps.push(ProxyStep::Socks);

        let mut target = pre_write_os.clone();
        target.http = ProtocolProxy::enabled_local(port);
        target.https = ProtocolProxy::enabled_local(port);
        target.socks = ProtocolProxy::enabled_local(port);
        if pre_write_os.pac.enabled {
            target.pac.enabled = false;
        }
        target.auto_discovery = false;
        target.bypass = bypass;

        // Carry forward ownership of EVERY previously written step that still matches the prior
        // target, even when that step is also in `planned_steps`. If an earlier step fails or
        // Pico crashes before reaching later steps, compensation/startup recovery still knows
        // Pico owns those untouched steps and restores them cleanly to `original`.
        let carried_written: Vec<ProxyStep> = existing_same
            .as_ref()
            .map(|r| {
                r.written_steps
                    .iter()
                    .copied()
                    .filter(|&st| {
                        pre_write_os.step_matches_written(st, &r.target)
                            || r.previous_target
                                .as_ref()
                                .is_some_and(|p| pre_write_os.step_matches_written(st, p))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut record = ServiceTakeoverRecord {
            takeover_id: unique_id(),
            service_id: target_svc.service_id.clone(),
            service_name: target_svc.name.clone(),
            observed_primary_service_id: os.primary_service_id.clone(),
            original: original.clone(),
            target: target.clone(),
            previous_target: existing_same.as_ref().map(|r| r.target.clone()),
            planned_steps: planned_steps.clone(),
            written_steps: carried_written,
            in_flight_step: None,
            active_port: None,
            target_port: port,
            phase: RecordPhase::Applying,
            pending_restore_steps: Vec::new(),
            ambiguous_steps: Vec::new(),
            external_modified_steps: Vec::new(),
            updated_at: chrono::Utc::now().timestamp(),
        };

        // Write-ahead journal BEFORE touching any OS setting!
        self.upsert_and_persist_record(record.clone())?;

        for step in planned_steps {
            // Re-read immediately before each step to ensure service still exists and wasn't modified mid-flight.
            let fresh_os = match self.backend.read_state().await {
                Ok(s) => s,
                Err(err) => {
                    let compensated = self.compensate_failed_apply(record).await;
                    return Err(if compensated {
                        err
                    } else {
                        "sysproxy_restore_failed".into()
                    });
                }
            };
            let Some(fresh_svc) = fresh_os.find_service(&record.service_id) else {
                let err = "service_missing".to_string();
                let compensated = self.compensate_failed_apply(record).await;
                return Err(if compensated {
                    err
                } else {
                    "sysproxy_restore_failed".into()
                });
            };
            record.service_name = fresh_svc.name.clone();

            // Skip step if OS already matches exact target (e.g. re-takeover on same port/bypass).
            if fresh_svc
                .snapshot
                .step_matches_written(step, &record.target)
            {
                if !record.written_steps.contains(&step) {
                    record.written_steps.push(step);
                }
                record.updated_at = chrono::Utc::now().timestamp();
                if let Err(err) = self.upsert_and_persist_record(record.clone()) {
                    let compensated = self.compensate_failed_apply(record).await;
                    return Err(if compensated {
                        err
                    } else {
                        "sysproxy_restore_failed".into()
                    });
                }
                continue;
            }

            // Detect concurrent modification of this step before writing.
            if !fresh_svc.snapshot.step_matches_written(step, &pre_write_os) {
                let err = "concurrent_modification".to_string();
                let compensated = self.compensate_failed_apply(record).await;
                return Err(if compensated {
                    err
                } else {
                    "sysproxy_restore_failed".into()
                });
            }

            // Persist in-flight step BEFORE invoking OS write.
            record.in_flight_step = Some(step);
            record.updated_at = chrono::Utc::now().timestamp();
            if let Err(err) = self.upsert_and_persist_record(record.clone()) {
                record.in_flight_step = None;
                let compensated = self.compensate_failed_apply(record).await;
                return Err(if compensated {
                    err
                } else {
                    "sysproxy_restore_failed".into()
                });
            }

            let write_res = self
                .backend
                .write_step(
                    &record.service_id,
                    &record.service_name,
                    step,
                    &record.target,
                )
                .await;
            self.note_own_write_window();

            // Always read back BEFORE clearing `in_flight_step`: if readback fails or returns
            // an uncertain value, `in_flight_step` MUST stay recorded so compensation/recovery
            // reconciles it rather than silently losing track of a landed OS write.
            let readback_res = self.backend.read_state().await;
            if let Ok(ref s) = readback_res {
                self.meta.write().last_os = s.clone();
            }
            let svc_after = readback_res
                .as_ref()
                .ok()
                .and_then(|s| s.find_service(&record.service_id));
            let landed_as_target = svc_after
                .is_some_and(|svc| svc.snapshot.step_matches_written(step, &record.target));

            if write_res.is_ok() && landed_as_target {
                record.in_flight_step = None;
                if !record.written_steps.contains(&step) {
                    record.written_steps.push(step);
                }
                record.updated_at = chrono::Utc::now().timestamp();
                if let Err(err) = self.upsert_and_persist_record(record.clone()) {
                    let compensated = self.compensate_failed_apply(record).await;
                    return Err(if compensated {
                        err
                    } else {
                        "sysproxy_restore_failed".into()
                    });
                }
            } else {
                if landed_as_target {
                    // The OS mutation landed despite returning an error; record ownership so compensation reverts it.
                    record.in_flight_step = None;
                    if !record.written_steps.contains(&step) {
                        record.written_steps.push(step);
                    }
                } else if svc_after.is_some_and(|svc| {
                    svc.snapshot.step_matches_written(step, &pre_write_os)
                        || svc.snapshot.step_matches_restored(step, &record.original)
                }) {
                    // Readback definitively confirmed the write did not take effect.
                    record.in_flight_step = None;
                } else {
                    // Readback failed, service disappeared, or OS value is ambiguous:
                    // preserve `in_flight_step = Some(step)` for compensation/recovery reconciliation.
                    record.in_flight_step = Some(step);
                }
                record.updated_at = chrono::Utc::now().timestamp();
                let _ = self.upsert_and_persist_record(record.clone());
                let compensated = self.compensate_failed_apply(record).await;
                let err = write_res.err().unwrap_or_else(|| {
                    if readback_res.is_err() {
                        "sysproxy_read_failed".into()
                    } else {
                        "sysproxy_readback_mismatch".into()
                    }
                });
                return Err(if compensated {
                    err
                } else if self
                    .meta
                    .read()
                    .journal
                    .records
                    .iter()
                    .any(|r| r.phase == RecordPhase::NeedsConfirmation)
                {
                    "ambiguous_recovery".into()
                } else {
                    "sysproxy_restore_failed".into()
                });
            }
        }

        // All steps succeeded and verified via readback!
        record.phase = RecordPhase::Active;
        record.active_port = Some(port);
        record.previous_target = None;
        record.in_flight_step = None;
        record.pending_restore_steps.clear();
        record.external_modified_steps.clear();
        record.updated_at = chrono::Utc::now().timestamp();
        if let Err(err) = self.upsert_and_persist_record(record.clone()) {
            record.phase = RecordPhase::Applying;
            record.active_port = None;
            let compensated = self.compensate_failed_apply(record).await;
            return Err(if compensated {
                err
            } else {
                "sysproxy_restore_failed".into()
            });
        }

        if let Ok(final_os) = self.backend.read_state().await {
            let mut m = self.meta.write();
            m.last_os = final_os;
            m.desired = true;
            m.guard_paused = false;
            m.conflict = None;
            m.pending_pac_confirm = None;
            m.bypass_sync_pending = false;
        } else {
            let mut m = self.meta.write();
            m.desired = true;
            m.guard_paused = false;
            m.conflict = None;
            m.pending_pac_confirm = None;
            m.bypass_sync_pending = false;
        }
        Ok(())
    }

    async fn compensate_failed_apply(&self, record: ServiceTakeoverRecord) -> bool {
        let id = record.service_id.clone();
        // Ensure latest in-memory record (including any `in_flight_step` or `written_steps`)
        // is visible to `restore_specific_services` even if journal persist failed transiently.
        {
            let mut m = self.meta.write();
            if let Some(slot) = m
                .journal
                .records
                .iter_mut()
                .find(|r| r.service_id == record.service_id)
            {
                *slot = record;
            } else {
                m.journal.records.push(record);
            }
        }
        self.restore_specific_services(&[id], None)
            .await
            .unwrap_or(false)
    }

    fn upsert_and_persist_record(&self, record: ServiceTakeoverRecord) -> Result<(), String> {
        let next_journal = {
            let mut j = self.meta.read().journal.clone();
            if let Some(slot) = j
                .records
                .iter_mut()
                .find(|r| r.service_id == record.service_id)
            {
                *slot = record;
            } else {
                j.records.push(record);
            }
            j
        };
        self.persist_journal_locked(&next_journal)?;
        self.meta.write().journal = next_journal;
        Ok(())
    }

    /// Restore the specified service records (or all records if `service_ids` is empty).
    /// Only restores steps whose current OS value still matches Pico's written target
    /// (unless `force_restore_ambiguous == Some(true)` for a `NeedsConfirmation` record).
    /// Returns `Ok(true)` if all specified records are cleanly restored & cleared,
    /// `Ok(false)` if any restore step failed or remains unconfirmed.
    async fn restore_specific_services(
        &self,
        service_ids: &[String],
        force_restore_ambiguous: Option<bool>,
    ) -> Result<bool, String> {
        let target_records: Vec<ServiceTakeoverRecord> = {
            let m = self.meta.read();
            m.journal
                .records
                .iter()
                .filter(|r| service_ids.is_empty() || service_ids.contains(&r.service_id))
                .cloned()
                .collect()
        };
        if target_records.is_empty() {
            return Ok(true);
        }

        let mut all_clean = true;
        for mut record in target_records {
            if record.phase == RecordPhase::NeedsConfirmation && force_restore_ambiguous.is_none() {
                all_clean = false;
                continue;
            }

            let mut ambiguous_steps: Vec<ProxyStep> = record.ambiguous_steps.clone();
            if record.phase == RecordPhase::NeedsConfirmation && ambiguous_steps.is_empty() {
                ambiguous_steps = record.pending_restore_steps.clone();
            }

            let force_ambiguous = (record.phase == RecordPhase::NeedsConfirmation
                || !ambiguous_steps.is_empty())
                && force_restore_ambiguous == Some(true);
            let keep_ambiguous = (record.phase == RecordPhase::NeedsConfirmation
                || !ambiguous_steps.is_empty())
                && force_restore_ambiguous == Some(false);

            record.phase = RecordPhase::Restoring;
            record.ambiguous_steps = ambiguous_steps.clone();
            record.updated_at = chrono::Utc::now().timestamp();
            let _ = self.upsert_and_persist_record(record.clone());

            let os = match self.backend.read_state().await {
                Ok(os) => {
                    self.meta.write().last_os = os.clone();
                    os
                }
                Err(_) => {
                    record.phase = RecordPhase::RestoreFailed;
                    let mut pending = record.written_steps.clone();
                    if let Some(step) = record.in_flight_step {
                        if !pending.contains(&step) {
                            pending.push(step);
                        }
                    }
                    record.pending_restore_steps = pending;
                    let _ = self.upsert_and_persist_record(record);
                    all_clean = false;
                    continue;
                }
            };

            let Some(svc) = os.find_service(&record.service_id).cloned() else {
                // Only remove the recovery journal if the service is independently confirmed
                // deleted across all OS network locations; if absent due to a macOS Location
                // switch (or deletion is unconfirmed), preserve the backup for later restoration.
                if os.service_confirmed_deleted(&record.service_id) {
                    self.remove_and_persist_record(&record.service_id)?;
                } else {
                    record.phase = RecordPhase::RestoreFailed;
                    let mut pending = record.written_steps.clone();
                    if let Some(step) = record.in_flight_step {
                        if !pending.contains(&step) {
                            pending.push(step);
                        }
                    }
                    for &step in &ambiguous_steps {
                        if !pending.contains(&step) {
                            pending.push(step);
                        }
                    }
                    record.pending_restore_steps = pending;
                    record.updated_at = chrono::Utc::now().timestamp();
                    let _ = self.upsert_and_persist_record(record);
                    all_clean = false;
                }
                continue;
            };
            record.service_name = svc.name.clone();

            let mut remaining_written = Vec::new();
            let mut failed_steps = Vec::new();
            let mut needs_confirm_steps = Vec::new();
            let mut external_preserved = Vec::new();

            // Reconcile any uncertain `in_flight_step` using the same ownership rules as startup recovery.
            // Any detected ambiguity is persisted atomically with clearing `in_flight_step` so a crash
            // before finalization can never lose the confirmation requirement.
            if let Some(in_flight) = record.in_flight_step.take() {
                let matches_pico = svc.snapshot.step_matches_written(in_flight, &record.target)
                    || record
                        .previous_target
                        .as_ref()
                        .is_some_and(|p| svc.snapshot.step_matches_written(in_flight, p));
                if matches_pico {
                    if !record.written_steps.contains(&in_flight) {
                        record.written_steps.push(in_flight);
                    }
                    ambiguous_steps.retain(|&s| s != in_flight);
                    record.ambiguous_steps.retain(|&s| s != in_flight);
                    let _ = self.upsert_and_persist_record(record.clone());
                } else if svc
                    .snapshot
                    .step_matches_restored(in_flight, &record.original)
                {
                    ambiguous_steps.retain(|&s| s != in_flight);
                    record.ambiguous_steps.retain(|&s| s != in_flight);
                    let _ = self.upsert_and_persist_record(record.clone());
                } else if force_ambiguous {
                    if !ambiguous_steps.contains(&in_flight) {
                        ambiguous_steps.push(in_flight);
                    }
                    if !record.ambiguous_steps.contains(&in_flight) {
                        record.ambiguous_steps.push(in_flight);
                    }
                    let _ = self.upsert_and_persist_record(record.clone());
                } else if keep_ambiguous {
                    external_preserved.push(in_flight);
                    ambiguous_steps.retain(|&s| s != in_flight);
                    record.ambiguous_steps.retain(|&s| s != in_flight);
                    let _ = self.upsert_and_persist_record(record.clone());
                } else {
                    if !needs_confirm_steps.contains(&in_flight) {
                        needs_confirm_steps.push(in_flight);
                    }
                    if !ambiguous_steps.contains(&in_flight) {
                        ambiguous_steps.push(in_flight);
                    }
                    if !record.ambiguous_steps.contains(&in_flight) {
                        record.ambiguous_steps.push(in_flight);
                    }
                    if !record.pending_restore_steps.contains(&in_flight) {
                        record.pending_restore_steps.push(in_flight);
                    }
                    let _ = self.upsert_and_persist_record(record.clone());
                }
            }

            let mut service_deleted_mid_restore = false;

            // Gather candidate steps in reverse takeover order.
            for (idx, step) in ProxyStep::ALL_RESTORE_ORDER.into_iter().enumerate() {
                let is_ambiguous = ambiguous_steps.contains(&step);
                let is_written = record.written_steps.contains(&step);
                if !is_written && !is_ambiguous {
                    continue;
                }
                if is_ambiguous && keep_ambiguous {
                    external_preserved.push(step);
                    continue;
                }

                // Re-read current service snapshot before each restore step.
                let cur_snap = match self.backend.read_state().await {
                    Ok(s) => {
                        self.meta.write().last_os = s.clone();
                        match s.find_service(&record.service_id) {
                            Some(cur) => cur.snapshot.clone(),
                            None => {
                                if s.service_confirmed_deleted(&record.service_id) {
                                    service_deleted_mid_restore = true;
                                } else {
                                    // Service became unavailable mid-restore (e.g. macOS Location switch):
                                    // retain this and every remaining unvisited step in the recovery journal.
                                    for rem in ProxyStep::ALL_RESTORE_ORDER[idx..].iter().copied() {
                                        if record.written_steps.contains(&rem)
                                            || ambiguous_steps.contains(&rem)
                                        {
                                            if !remaining_written.contains(&rem) {
                                                remaining_written.push(rem);
                                            }
                                            if !failed_steps.contains(&rem) {
                                                failed_steps.push(rem);
                                            }
                                        }
                                    }
                                }
                                break;
                            }
                        }
                    }
                    Err(_) => {
                        remaining_written.push(step);
                        failed_steps.push(step);
                        continue;
                    }
                };

                // Already matches original? Done!
                if cur_snap.step_matches_restored(step, &record.original) {
                    continue;
                }

                // Ownership check: ONLY overwrite if current OS value STILL matches Pico's written target
                // (or `previous_target` when recovering a dead mid-migration record, or explicit force on ambiguous).
                let owned_by_pico = cur_snap.step_matches_written(step, &record.target)
                    || record
                        .previous_target
                        .as_ref()
                        .is_some_and(|prev| cur_snap.step_matches_written(step, prev));

                if !owned_by_pico && !(is_ambiguous && force_ambiguous) {
                    if is_ambiguous {
                        // Persisted ambiguous step still holds an unrecognized value and user has
                        // not yet confirmed force-restore or keep-external: retain confirmation gate!
                        if !needs_confirm_steps.contains(&step) {
                            needs_confirm_steps.push(step);
                        }
                    } else {
                        // User or VPN changed this setting after Pico wrote it. Preserve it!
                        external_preserved.push(step);
                    }
                    continue;
                }

                // Execute restore write for this step.
                let write_res = self
                    .backend
                    .write_step(
                        &record.service_id,
                        &record.service_name,
                        step,
                        &record.original,
                    )
                    .await;
                self.note_own_write_window();

                let readback_ok = match self.backend.read_state().await {
                    Ok(after) => {
                        self.meta.write().last_os = after.clone();
                        match after.find_service(&record.service_id) {
                            Some(s) => s.snapshot.step_matches_restored(step, &record.original),
                            None => after.service_confirmed_deleted(&record.service_id),
                        }
                    }
                    Err(_) => false,
                };

                if write_res.is_err() || !readback_ok {
                    if is_written {
                        remaining_written.push(step);
                    }
                    failed_steps.push(step);
                }
            }

            let mut remaining_ambiguous: Vec<ProxyStep> = needs_confirm_steps.clone();
            for &step in &failed_steps {
                if ambiguous_steps.contains(&step) && !remaining_ambiguous.contains(&step) {
                    remaining_ambiguous.push(step);
                }
            }

            if (service_deleted_mid_restore || failed_steps.is_empty())
                && failed_steps.is_empty()
                && needs_confirm_steps.is_empty()
            {
                self.remove_and_persist_record(&record.service_id)?;
            } else if !failed_steps.is_empty() {
                record.written_steps = remaining_written;
                record.pending_restore_steps = failed_steps;
                record.ambiguous_steps = remaining_ambiguous;
                record.external_modified_steps = external_preserved;
                record.phase = RecordPhase::RestoreFailed;
                record.updated_at = chrono::Utc::now().timestamp();
                let _ = self.upsert_and_persist_record(record);
                all_clean = false;
            } else {
                record.written_steps = remaining_written;
                record.pending_restore_steps = needs_confirm_steps.clone();
                record.ambiguous_steps = remaining_ambiguous;
                record.external_modified_steps = external_preserved;
                record.phase = RecordPhase::NeedsConfirmation;
                record.updated_at = chrono::Utc::now().timestamp();
                let _ = self.upsert_and_persist_record(record);
                all_clean = false;
            }
        }

        if let Ok(after_os) = self.backend.read_state().await {
            let mut m = self.meta.write();
            m.last_os = after_os;
            reconcile_conflict_locked(&mut m);
        }
        Ok(all_clean)
    }

    fn remove_and_persist_record(&self, service_id: &str) -> Result<(), String> {
        let next_journal = {
            let mut j = self.meta.read().journal.clone();
            j.records.retain(|r| r.service_id != service_id);
            j
        };
        self.persist_journal_locked(&next_journal)?;
        self.meta.write().journal = next_journal;
        Ok(())
    }

    pub async fn disable(&self, notice: Option<&str>) -> Result<SysProxyStatus, String> {
        if !self.backend.supported() {
            return Ok(self.status());
        }
        let _op = self.op_lock.lock().await;
        {
            let mut m = self.meta.write();
            m.desired = false;
            m.guard_paused = false;
            m.busy = true;
            m.error = None;
            m.conflict = None;
            m.pending_pac_confirm = None;
            m.bypass_sync_pending = false;
        }
        self.emit_change();

        let res = self.restore_specific_services(&[], None).await;
        let ok = matches!(res, Ok(true));
        {
            let mut m = self.meta.write();
            m.busy = false;
            if ok {
                m.error = None;
                m.conflict = None;
                m.last_notice = notice.map(str::to_string);
            } else {
                m.error = Some("sysproxy_restore_failed".into());
                reconcile_conflict_locked(&mut m);
            }
        }
        self.emit_change();
        if ok {
            #[cfg(target_os = "macos")]
            self.watcher.disarm();
            Ok(self.status())
        } else {
            Err("sysproxy_restore_failed".into())
        }
    }

    pub async fn restore_or_repair(
        &self,
        force_restore_ambiguous: Option<bool>,
    ) -> Result<SysProxyStatus, String> {
        if !self.backend.supported() {
            return Ok(self.status());
        }
        let _op = self.op_lock.lock().await;
        {
            let mut m = self.meta.write();
            m.desired = false;
            m.guard_paused = false;
            m.busy = true;
            m.error = None;
        }
        self.emit_change();

        let has_needs_confirm = self
            .meta
            .read()
            .journal
            .records
            .iter()
            .any(|r| r.phase == RecordPhase::NeedsConfirmation);
        if has_needs_confirm && force_restore_ambiguous.is_none() {
            let mut m = self.meta.write();
            m.busy = false;
            m.error = Some("ambiguous_recovery".into());
            reconcile_conflict_locked(&mut m);
            drop(m);
            self.emit_change();
            return Err("ambiguous_recovery".into());
        }

        let res = self
            .restore_specific_services(&[], force_restore_ambiguous)
            .await;
        let ok = matches!(res, Ok(true));
        let err_code = {
            let mut m = self.meta.write();
            m.busy = false;
            if ok {
                m.error = None;
                m.conflict = None;
                m.last_notice = Some("restored".into());
                None
            } else {
                let code = if m
                    .journal
                    .records
                    .iter()
                    .any(|r| r.phase == RecordPhase::NeedsConfirmation)
                {
                    "ambiguous_recovery"
                } else {
                    "sysproxy_restore_failed"
                };
                m.error = Some(code.into());
                reconcile_conflict_locked(&mut m);
                Some(code)
            }
        };
        self.emit_change();
        match err_code {
            None => Ok(self.status()),
            Some(code) => Err(code.into()),
        }
    }

    /// Migrate an actively taken-over service from `old_port` to `new_port` after the new
    /// Mihomo listener has already been verified. Never overwrites `record.original`.
    /// On failure, compensates any already-migrated steps back to `old_port` and returns Err
    /// so `core_manager` rolls Mihomo and `profiles.yaml` back to `old_port`.
    pub async fn migrate_port(&self, old_port: u16, new_port: u16) -> Result<(), String> {
        if !self.backend.supported() || old_port == new_port {
            return Ok(());
        }
        let _op = self.op_lock.lock().await;
        // Reconcile any uncertain in-flight operation (e.g. an unconfirmed bypass write) before
        // overwriting `previous_target`; reject migration if reconciliation cannot be confirmed.
        self.reconcile_active_in_flight_locked().await?;
        let Some(mut record) = self
            .meta
            .read()
            .journal
            .records
            .iter()
            .find(|r| r.phase == RecordPhase::Active && r.active_port == Some(old_port))
            .cloned()
        else {
            return Ok(());
        };

        let os = self.backend.read_state().await?;
        self.meta.write().last_os = os.clone();
        let Some(svc) = os.find_service(&record.service_id).cloned() else {
            return Err("service_missing".into());
        };
        record.service_name = svc.name.clone();

        // Only migrate protocol steps that Pico still owns on old_port (do not clobber VPN/user edits).
        let proto_steps = [ProxyStep::Http, ProxyStep::Https, ProxyStep::Socks];
        let owned_proto_steps: Vec<ProxyStep> = proto_steps
            .into_iter()
            .filter(|&st| {
                record.written_steps.contains(&st)
                    && svc.snapshot.step_matches_written(st, &record.target)
            })
            .collect();

        if owned_proto_steps.is_empty() {
            // All proxy protocols were externally modified; do not overwrite them.
            {
                let mut m = self.meta.write();
                m.guard_paused = true;
                reconcile_conflict_locked(&mut m);
            }
            self.emit_change();
            return Ok(());
        }

        let old_target = record.target.clone();
        let mut new_target = old_target.clone();
        for &st in &owned_proto_steps {
            match st {
                ProxyStep::Http => new_target.http = ProtocolProxy::enabled_local(new_port),
                ProxyStep::Https => new_target.https = ProtocolProxy::enabled_local(new_port),
                ProxyStep::Socks => new_target.socks = ProtocolProxy::enabled_local(new_port),
                _ => {}
            }
        }

        // Write-ahead migration record while preserving `record.original` untouched!
        record.previous_target = Some(old_target.clone());
        record.target = new_target.clone();
        record.target_port = new_port;
        record.phase = RecordPhase::Migrating;
        record.updated_at = chrono::Utc::now().timestamp();
        self.upsert_and_persist_record(record.clone())?;

        let mut migrated = Vec::new();
        let mut uncertain_steps = Vec::new();
        let mut failed_err: Option<String> = None;

        for &step in &owned_proto_steps {
            // Re-read and recheck ownership (including authenticated flag) immediately before each write
            // so a concurrent VPN/user change after an earlier protocol migrated is never overwritten.
            let fresh_os = match self.backend.read_state().await {
                Ok(s) => {
                    self.meta.write().last_os = s.clone();
                    s
                }
                Err(e) => {
                    failed_err = Some(e);
                    break;
                }
            };
            let Some(fresh_svc) = fresh_os.find_service(&record.service_id) else {
                failed_err = Some("service_missing".into());
                break;
            };
            record.service_name = fresh_svc.name.clone();
            if fresh_svc.snapshot.has_authenticated_proxy()
                || !fresh_svc.snapshot.step_matches_written(step, &old_target)
            {
                failed_err = Some("concurrent_modification".into());
                break;
            }

            record.in_flight_step = Some(step);
            record.updated_at = chrono::Utc::now().timestamp();
            if let Err(e) = self.upsert_and_persist_record(record.clone()) {
                record.in_flight_step = None;
                failed_err = Some(e);
                break;
            }
            let write_res = self
                .backend
                .write_step(
                    &record.service_id,
                    &record.service_name,
                    step,
                    &record.target,
                )
                .await;
            self.note_own_write_window();

            let readback_res = self.backend.read_state().await;
            if let Ok(ref s) = readback_res {
                self.meta.write().last_os = s.clone();
            }
            let svc_after = readback_res
                .as_ref()
                .ok()
                .and_then(|s| s.find_service(&record.service_id));
            let landed_new =
                svc_after.is_some_and(|s| s.snapshot.step_matches_written(step, &record.target));

            if write_res.is_ok() && landed_new {
                record.in_flight_step = None;
                migrated.push(step);
            } else {
                if landed_new {
                    record.in_flight_step = None;
                    migrated.push(step);
                } else if svc_after
                    .is_some_and(|s| s.snapshot.step_matches_written(step, &old_target))
                {
                    record.in_flight_step = None;
                } else {
                    record.in_flight_step = Some(step);
                    uncertain_steps.push(step);
                }
                let _ = self.upsert_and_persist_record(record.clone());
                failed_err = Some(
                    write_res
                        .err()
                        .unwrap_or_else(|| "sysproxy_migrate_failed".into()),
                );
                break;
            }
        }

        // Persist the final Active record; if persistence fails after OS writes succeeded,
        // route through the same verified rollback path instead of stranding the journal.
        if failed_err.is_none() {
            let mut active_record = record.clone();
            active_record.phase = RecordPhase::Active;
            active_record.active_port = Some(new_port);
            active_record.previous_target = None;
            active_record.in_flight_step = None;
            active_record.updated_at = chrono::Utc::now().timestamp();
            if let Err(e) = self.upsert_and_persist_record(active_record) {
                failed_err = Some(e);
            }
        }

        if let Some(_err) = failed_err {
            // Verify every compensating write back to `old_target` (old_port) while keeping `original` intact.
            let mut steps_to_revert = migrated;
            for step in uncertain_steps.iter().copied() {
                if !steps_to_revert.contains(&step) {
                    steps_to_revert.push(step);
                }
            }
            let mut rollback_failed_steps = Vec::new();
            let mut rollback_uncertain_step: Option<ProxyStep> = None;

            for &step in steps_to_revert.iter().rev() {
                let fresh_os = match self.backend.read_state().await {
                    Ok(s) => {
                        self.meta.write().last_os = s.clone();
                        s
                    }
                    Err(_) => {
                        rollback_failed_steps.push(step);
                        continue;
                    }
                };
                let Some(fresh_svc) = fresh_os.find_service(&record.service_id).cloned() else {
                    if !fresh_os.service_confirmed_deleted(&record.service_id) {
                        rollback_failed_steps.push(step);
                    }
                    continue;
                };
                record.service_name = fresh_svc.name.clone();

                if fresh_svc.snapshot.step_matches_written(step, &old_target) {
                    continue;
                }
                if fresh_svc
                    .snapshot
                    .step_matches_written(step, &record.target)
                {
                    let rb_write = self
                        .backend
                        .write_step(&record.service_id, &record.service_name, step, &old_target)
                        .await;
                    self.note_own_write_window();
                    let rb_readback_ok = match self.backend.read_state().await {
                        Ok(after) => {
                            self.meta.write().last_os = after.clone();
                            match after.find_service(&record.service_id) {
                                Some(s) => s.snapshot.step_matches_written(step, &old_target),
                                None => after.service_confirmed_deleted(&record.service_id),
                            }
                        }
                        Err(_) => false,
                    };
                    if rb_write.is_err() || !rb_readback_ok {
                        rollback_failed_steps.push(step);
                    }
                } else if uncertain_steps.contains(&step) {
                    // Uncertain in-flight migration step now holds an unrecognized value.
                    rollback_uncertain_step = Some(step);
                }
            }

            if rollback_failed_steps.is_empty() && rollback_uncertain_step.is_none() {
                let mut reverted = record.clone();
                reverted.target = old_target.clone();
                reverted.previous_target = None;
                reverted.target_port = old_port;
                reverted.active_port = Some(old_port);
                reverted.phase = RecordPhase::Active;
                reverted.in_flight_step = None;
                reverted.pending_restore_steps.clear();
                reverted.updated_at = chrono::Utc::now().timestamp();
                if self.upsert_and_persist_record(reverted.clone()).is_err() {
                    // Journal persistence still failing: keep both targets in-memory in RestoreFailed
                    // so we never silently forget either target.
                    record.previous_target = Some(old_target);
                    record.active_port = Some(old_port);
                    record.phase = RecordPhase::RestoreFailed;
                    record.pending_restore_steps = owned_proto_steps;
                    record.updated_at = chrono::Utc::now().timestamp();
                    let mut m = self.meta.write();
                    if let Some(slot) = m
                        .journal
                        .records
                        .iter_mut()
                        .find(|r| r.service_id == record.service_id)
                    {
                        *slot = record;
                    }
                    m.error = Some("sysproxy_migrate_failed".into());
                    reconcile_conflict_locked(&mut m);
                }
            } else {
                // Compensation was incomplete: retain BOTH new `record.target` and `previous_target`
                // (`old_target`) in a pending recovery phase so neither port is ever misclassified as external.
                record.previous_target = Some(old_target);
                record.active_port = Some(old_port);
                record.in_flight_step = rollback_uncertain_step;
                record.ambiguous_steps = rollback_uncertain_step.into_iter().collect();
                if !rollback_failed_steps.is_empty() {
                    if let Some(u) = rollback_uncertain_step {
                        if !rollback_failed_steps.contains(&u) {
                            rollback_failed_steps.push(u);
                        }
                    }
                    record.phase = RecordPhase::RestoreFailed;
                    record.pending_restore_steps = rollback_failed_steps;
                } else {
                    record.phase = RecordPhase::NeedsConfirmation;
                    record.pending_restore_steps = rollback_uncertain_step.into_iter().collect();
                }
                record.updated_at = chrono::Utc::now().timestamp();
                if self.upsert_and_persist_record(record.clone()).is_err() {
                    let mut m = self.meta.write();
                    if let Some(slot) = m
                        .journal
                        .records
                        .iter_mut()
                        .find(|r| r.service_id == record.service_id)
                    {
                        *slot = record;
                    }
                }
            }

            if let Ok(s) = self.backend.read_state().await {
                let mut m = self.meta.write();
                m.last_os = s;
                m.error = Some("sysproxy_migrate_failed".into());
                reconcile_conflict_locked(&mut m);
            } else {
                let mut m = self.meta.write();
                m.error = Some("sysproxy_migrate_failed".into());
                reconcile_conflict_locked(&mut m);
            }
            self.emit_change();
            return Err("sysproxy_migrate_failed".into());
        }

        if let Ok(s) = self.backend.read_state().await {
            let mut m = self.meta.write();
            m.last_os = s;
            m.error = None;
            m.last_notice = Some("port_migrated".into());
            reconcile_conflict_locked(&mut m);
        }
        self.emit_change();
        Ok(())
    }

    /// Apply updated bypass domains to OS if currently taken over and Pico still owns bypass.
    /// Does not touch Mihomo core.
    pub async fn apply_bypass_if_active(
        &self,
        new_bypass: &[String],
    ) -> Result<SysProxyStatus, String> {
        let sanitized = sanitize_bypass_list(new_bypass)?;
        {
            self.meta.write().bypass = sanitized.clone();
        }
        if !self.backend.supported() {
            self.meta.write().bypass_sync_pending = false;
            self.emit_change();
            return Ok(self.status());
        }
        let _op = self.op_lock.lock().await;
        let Some(mut record) = self
            .meta
            .read()
            .journal
            .records
            .iter()
            .find(|r| r.phase == RecordPhase::Active)
            .cloned()
        else {
            self.meta.write().bypass_sync_pending = false;
            self.emit_change();
            return Ok(self.status());
        };
        if !record.written_steps.contains(&ProxyStep::Bypass)
            || (normalize_bypass_cmp(&record.target.bypass) == normalize_bypass_cmp(&sanitized)
                && record.in_flight_step != Some(ProxyStep::Bypass))
        {
            self.meta.write().bypass_sync_pending = false;
            self.emit_change();
            return Ok(self.status());
        }

        let os = match self.backend.read_state().await {
            Ok(os) => os,
            Err(err) => {
                let mut m = self.meta.write();
                m.bypass_sync_pending = true;
                m.error = Some(err.clone());
                drop(m);
                self.emit_change();
                return Err(err);
            }
        };
        self.meta.write().last_os = os.clone();
        let Some(svc) = os.find_service(&record.service_id).cloned() else {
            self.meta.write().bypass_sync_pending = true;
            self.emit_change();
            return Err("service_missing".into());
        };
        // Only update OS bypass if current OS bypass still matches what Pico wrote
        // (either `target` or `previous_target` from an earlier uncertain bypass write).
        let owns_bypass = svc
            .snapshot
            .step_matches_written(ProxyStep::Bypass, &record.target)
            || record
                .previous_target
                .as_ref()
                .is_some_and(|p| svc.snapshot.step_matches_written(ProxyStep::Bypass, p));
        if !owns_bypass {
            self.meta.write().bypass_sync_pending = false;
            self.emit_change();
            return Ok(self.status());
        }

        record.service_name = svc.name.clone();
        // Preserve the last confirmed OS bypass target in `previous_target` until readback
        // proves whether the old or new bypass list landed.
        let old_target = if svc
            .snapshot
            .step_matches_written(ProxyStep::Bypass, &record.target)
        {
            record.target.clone()
        } else {
            record
                .previous_target
                .clone()
                .unwrap_or_else(|| record.target.clone())
        };
        record.previous_target = Some(old_target.clone());
        record.target.bypass = sanitized;
        record.in_flight_step = Some(ProxyStep::Bypass);
        record.updated_at = chrono::Utc::now().timestamp();
        if let Err(err) = self.upsert_and_persist_record(record.clone()) {
            let mut m = self.meta.write();
            m.bypass_sync_pending = true;
            m.error = Some(err.clone());
            drop(m);
            self.emit_change();
            return Err(err);
        }

        let write_res = self
            .backend
            .write_step(
                &record.service_id,
                &record.service_name,
                ProxyStep::Bypass,
                &record.target,
            )
            .await;
        self.note_own_write_window();

        let after_res = self.backend.read_state().await;
        if let Ok(ref s) = after_res {
            self.meta.write().last_os = s.clone();
        }
        let svc_after = after_res
            .as_ref()
            .ok()
            .and_then(|s| s.find_service(&record.service_id));
        let landed_new = svc_after.is_some_and(|s| {
            s.snapshot
                .step_matches_written(ProxyStep::Bypass, &record.target)
        });
        let still_old = svc_after.is_some_and(|s| {
            s.snapshot
                .step_matches_written(ProxyStep::Bypass, &old_target)
        });

        if write_res.is_ok() && landed_new {
            record.previous_target = None;
            record.in_flight_step = None;
            record.updated_at = chrono::Utc::now().timestamp();
            let _ = self.upsert_and_persist_record(record);
            {
                let mut m = self.meta.write();
                m.bypass_sync_pending = false;
                m.error = None;
            }
            self.emit_change();
            return Ok(self.status());
        }

        let err = write_res.err().unwrap_or_else(|| {
            if after_res.is_err() {
                "sysproxy_read_failed".into()
            } else {
                "sysproxy_write_failed".into()
            }
        });

        if landed_new {
            // The new bypass list actually landed despite the error; keep `record.target` updated
            // so future restores still recognize it as Pico-owned.
            record.previous_target = None;
            record.in_flight_step = None;
            record.updated_at = chrono::Utc::now().timestamp();
            let _ = self.upsert_and_persist_record(record);
            let mut m = self.meta.write();
            m.bypass_sync_pending = false;
            m.error = Some(err.clone());
        } else if still_old {
            // Readback confirmed the OS still has `old_target`; revert cleanly and mark pending for retry.
            record.target = old_target;
            record.previous_target = None;
            record.in_flight_step = None;
            record.updated_at = chrono::Utc::now().timestamp();
            let _ = self.upsert_and_persist_record(record);
            let mut m = self.meta.write();
            m.bypass_sync_pending = true;
            m.error = Some(err.clone());
        } else {
            // Readback failed or value is uncertain: retain BOTH `record.target` (new) and
            // `record.previous_target` (old) plus `in_flight_step = Some(Bypass)` so neither
            // value is ever misclassified as external during future restores.
            record.updated_at = chrono::Utc::now().timestamp();
            let _ = self.upsert_and_persist_record(record);
            let mut m = self.meta.write();
            m.bypass_sync_pending = true;
            m.error = Some(err.clone());
        }
        self.emit_change();
        Err(err)
    }

    /// Startup recovery: inspects any persisted `recovery/sysproxy.json` from a prior crash/force-kill.
    /// - If a live previous process owns `recovery/child.json`, preserves OS state and flags conflict
    ///   instead of pulling the rug out from a live forwarding process.
    /// - Otherwise reconciles any `in_flight_step` against OS readback (detecting ambiguous values
    ///   for user confirmation) and restores confirmed Pico-owned steps back to `original`.
    /// - Never grants takeover permission on its own.
    pub async fn recover_on_startup(&self, has_live_owner_process: bool) -> SysProxyStatus {
        if !self.backend.supported() {
            return self.status();
        }
        let _op = self.op_lock.lock().await;
        if let Ok(os) = self.backend.read_state().await {
            self.meta.write().last_os = os;
        }
        if self.meta.read().journal_corrupt {
            self.emit_change();
            return self.status();
        }
        let records = self.meta.read().journal.records.clone();
        if records.is_empty() {
            self.emit_change();
            return self.status();
        }
        if has_live_owner_process {
            {
                let mut m = self.meta.write();
                m.last_notice = Some("owner_orphan_proxy_preserved".into());
                reconcile_conflict_locked(&mut m);
            }
            self.emit_change();
            return self.status();
        }

        let os = match self.backend.read_state().await {
            Ok(os) => {
                self.meta.write().last_os = os.clone();
                os
            }
            Err(err) => {
                let mut m = self.meta.write();
                m.error = Some(err);
                drop(m);
                self.emit_change();
                return self.status();
            }
        };

        // Reconcile any mid-write `in_flight_step` before running normal restore.
        let mut to_restore_ids = Vec::new();
        for mut record in records {
            if let Some(step) = record.in_flight_step.take() {
                if let Some(svc) = os.find_service(&record.service_id) {
                    if svc.snapshot.step_matches_written(step, &record.target) {
                        if !record.written_steps.contains(&step) {
                            record.written_steps.push(step);
                        }
                        let _ = self.upsert_and_persist_record(record.clone());
                        to_restore_ids.push(record.service_id.clone());
                    } else if svc.snapshot.step_matches_restored(step, &record.original)
                        || record
                            .previous_target
                            .as_ref()
                            .is_some_and(|p| svc.snapshot.step_matches_written(step, p))
                    {
                        let _ = self.upsert_and_persist_record(record.clone());
                        to_restore_ids.push(record.service_id.clone());
                    } else {
                        // Ambiguous: OS value is neither `original` nor `target`. Ask user!
                        record.phase = RecordPhase::NeedsConfirmation;
                        if !record.pending_restore_steps.contains(&step) {
                            record.pending_restore_steps.push(step);
                        }
                        if !record.ambiguous_steps.contains(&step) {
                            record.ambiguous_steps.push(step);
                        }
                        record.updated_at = chrono::Utc::now().timestamp();
                        let _ = self.upsert_and_persist_record(record);
                        continue;
                    }
                } else if os.service_confirmed_deleted(&record.service_id) {
                    let _ = self.remove_and_persist_record(&record.service_id);
                    continue;
                } else {
                    // Service is unavailable in the current location (not confirmed deleted):
                    // preserve `in_flight_step` and original backup for later restoration.
                    record.in_flight_step = Some(step);
                    record.phase = RecordPhase::RestoreFailed;
                    let mut pending = record.written_steps.clone();
                    if !pending.contains(&step) {
                        pending.push(step);
                    }
                    record.pending_restore_steps = pending;
                    record.updated_at = chrono::Utc::now().timestamp();
                    let _ = self.upsert_and_persist_record(record);
                    continue;
                }
            } else if record.phase != RecordPhase::NeedsConfirmation {
                to_restore_ids.push(record.service_id.clone());
            }
        }

        let restored_clean = if !to_restore_ids.is_empty() {
            self.restore_specific_services(&to_restore_ids, None)
                .await
                .unwrap_or(false)
        } else {
            false
        };

        {
            let mut m = self.meta.write();
            m.desired = false;
            m.guard_paused = false;
            reconcile_conflict_locked(&mut m);
            if m.journal.records.is_empty() && restored_clean {
                m.last_notice = Some("startup_recovered".into());
                m.error = None;
            } else if !m.journal.records.is_empty() {
                m.error = Some(
                    if m.journal
                        .records
                        .iter()
                        .any(|r| r.phase == RecordPhase::NeedsConfirmation)
                    {
                        "ambiguous_recovery".into()
                    } else {
                        "sysproxy_restore_failed".into()
                    },
                );
            }
        }
        self.emit_change();
        self.status()
    }

    /// Immediate restore when the managed core exits unexpectedly or rollback fails.
    /// Prevents leaving the OS pointed at a dead local port.
    pub async fn handle_core_lost(&self, notice: &str) {
        if !self.backend.supported() {
            return;
        }
        let has_records = !self.meta.read().journal.records.is_empty();
        if !has_records {
            let mut m = self.meta.write();
            m.desired = false;
            m.guard_paused = false;
            drop(m);
            self.emit_change();
            return;
        }
        let _ = self.disable(Some(notice)).await;
    }

    /// Guard check: reads fresh OS state and detects external modifications or network switches.
    /// NEVER forces a reclaim write — pauses Guard and reports differences to user.
    pub async fn audit_guard(
        &self,
        reason: GuardCheckReason,
        core_ready: bool,
        core_port: Option<u16>,
    ) -> Option<SysProxyStatus> {
        if !self.backend.supported()
            || self.shutting_down.load(Ordering::Acquire)
            || self.in_transition.load(Ordering::Acquire)
        {
            return None;
        }
        let _op = self.op_lock.lock().await;
        if self.shutting_down.load(Ordering::Acquire) || self.in_transition.load(Ordering::Acquire)
        {
            return None;
        }
        {
            let m = self.meta.read();
            if m.guard_paused || !m.desired {
                return None;
            }
            if reason == GuardCheckReason::NetworkOrProxyChanged {
                if let Some(until) = m.ignore_events_until {
                    if Instant::now() < until {
                        return None;
                    }
                }
            }
            if !m
                .journal
                .records
                .iter()
                .any(|r| r.phase == RecordPhase::Active)
            {
                return None;
            }
        }

        let active_record = {
            let m = self.meta.read();
            m.journal
                .records
                .iter()
                .find(|r| r.phase == RecordPhase::Active)
                .cloned()
        }?;

        if !core_ready || core_port != active_record.active_port {
            {
                let mut m = self.meta.write();
                m.guard_paused = true;
            }
            self.emit_change();
            return Some(self.status());
        }

        let os = match self.backend.read_state().await {
            Ok(os) => os,
            Err(err) => {
                {
                    let mut m = self.meta.write();
                    m.guard_paused = true;
                    m.error = Some(err);
                }
                self.emit_change();
                return Some(self.status());
            }
        };

        let conflict = detect_active_conflict(&active_record, &os);
        let changed = {
            let mut m = self.meta.write();
            m.last_os = os;
            if let Some(c) = conflict {
                m.guard_paused = true;
                m.conflict = Some(c);
                m.last_notice = match reason {
                    GuardCheckReason::SystemWake => Some("guard_paused_after_wake".into()),
                    GuardCheckReason::NetworkOrProxyChanged => {
                        Some("guard_paused_network_change".into())
                    }
                    GuardCheckReason::Periodic => Some("guard_paused_conflict".into()),
                };
                true
            } else {
                false
            }
        };
        if changed {
            self.emit_change();
            Some(self.status())
        } else {
            None
        }
    }

    /// Block new writes, drain any in-flight Guard check, and restore Pico-owned OS settings.
    /// Returns `Ok(())` if OS no longer points to our instance; `Err("sysproxy_restore_failed")`
    /// if restore failed while OS still points to Pico's port.
    pub async fn begin_shutdown_and_restore(&self) -> Result<(), String> {
        self.shutting_down.store(true, Ordering::SeqCst);
        self.guard_wake.notify_waiters();
        if !self.backend.supported() {
            return Ok(());
        }
        let _op = self.op_lock.lock().await;
        {
            let mut m = self.meta.write();
            m.desired = false;
            m.guard_paused = false;
        }
        if self.meta.read().journal.records.is_empty() {
            #[cfg(target_os = "macos")]
            self.watcher.disarm();
            return Ok(());
        }
        let ok = self
            .restore_specific_services(&[], None)
            .await
            .unwrap_or(false);
        if ok {
            #[cfg(target_os = "macos")]
            self.watcher.disarm();
            self.emit_change();
            return Ok(());
        }
        // Take a fresh shutdown readback so we NEVER decide safety from a pre-write cached snapshot.
        // If fresh readback fails, conservatively assume any unresolved protocol write still points
        // at Pico and keep forwarding alive on voluntary quit.
        let fresh_os = match self.backend.read_state().await {
            Ok(os) => {
                self.meta.write().last_os = os.clone();
                Some(os)
            }
            Err(_) => None,
        };
        let still_pointing = {
            let m = self.meta.read();
            m.journal.records.iter().any(|r| {
                let has_proto_step = [ProxyStep::Http, ProxyStep::Https, ProxyStep::Socks]
                    .iter()
                    .any(|&st| {
                        r.written_steps.contains(&st)
                            || r.pending_restore_steps.contains(&st)
                            || r.ambiguous_steps.contains(&st)
                            || r.in_flight_step == Some(st)
                    });
                let Some(ref os) = fresh_os else {
                    return has_proto_step;
                };
                match os.find_service(&r.service_id) {
                    Some(svc) => [ProxyStep::Http, ProxyStep::Https, ProxyStep::Socks]
                        .iter()
                        .any(|&st| {
                            if r.in_flight_step == Some(st) || r.ambiguous_steps.contains(&st) {
                                // Uncertain protocol write not reconciled against original: unsafe to stop core.
                                !svc.snapshot.step_matches_restored(st, &r.original)
                            } else if r.written_steps.contains(&st)
                                || r.pending_restore_steps.contains(&st)
                            {
                                svc.snapshot.step_matches_written(st, &r.target)
                                    || r.previous_target
                                        .as_ref()
                                        .is_some_and(|p| svc.snapshot.step_matches_written(st, p))
                            } else {
                                false
                            }
                        }),
                    None => false,
                }
            })
        };
        {
            let mut m = self.meta.write();
            m.error = Some("sysproxy_restore_failed".into());
            reconcile_conflict_locked(&mut m);
        }
        self.emit_change();
        if still_pointing {
            Err("sysproxy_restore_failed".into())
        } else {
            Ok(())
        }
    }

    pub fn cancel_shutdown(&self) {
        self.shutting_down.store(false, Ordering::SeqCst);
        self.guard_wake.notify_one();
    }

    /// Background Guard & OS event loop. Sleeps indefinitely with zero timers when Guard is off,
    /// paused, or system proxy is not active.
    pub async fn run_guard_loop(self: Arc<Self>, state: Arc<AppState>) {
        let mut rx = match self.os_event_rx.lock().await.take() {
            Some(rx) => rx,
            None => return,
        };
        #[cfg(target_os = "macos")]
        let observer_started = if !self.simulated() && self.supported() {
            macos::start_os_observer(self.os_event_tx.clone())
        } else {
            false
        };

        let mut shutdown = state.shutdown_tx.subscribe();
        loop {
            // Only terminate the Guard task and macOS observer once the app commits to
            // actual shutdown via `shutdown_tx`. During tentative shutdown (`shutting_down`),
            // pause the Guard in idle mode so `cancel_shutdown()` resumes it cleanly.
            if *shutdown.borrow() {
                break;
            }
            let (guard_active, interval_sec) = {
                let m = self.meta.read();
                let has_active = m
                    .journal
                    .records
                    .iter()
                    .any(|r| r.phase == RecordPhase::Active);
                (
                    self.backend.supported()
                        && m.desired
                        && m.guard_enabled
                        && !m.guard_paused
                        && has_active
                        && !self.in_transition.load(Ordering::Acquire)
                        && !self.shutting_down.load(Ordering::Acquire),
                    m.guard_interval_sec.clamp(10, 300),
                )
            };

            if !guard_active {
                // Idle: zero periodic wakeups! Still drain OS events so channel stays bounded.
                tokio::select! {
                    _ = self.guard_wake.notified() => {}
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            break;
                        }
                    }
                    ev = rx.recv() => {
                        let Some(first_ev) = ev else {
                            break;
                        };
                        let mut saw_wake = first_ev == SysProxyOsEvent::SystemWake;
                        let has_active_now = self
                            .meta
                            .read()
                            .journal
                            .records
                            .iter()
                            .any(|r| r.phase == RecordPhase::Active);
                        if !has_active_now {
                            while rx.try_recv().is_ok() {}
                            continue;
                        }
                        if !saw_wake {
                            // Coalesce bursty configd events from macOS during multi-step changes.
                            tokio::select! {
                                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                                _ = shutdown.changed() => {
                                    if *shutdown.borrow() {
                                        break;
                                    }
                                }
                            }
                            while let Ok(next_ev) = rx.try_recv() {
                                if next_ev == SysProxyOsEvent::SystemWake {
                                    saw_wake = true;
                                }
                            }
                        }
                        // Even if Guard is off, if system proxy is currently Active, refresh OS readback
                        // passively on wake/network event so tray & UI stay accurate without writing.
                        let (has_active, within_own_write) = {
                            let m = self.meta.read();
                            let has_active = m
                                .journal
                                .records
                                .iter()
                                .any(|r| r.phase == RecordPhase::Active);
                            let within_own_write = m
                                .ignore_events_until
                                .is_some_and(|until| Instant::now() < until);
                            (has_active, within_own_write)
                        };
                        if has_active
                            && (saw_wake || !within_own_write)
                            && !self.in_transition.load(Ordering::Acquire)
                            && !self.shutting_down.load(Ordering::Acquire)
                        {
                            let _ = self.refresh_status().await;
                        }
                    }
                }
                continue;
            }

            let sleep = tokio::time::sleep(Duration::from_secs(u64::from(interval_sec)));
            tokio::pin!(sleep);
            let reason = tokio::select! {
                _ = &mut sleep => Some(GuardCheckReason::Periodic),
                ev = rx.recv() => match ev {
                    Some(SysProxyOsEvent::SystemWake) => Some(GuardCheckReason::SystemWake),
                    Some(SysProxyOsEvent::NetworkOrProxyChanged) => Some(GuardCheckReason::NetworkOrProxyChanged),
                    None => break,
                },
                _ = self.guard_wake.notified() => None,
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                    None
                }
            };

            if let Some(reason) = reason {
                if reason == GuardCheckReason::NetworkOrProxyChanged {
                    // Coalesce bursty configd events from macOS during multi-step changes.
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    while rx.try_recv().is_ok() {}
                }
                let core_status = state.core.status();
                let core_ready = core_status.source == Source::Managed
                    && core_status.instance.is_some()
                    && !core_status.busy;
                let _ = self.audit_guard(reason, core_ready, core_status.port).await;
            }
        }

        #[cfg(target_os = "macos")]
        if observer_started {
            macos::stop_os_observer();
        }
    }
}

fn load_journal(path: &Path) -> (SysProxyJournal, bool) {
    if !path.exists() && !path.is_symlink() {
        return (SysProxyJournal::default(), false);
    }
    if check(path, false).is_err() {
        return (SysProxyJournal::default(), true);
    }
    match std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<SysProxyJournal>(&b).ok())
    {
        Some(j) if j.version <= 1 => (j, false),
        _ => (SysProxyJournal::default(), true),
    }
}

fn detect_active_conflict(
    record: &ServiceTakeoverRecord,
    os: &OsNetworkState,
) -> Option<SysProxyConflictInfo> {
    // 1. Did the primary network service switch (e.g. Wi-Fi -> Ethernet or VPN became primary)?
    let primary_changed = match (
        record.observed_primary_service_id.as_deref(),
        os.primary_service_id.as_deref(),
    ) {
        (Some(prev), Some(curr)) => prev != curr,
        (None, Some(curr)) => curr != record.service_id,
        _ => false,
    };
    if primary_changed {
        let new_name = os
            .primary_service_id
            .as_deref()
            .and_then(|id| os.find_service(id))
            .map(|s| s.name.clone())
            .or_else(|| os.primary_interface.clone());
        return Some(SysProxyConflictInfo {
            kind: "network_changed".into(),
            service_name: record.service_name.clone(),
            new_service_name: new_name,
            has_pac: false,
            has_auto_discovery: false,
            changed_fields: vec!["network_service".into()],
            failed_steps: vec![],
            confirm_token: None,
        });
    }

    // 2. Did the taken-over service disappear or become disabled?
    let Some(svc) = os.find_service(&record.service_id) else {
        return Some(SysProxyConflictInfo {
            kind: "network_changed".into(),
            service_name: record.service_name.clone(),
            new_service_name: None,
            has_pac: false,
            has_auto_discovery: false,
            changed_fields: vec!["service_removed".into()],
            failed_steps: vec![],
            confirm_token: None,
        });
    };
    if !svc.enabled {
        return Some(SysProxyConflictInfo {
            kind: "network_changed".into(),
            service_name: svc.name.clone(),
            new_service_name: os.select_target_service().map(|s| s.name.clone()),
            has_pac: false,
            has_auto_discovery: false,
            changed_fields: vec!["service_disabled".into()],
            failed_steps: vec![],
            confirm_token: None,
        });
    }

    // 3. Did any Pico-owned step diverge from `record.target` (external user or VPN modification)?
    let mut changed_fields = Vec::new();
    for &step in &record.written_steps {
        if !svc.snapshot.step_matches_written(step, &record.target) {
            changed_fields.push(step.as_str().to_string());
        }
    }
    // Also detect if an external actor newly enabled PAC or AutoDiscovery even if Pico hadn't touched them!
    if !record.written_steps.contains(&ProxyStep::Pac) && svc.snapshot.pac.enabled {
        changed_fields.push("pac".into());
    }
    if !record.written_steps.contains(&ProxyStep::AutoDiscovery) && svc.snapshot.auto_discovery {
        changed_fields.push("auto_discovery".into());
    }

    if !changed_fields.is_empty() {
        return Some(SysProxyConflictInfo {
            kind: "external_modified".into(),
            service_name: svc.name.clone(),
            new_service_name: None,
            has_pac: svc.snapshot.pac.enabled,
            has_auto_discovery: svc.snapshot.auto_discovery,
            changed_fields,
            failed_steps: vec![],
            confirm_token: None,
        });
    }

    None
}

fn reconcile_conflict_locked(m: &mut RuntimeMeta) {
    if m.journal_corrupt {
        return;
    }
    if let Some(repair) = m.journal.records.iter().find(|r| {
        matches!(
            r.phase,
            RecordPhase::RestoreFailed | RecordPhase::NeedsConfirmation
        )
    }) {
        let kind = if repair.phase == RecordPhase::NeedsConfirmation {
            "ambiguous_recovery"
        } else {
            "restore_failed"
        };
        m.conflict = Some(SysProxyConflictInfo {
            kind: kind.into(),
            service_name: repair.service_name.clone(),
            new_service_name: None,
            has_pac: false,
            has_auto_discovery: false,
            changed_fields: vec![],
            failed_steps: repair
                .pending_restore_steps
                .iter()
                .map(|s| s.as_str().to_string())
                .collect(),
            confirm_token: None,
        });
        return;
    }
    if let Some(active) = m
        .journal
        .records
        .iter()
        .find(|r| r.phase == RecordPhase::Active)
    {
        if !m.last_os.services.is_empty() {
            // Preserve an active PAC confirmation prompt across `refresh_status()` while the
            // bound service and PAC/AutoDiscovery state still match; otherwise invalidate it.
            if m.conflict
                .as_ref()
                .is_some_and(|c| c.kind == "pac_conflict")
            {
                let still_valid = m.pending_pac_confirm.as_ref().is_some_and(|pending| {
                    m.last_os.select_target_service().is_some_and(|svc| {
                        svc.service_id == pending.service_id
                            && svc.snapshot.pac.enabled == pending.pac_enabled
                            && svc.snapshot.pac.url == pending.pac_url
                            && svc.snapshot.auto_discovery == pending.auto_discovery
                    })
                });
                if still_valid {
                    return;
                }
                m.pending_pac_confirm = None;
            }
            if let Some(c) = detect_active_conflict(active, &m.last_os) {
                m.guard_paused = true;
                m.conflict = Some(c);
            } else if matches!(
                m.conflict.as_ref().map(|c| c.kind.as_str()),
                Some("external_modified" | "network_changed" | "pac_conflict")
            ) {
                m.conflict = None;
            }
        }
    } else if m
        .conflict
        .as_ref()
        .is_some_and(|c| c.kind == "pac_conflict")
        && !m.last_os.services.is_empty()
    {
        let still_valid = m.pending_pac_confirm.as_ref().is_some_and(|pending| {
            m.last_os.select_target_service().is_some_and(|svc| {
                svc.service_id == pending.service_id
                    && svc.snapshot.pac.enabled == pending.pac_enabled
                    && svc.snapshot.pac.url == pending.pac_url
                    && svc.snapshot.auto_discovery == pending.auto_discovery
            })
        });
        if !still_valid {
            m.pending_pac_confirm = None;
            m.conflict = None;
        }
    }
}

fn build_status(m: &RuntimeMeta, supported: bool, simulated: bool) -> SysProxyStatus {
    if !supported {
        return SysProxyStatus {
            seq: m.seq,
            supported: false,
            simulated: false,
            desired: false,
            state: SysProxyDisplayState::Unsupported,
            can_enable: false,
            core_port: m.core_port,
            active_port: None,
            service_name: None,
            os_http_enabled: false,
            os_https_enabled: false,
            os_socks_enabled: false,
            os_pac_enabled: false,
            os_auto_discovery: false,
            os_matches_pico: false,
            guard_enabled: m.guard_enabled,
            guard_interval_sec: m.guard_interval_sec,
            guard_paused: false,
            auto_enable_on_start: m.auto_enable_on_start,
            bypass: m.bypass.clone(),
            has_pending_recovery: false,
            last_notice: m.last_notice.clone(),
            error: m.error.clone(),
            conflict: None,
        };
    }

    let pending_recovery = m.journal_corrupt
        || m.journal.records.iter().any(|r| {
            matches!(
                r.phase,
                RecordPhase::RestoreFailed
                    | RecordPhase::NeedsConfirmation
                    | RecordPhase::Applying
                    | RecordPhase::Migrating
                    | RecordPhase::Restoring
            )
        });

    let active_rec = m
        .journal
        .records
        .iter()
        .find(|r| r.phase == RecordPhase::Active);

    let inspect_svc = active_rec
        .and_then(|r| m.last_os.find_service(&r.service_id))
        .or_else(|| m.last_os.select_target_service());

    let (os_http, os_https, os_socks, os_pac, os_auto_disc, svc_name) = match inspect_svc {
        Some(svc) => (
            svc.snapshot.http.enabled,
            svc.snapshot.https.enabled,
            svc.snapshot.socks.enabled,
            svc.snapshot.pac.enabled,
            svc.snapshot.auto_discovery,
            Some(svc.name.clone()),
        ),
        None => (
            false,
            false,
            false,
            false,
            false,
            active_rec.map(|r| r.service_name.clone()),
        ),
    };

    let active_conflict = active_rec.and_then(|r| {
        if m.last_os.services.is_empty() {
            None
        } else {
            detect_active_conflict(r, &m.last_os)
        }
    });
    let os_matches_pico =
        active_rec.is_some() && !m.last_os.services.is_empty() && active_conflict.is_none();

    let state = if m.busy {
        SysProxyDisplayState::Busy
    } else if pending_recovery {
        SysProxyDisplayState::NeedsRepair
    } else if active_rec.is_some() {
        if active_conflict.is_some() {
            SysProxyDisplayState::ExternalModified
        } else if os_matches_pico {
            SysProxyDisplayState::Active
        } else {
            SysProxyDisplayState::Off
        }
    } else {
        SysProxyDisplayState::Off
    };

    let can_enable = supported
        && !m.busy
        && !pending_recovery
        && m.core_managed
        && m.core_ready
        && m.core_port.is_some();

    SysProxyStatus {
        seq: m.seq,
        supported,
        simulated,
        desired: m.desired,
        state,
        can_enable,
        core_port: m.core_port,
        active_port: active_rec.and_then(|r| r.active_port),
        service_name: svc_name,
        os_http_enabled: os_http,
        os_https_enabled: os_https,
        os_socks_enabled: os_socks,
        os_pac_enabled: os_pac,
        os_auto_discovery: os_auto_disc,
        os_matches_pico,
        guard_enabled: m.guard_enabled,
        guard_interval_sec: m.guard_interval_sec,
        guard_paused: m.guard_paused,
        auto_enable_on_start: m.auto_enable_on_start,
        bypass: m.bypass.clone(),
        has_pending_recovery: pending_recovery,
        last_notice: m.last_notice.clone(),
        error: m.error.clone(),
        conflict: m.conflict.clone().or(active_conflict),
    }
}
