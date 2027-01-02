//! The privileged service is mandatory only for a production macOS bundle.
//! Tests, debug builds and custom data directories never contact launchd.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Check,
    Install,
    Repair,
    Uninstall,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub state: &'static str,
    pub simulated: bool,
    pub error: Option<String>,
}

pub fn required() -> bool {
    cfg!(target_os = "macos") && !crate::sysproxy_mgr::is_isolated_runtime()
}

impl Default for ServiceStatus {
    fn default() -> Self {
        let simulated = cfg!(target_os = "macos") && !required();
        let state = if !cfg!(target_os = "macos") {
            "unsupported"
        } else if simulated {
            if cfg!(test) {
                "ready"
            } else {
                "missing"
            }
        } else {
            "unchecked"
        };
        Self {
            state,
            simulated,
            error: None,
        }
    }
}

#[cfg(target_os = "macos")]
mod installer;
#[cfg(target_os = "macos")]
mod runtime;
#[cfg(target_os = "macos")]
pub(crate) use runtime::Session;

#[cfg(target_os = "macos")]
fn code(rc: i32) -> &'static str {
    match rc {
        0 => "ready",
        1 => "missing",
        2 => "installFailed",
        3 => "unsupported",
        4 => "invalidBundle",
        5 => "incompatible",
        7 => "conflict",
        8 => "network",
        9 => "owner",
        10 => "cleanup",
        11 => "denied",
        12 => "launch",
        13 => "port_owner",
        14 => "child_exited",
        _ => "unavailable",
    }
}

impl AppState {
    #[cfg(target_os = "macos")]
    pub(super) async fn ensure_service(&self) -> Result<()> {
        let state = self.service_operation(Action::Check).await?;
        if state == "ready" {
            Ok(())
        } else {
            Err(format!("service_{state}"))
        }
    }

    #[cfg(target_os = "macos")]
    async fn service_operation(&self, action: Action) -> Result<&'static str> {
        let current = self.core.status().service;
        let state = if current.simulated {
            match action {
                Action::Install | Action::Repair => "ready",
                Action::Uninstall => "missing",
                _ => current.state,
            }
        } else {
            tokio::task::spawn_blocking(move || installer::service(action))
                .await
                .map_err(|_| "unavailable")?
        };
        if matches!(state, "denied" | "installFailed" | "owner") {
            return Err(state.into());
        }
        self.core.update(|s| {
            s.service.state = state;
            s.service.error = None;
            if state == "ready"
                && s.error
                    .as_deref()
                    .is_some_and(|e| e.starts_with("service_"))
            {
                s.error = None;
            }
        });
        Ok(state)
    }

    #[cfg(target_os = "macos")]
    pub async fn manage_service(&self, action: Action, generation: u64) -> Result<Status> {
        let _guard = self.mode_switch_lock.lock().await;
        if action != Action::Check {
            self.expect_core(generation)?;
        }
        self.core.update(|s| {
            s.busy = true;
            s.service.error = None;
        });
        let result: Result<()> = async {
            if matches!(action, Action::Uninstall | Action::Repair) && self.core.ready() {
                // Do not strand the system proxy on a dead port.
                let _transition = TransitionGuard::begin(&self.sysproxy);
                self.sysproxy.disable(Some("core_stopped")).await?;
                self.core.stop().await;
                self.change_endpoint(None, Source::Managed);
            }
            let state = self.service_operation(action).await?;
            if action == Action::Uninstall
                && state == "missing"
                && self.settings.read().source == Source::Managed
            {
                self.save_source(Source::Unconfigured)?;
                self.change_endpoint(None, Source::Unconfigured);
            }
            Ok(())
        }
        .await;
        self.core.update(|s| {
            s.busy = false;
            s.service.error = result.err();
        });
        self.sync_sysproxy_core_hint();
        Ok(self.core.status())
    }

    #[cfg(not(target_os = "macos"))]
    pub async fn manage_service(&self, _: Action, _: u64) -> Result<Status> {
        Ok(self.core.status())
    }
}

// Root Mihomo receives file providers only. All HTTP updates, including those
// triggered by a subscription interval, go through Pico's download policy,
// validation and the existing offline snapshot/rollback transaction.
impl AppState {
    // Caller holds mode_switch_lock. Never install bytes for a stale revision.
    pub async fn refresh_service_provider(&self, kind: &str, name: &str) -> Result<()> {
        let root = &self.app_data_dir;
        let target = self.core.target()?;
        let index = Index::load(root)?;
        let active = index.active.as_ref().ok_or("no_version")?;
        if target.ipc.is_none() || self.core.status().revision.as_ref() != Some(&active.id) {
            return Err("stale".into());
        }
        let yaml = self.runtime_yaml_bytes(active)?;
        let doc = profile::parse(&yaml)?;
        let provider = &doc[kind][name];
        let mut candidate = active.clone();
        let cache = candidate
            .caches
            .iter_mut()
            .find(|c| c.kind == kind && c.name == name)
            .ok_or("provider")?;
        if provider["type"] != "http" {
            return Err("provider".into());
        }
        let data = profile::download(provider["url"].as_str().ok_or("provider")?).await?;
        profile::validate_provider_bytes(&doc, cache, &data)?;
        let hash = digest::digest(&data);
        if hash == cache.hash {
            return Ok(());
        }
        cache.hash = hash;
        let home = root.join("mihomo");
        let directory = home.join("providers").join(&active.id);
        check(&directory, true)?;
        atomic(&directory.join(&cache.key), &data)?;
        let attempt: Result<()> = async {
            process::geo(&home, &self.core.bundle.read(), &candidate, &yaml)?;
            let mut running = self.core.running.lock().await;
            self.run_checked(&mut running, &candidate, &yaml).await
        }
        .await;
        if let Err(err) = attempt {
            self.rollback_provider_refresh_verified(active, &yaml, index.draft)
                .await?;
            return Err(err);
        }
        self.check_providers(&target).await
    }

    pub async fn service_provider_loop(self: Arc<Self>) {
        use std::{collections::HashMap, time::Instant};
        let mut shutdown = self.shutdown_tx.subscribe();
        let mut revision = None;
        let mut next = HashMap::new();
        loop {
            tokio::select! {
                _ = shutdown.wait_for(|&quit| quit) => return,
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            }
            let status = self.core.status();
            if !self.core.ready() || status.busy {
                continue;
            }
            if status.revision != revision {
                revision = status.revision.clone();
                next.clear();
                let Ok(index) = Index::load(&self.app_data_dir) else {
                    continue;
                };
                let Some(active) = index.active else { continue };
                let Ok(yaml) = self.runtime_yaml_bytes(&active) else {
                    continue;
                };
                let Ok(doc) = profile::parse(&yaml) else {
                    continue;
                };
                for c in active.caches {
                    let provider = &doc[c.kind.as_str()][c.name.as_str()];
                    let seconds = provider["interval"].as_u64().unwrap_or(0);
                    if provider["type"] == "http" && seconds > 0 {
                        let period = Duration::from_secs(seconds.clamp(10, 31_536_000));
                        next.insert((c.kind, c.name), (Instant::now() + period, period));
                    }
                }
            }
            for ((kind, name), (due, period)) in &mut next {
                if Instant::now() < *due {
                    continue;
                }
                let _guard = self.mode_switch_lock.lock().await;
                let current = self.core.status();
                if *shutdown.borrow()
                    || current.revision != revision
                    || current.instance != status.instance
                {
                    break;
                }
                let _ = self.refresh_service_provider(kind, name).await;
                *due = Instant::now() + *period;
            }
        }
    }
}
