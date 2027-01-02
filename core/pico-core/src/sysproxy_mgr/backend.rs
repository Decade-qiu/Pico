use crate::core_manager::storage::{atomic, check, private_dir};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
#[cfg(any(target_os = "macos", test))]
use std::sync::atomic::{AtomicU64, Ordering};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Counts real OS proxy writes performed by the live platform adapter.
/// In isolated dev / test runs this MUST remain strictly zero.
#[cfg(any(target_os = "macos", test))]
pub static REAL_OS_WRITE_COUNT: AtomicU64 = AtomicU64::new(0);

#[cfg(any(target_os = "macos", test))]
pub fn real_os_write_count() -> u64 {
    REAL_OS_WRITE_COUNT.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProxyStep {
    Pac,
    AutoDiscovery,
    Bypass,
    Http,
    Https,
    Socks,
}

impl ProxyStep {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pac => "pac",
            Self::AutoDiscovery => "auto_discovery",
            Self::Bypass => "bypass",
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks => "socks",
        }
    }

    pub const ALL_TAKEOVER_ORDER: [ProxyStep; 6] = [
        ProxyStep::Pac,
        ProxyStep::AutoDiscovery,
        ProxyStep::Bypass,
        ProxyStep::Http,
        ProxyStep::Https,
        ProxyStep::Socks,
    ];

    pub const ALL_RESTORE_ORDER: [ProxyStep; 6] = [
        ProxyStep::Socks,
        ProxyStep::Https,
        ProxyStep::Http,
        ProxyStep::Bypass,
        ProxyStep::AutoDiscovery,
        ProxyStep::Pac,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolProxy {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub authenticated: bool,
}

impl ProtocolProxy {
    pub fn enabled_local(port: u16) -> Self {
        Self {
            enabled: true,
            host: "127.0.0.1".into(),
            port,
            authenticated: false,
        }
    }

    /// Compare protocol state as a unit (enabled + host + port + authenticated).
    /// When disabled and original host was empty / port 0, disabled-only OS state
    /// also counts as restored because macOS `networksetup -set*proxystate off`
    /// disables the protocol without clearing the previous server field.
    pub fn matches_written(&self, expected: &Self) -> bool {
        self.enabled == expected.enabled
            && self.host.eq_ignore_ascii_case(&expected.host)
            && self.port == expected.port
            && self.authenticated == expected.authenticated
    }

    pub fn matches_restored(&self, original: &Self) -> bool {
        if original.enabled {
            self.matches_written(original)
        } else if !original.host.is_empty() || original.port > 0 {
            !self.enabled
                && self.host.eq_ignore_ascii_case(&original.host)
                && self.port == original.port
                && self.authenticated == original.authenticated
        } else {
            !self.enabled && !self.authenticated
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PacConfig {
    pub enabled: bool,
    pub url: String,
}

impl PacConfig {
    pub fn matches_written(&self, expected: &Self) -> bool {
        self.enabled == expected.enabled && self.url == expected.url
    }

    pub fn matches_restored(&self, original: &Self) -> bool {
        if original.enabled || !original.url.is_empty() {
            self.enabled == original.enabled && self.url == original.url
        } else {
            !self.enabled
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceProxySnapshot {
    pub http: ProtocolProxy,
    pub https: ProtocolProxy,
    pub socks: ProtocolProxy,
    pub pac: PacConfig,
    pub auto_discovery: bool,
    pub bypass: Vec<String>,
    #[serde(default)]
    pub exclude_simple_hostnames: bool,
}

impl ServiceProxySnapshot {
    pub fn has_authenticated_proxy(&self) -> bool {
        self.http.authenticated || self.https.authenticated || self.socks.authenticated
    }

    pub fn has_unreadable_pac(&self) -> bool {
        self.pac.enabled && self.pac.url.trim().is_empty()
    }

    pub fn step_matches_written(&self, step: ProxyStep, written: &Self) -> bool {
        match step {
            ProxyStep::Http => self.http.matches_written(&written.http),
            ProxyStep::Https => self.https.matches_written(&written.https),
            ProxyStep::Socks => self.socks.matches_written(&written.socks),
            ProxyStep::Pac => self.pac.matches_written(&written.pac),
            ProxyStep::AutoDiscovery => self.auto_discovery == written.auto_discovery,
            ProxyStep::Bypass => {
                normalize_bypass_cmp(&self.bypass) == normalize_bypass_cmp(&written.bypass)
            }
        }
    }

    pub fn step_matches_restored(&self, step: ProxyStep, original: &Self) -> bool {
        match step {
            ProxyStep::Http => self.http.matches_restored(&original.http),
            ProxyStep::Https => self.https.matches_restored(&original.https),
            ProxyStep::Socks => self.socks.matches_restored(&original.socks),
            ProxyStep::Pac => self.pac.matches_restored(&original.pac),
            ProxyStep::AutoDiscovery => self.auto_discovery == original.auto_discovery,
            ProxyStep::Bypass => {
                normalize_bypass_cmp(&self.bypass) == normalize_bypass_cmp(&original.bypass)
            }
        }
    }

    pub fn apply_step_from(&mut self, step: ProxyStep, source: &Self) {
        match step {
            ProxyStep::Http => {
                if source.http.enabled || !source.http.host.is_empty() || source.http.port > 0 {
                    self.http = source.http.clone();
                } else {
                    self.http.enabled = false;
                }
            }
            ProxyStep::Https => {
                if source.https.enabled || !source.https.host.is_empty() || source.https.port > 0 {
                    self.https = source.https.clone();
                } else {
                    self.https.enabled = false;
                }
            }
            ProxyStep::Socks => {
                if source.socks.enabled || !source.socks.host.is_empty() || source.socks.port > 0 {
                    self.socks = source.socks.clone();
                } else {
                    self.socks.enabled = false;
                }
            }
            ProxyStep::Pac => {
                if source.pac.enabled || !source.pac.url.is_empty() {
                    self.pac = source.pac.clone();
                } else {
                    self.pac.enabled = false;
                }
            }
            ProxyStep::AutoDiscovery => self.auto_discovery = source.auto_discovery,
            ProxyStep::Bypass => self.bypass = source.bypass.clone(),
        }
    }
}

pub fn normalize_bypass_cmp(list: &[String]) -> Vec<String> {
    list.iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkServiceInfo {
    pub service_id: String,
    pub name: String,
    #[serde(default)]
    pub bsd_device: Option<String>,
    #[serde(default)]
    pub interface_type: Option<String>,
    pub enabled: bool,
    pub is_primary: bool,
    #[serde(default)]
    pub has_active_ip: bool,
    #[serde(default)]
    pub is_vpn: bool,
    #[serde(default)]
    pub service_order: usize,
    pub snapshot: ServiceProxySnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct OsNetworkState {
    #[serde(default)]
    pub primary_service_id: Option<String>,
    #[serde(default)]
    pub primary_interface: Option<String>,
    #[serde(default)]
    pub services: Vec<NetworkServiceInfo>,
    /// All known service UUIDs across all OS network locations (e.g. `SCNetworkServiceCopyAll`).
    /// Used to distinguish a service temporarily absent after a location switch from a truly deleted service.
    #[serde(default)]
    pub all_service_ids: Option<Vec<String>>,
}

impl OsNetworkState {
    pub fn find_service(&self, service_id: &str) -> Option<&NetworkServiceInfo> {
        self.services.iter().find(|s| s.service_id == service_id)
    }

    pub fn find_service_mut(&mut self, service_id: &str) -> Option<&mut NetworkServiceInfo> {
        self.services
            .iter_mut()
            .find(|s| s.service_id == service_id)
    }

    /// Returns `true` only when `service_id` is absent from the active location AND
    /// independently confirmed absent across all OS network locations.
    pub fn service_confirmed_deleted(&self, service_id: &str) -> bool {
        if self.find_service(service_id).is_some() {
            return false;
        }
        match self.all_service_ids.as_ref() {
            Some(all) => !all.iter().any(|id| id == service_id),
            None => false,
        }
    }

    /// Choose the active target network service for takeover:
    /// 1. Primary enabled non-VPN service.
    /// 2. First enabled non-VPN service with an active IP.
    /// 3. First enabled non-VPN service by service order.
    pub fn select_target_service(&self) -> Option<&NetworkServiceInfo> {
        let eligible = |s: &&NetworkServiceInfo| s.enabled && !s.is_vpn;
        if let Some(primary) = self
            .primary_service_id
            .as_deref()
            .and_then(|id| self.find_service(id))
            .filter(|s| s.enabled && !s.is_vpn)
        {
            return Some(primary);
        }
        if let Some(active_ip) = self
            .services
            .iter()
            .filter(eligible)
            .filter(|s| s.has_active_ip)
            .min_by_key(|s| s.service_order)
        {
            return Some(active_ip);
        }
        self.services
            .iter()
            .filter(eligible)
            .min_by_key(|s| s.service_order)
    }
}

pub trait SysProxyBackend: Send + Sync {
    fn supported(&self) -> bool;
    fn simulated(&self) -> bool;
    fn read_state(&self) -> BoxFuture<'_, Result<OsNetworkState, String>>;
    fn write_step<'a>(
        &'a self,
        service_id: &'a str,
        service_name: &'a str,
        step: ProxyStep,
        target: &'a ServiceProxySnapshot,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// Strictly simulated-only fault injection hook for automated isolated tests.
    fn inject_simulated_fault(&self, _fault: FaultInjection) -> bool {
        false
    }

    /// Strictly simulated-only PAC toggle hook for automated isolated tests.
    fn set_simulated_pac(&self, _enabled: bool, _url: String) -> bool {
        false
    }
}

/// Platform backend used on OSes that have not yet passed real takeover verification
/// (Windows / Linux in Phase 1B). Never performs any writes.
pub struct UnsupportedBackend;

impl SysProxyBackend for UnsupportedBackend {
    fn supported(&self) -> bool {
        false
    }

    fn simulated(&self) -> bool {
        false
    }

    fn read_state(&self) -> BoxFuture<'_, Result<OsNetworkState, String>> {
        Box::pin(async { Ok(OsNetworkState::default()) })
    }

    fn write_step<'a>(
        &'a self,
        _service_id: &'a str,
        _service_name: &'a str,
        _step: ProxyStep,
        _target: &'a ServiceProxySnapshot,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Err("unsupported_platform".into()) })
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjection {
    pub step: Option<ProxyStep>,
    /// If true, the simulated OS state IS mutated before returning the error,
    /// simulating a write that succeeded on the OS right before a timeout/crash.
    pub mutate_before_error: bool,
    pub error: String,
}

#[cfg(test)]
pub struct SimAfterWrite<'a> {
    pub state: &'a mut OsNetworkState,
    pub faults: &'a mut VecDeque<FaultInjection>,
    pub read_faults: &'a mut VecDeque<String>,
}

#[cfg(test)]
type SimHook = Box<dyn FnOnce(SimAfterWrite<'_>) + Send>;

struct SimInner {
    state: OsNetworkState,
    persist_path: Option<PathBuf>,
    write_count: u64,
    #[cfg(test)]
    read_count: u64,
    faults: VecDeque<FaultInjection>,
    #[cfg(test)]
    read_faults: VecDeque<String>,
    #[cfg(test)]
    after_write_hooks: VecDeque<(Option<ProxyStep>, SimHook)>,
}

/// Deterministic simulated OS backend used in isolated dev (`debug_assertions` or `PICO_DATA_DIR`)
/// and automated tests. Zero real OS writes are ever performed.
pub struct SimulatedBackend {
    inner: Mutex<SimInner>,
}

impl SimulatedBackend {
    pub fn default_os_state() -> OsNetworkState {
        OsNetworkState {
            primary_service_id: Some("sim-wifi-001".into()),
            primary_interface: Some("en0".into()),
            all_service_ids: Some(vec!["sim-wifi-001".into(), "sim-eth-002".into()]),
            services: vec![
                NetworkServiceInfo {
                    service_id: "sim-wifi-001".into(),
                    name: "Wi-Fi".into(),
                    bsd_device: Some("en0".into()),
                    interface_type: Some("IEEE80211".into()),
                    enabled: true,
                    is_primary: true,
                    has_active_ip: true,
                    is_vpn: false,
                    service_order: 0,
                    snapshot: ServiceProxySnapshot {
                        bypass: vec!["*.local".into(), "169.254/16".into()],
                        ..Default::default()
                    },
                },
                NetworkServiceInfo {
                    service_id: "sim-eth-002".into(),
                    name: "USB Ethernet".into(),
                    bsd_device: Some("en5".into()),
                    interface_type: Some("Ethernet".into()),
                    enabled: true,
                    is_primary: false,
                    has_active_ip: false,
                    is_vpn: false,
                    service_order: 1,
                    snapshot: ServiceProxySnapshot {
                        bypass: vec!["*.local".into(), "169.254/16".into()],
                        ..Default::default()
                    },
                },
            ],
        }
    }

    pub fn for_isolated_dir(app_data_dir: &Path) -> Self {
        let persist_path = app_data_dir.join("recovery/sim_os_proxy.json");
        let state = if persist_path.exists() && check(&persist_path, false).is_ok() {
            std::fs::read(&persist_path)
                .ok()
                .and_then(|b| serde_json::from_slice::<OsNetworkState>(&b).ok())
                .unwrap_or_else(Self::default_os_state)
        } else {
            Self::default_os_state()
        };
        Self {
            inner: Mutex::new(SimInner {
                state,
                persist_path: Some(persist_path),
                write_count: 0,
                #[cfg(test)]
                read_count: 0,
                faults: VecDeque::new(),
                #[cfg(test)]
                read_faults: VecDeque::new(),
                #[cfg(test)]
                after_write_hooks: VecDeque::new(),
            }),
        }
    }

    #[cfg(test)]
    pub fn with_state(state: OsNetworkState, persist_path: Option<PathBuf>) -> Self {
        if let Some(ref p) = persist_path {
            if let Some(parent) = p.parent() {
                let _ = private_dir(parent);
            }
            if let Ok(bytes) = serde_json::to_vec_pretty(&state) {
                let _ = atomic(p, &bytes);
            }
        }
        Self {
            inner: Mutex::new(SimInner {
                state,
                persist_path,
                write_count: 0,
                read_count: 0,
                faults: VecDeque::new(),
                read_faults: VecDeque::new(),
                after_write_hooks: VecDeque::new(),
            }),
        }
    }

    fn persist_locked(inner: &SimInner) {
        if let Some(ref path) = inner.persist_path {
            if let Some(parent) = path.parent() {
                let _ = private_dir(parent);
            }
            if let Ok(bytes) = serde_json::to_vec_pretty(&inner.state) {
                let _ = atomic(path, &bytes);
            }
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> OsNetworkState {
        self.inner.lock().state.clone()
    }

    #[cfg(test)]
    pub fn mutate_state(&self, f: impl FnOnce(&mut OsNetworkState)) {
        let mut guard = self.inner.lock();
        f(&mut guard.state);
        Self::persist_locked(&guard);
    }

    #[cfg(test)]
    pub fn push_fault(&self, fault: FaultInjection) {
        self.inner.lock().faults.push_back(fault);
    }

    #[cfg(test)]
    pub fn push_after_write_hook(
        &self,
        step: Option<ProxyStep>,
        hook: impl FnOnce(SimAfterWrite<'_>) + Send + 'static,
    ) {
        self.inner
            .lock()
            .after_write_hooks
            .push_back((step, Box::new(hook)));
    }

    #[cfg(test)]
    pub fn write_count(&self) -> u64 {
        self.inner.lock().write_count
    }

    #[cfg(test)]
    pub fn read_count(&self) -> u64 {
        self.inner.lock().read_count
    }
}

impl SysProxyBackend for SimulatedBackend {
    fn supported(&self) -> bool {
        true
    }

    fn simulated(&self) -> bool {
        true
    }

    fn inject_simulated_fault(&self, fault: FaultInjection) -> bool {
        self.inner.lock().faults.push_back(fault);
        true
    }

    fn set_simulated_pac(&self, enabled: bool, url: String) -> bool {
        let mut guard = self.inner.lock();
        if let Some(svc) = guard.state.services.first_mut() {
            svc.snapshot.pac.enabled = enabled;
            svc.snapshot.pac.url = if enabled { url } else { String::new() };
            Self::persist_locked(&guard);
            true
        } else {
            false
        }
    }

    fn read_state(&self) -> BoxFuture<'_, Result<OsNetworkState, String>> {
        let result = {
            #[cfg(test)]
            {
                let mut guard = self.inner.lock();
                guard.read_count += 1;
                if let Some(err) = guard.read_faults.pop_front() {
                    Err(err)
                } else {
                    Ok(guard.state.clone())
                }
            }
            #[cfg(not(test))]
            {
                Ok(self.inner.lock().state.clone())
            }
        };
        Box::pin(async move { result })
    }

    fn write_step<'a>(
        &'a self,
        service_id: &'a str,
        _service_name: &'a str,
        step: ProxyStep,
        target: &'a ServiceProxySnapshot,
    ) -> BoxFuture<'a, Result<(), String>> {
        let result = {
            let mut guard = self.inner.lock();
            let matching_fault_idx = guard
                .faults
                .iter()
                .position(|f| f.step.is_none() || f.step == Some(step));
            let injected = matching_fault_idx.and_then(|idx| guard.faults.remove(idx));

            let apply_mutation = |state: &mut OsNetworkState| -> Result<(), String> {
                let svc = state
                    .find_service_mut(service_id)
                    .ok_or_else(|| "service_missing".to_string())?;
                svc.snapshot.apply_step_from(step, target);
                Ok(())
            };

            let res = if let Some(fault) = injected {
                if fault.mutate_before_error {
                    let _ = apply_mutation(&mut guard.state);
                    guard.write_count += 1;
                    Self::persist_locked(&guard);
                }
                Err(fault.error)
            } else {
                match apply_mutation(&mut guard.state) {
                    Ok(()) => {
                        guard.write_count += 1;
                        Self::persist_locked(&guard);
                        Ok(())
                    }
                    Err(err) => Err(err),
                }
            };
            #[cfg(test)]
            {
                if res.is_ok() {
                    let hook_idx = guard
                        .after_write_hooks
                        .iter()
                        .position(|(s, _)| s.is_none() || *s == Some(step));
                    if let Some(idx) = hook_idx {
                        if let Some((_, hook)) = guard.after_write_hooks.remove(idx) {
                            let inner = &mut *guard;
                            hook(SimAfterWrite {
                                state: &mut inner.state,
                                faults: &mut inner.faults,
                                read_faults: &mut inner.read_faults,
                            });
                            Self::persist_locked(inner);
                        }
                    }
                }
            }
            res
        };
        Box::pin(async move { result })
    }
}
