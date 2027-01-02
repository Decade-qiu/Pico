//! Session-only TUN. No service preference or descriptor is persisted. A
//! replacement child always starts in Mixed-only mode unless explicitly armed.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Check,
    Install,
    Repair,
    Uninstall,
    Enable,
    Disable,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunStatus {
    pub service: &'static str,
    pub simulated: bool,
    pub active: bool,
    pub error: Option<String>,
}

impl TunStatus {
    pub fn for_isolation(isolated: bool) -> Self {
        let simulated = isolated || crate::runtime::policy::is_isolated_process();
        Self {
            service: if simulated { "missing" } else { "unchecked" },
            simulated,
            active: false,
            error: None,
        }
    }
}

impl Default for TunStatus {
    fn default() -> Self {
        Self::for_isolation(crate::runtime::policy::is_isolated_process())
    }
}

mod installer;

#[cfg(target_os = "macos")]
pub(super) mod mac {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::net::UnixDatagram;

    extern "C" {
        fn pico_tun_open(
            session: *mut usize,
            fd: *mut i32,
            unit: *mut i32,
            outlet: *mut i32,
        ) -> i32;
        fn pico_tun_check(session: usize, pid: i32) -> i32;
        fn pico_tun_close(session: usize) -> i32;
    }

    pub(super) fn code(rc: i32) -> &'static str {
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
            _ => "unavailable",
        }
    }

    fn result(rc: i32) -> Result<()> {
        if rc == 0 {
            Ok(())
        } else {
            Err(code(rc).into())
        }
    }

    // A retained XPC connection is transferable across worker threads. Only the
    // owning Session can release it. Simulation holds a disconnected packet sink.
    pub struct Session {
        handle: usize,
        _sink: Option<UnixDatagram>,
        fd: i32,
        device: String,
        outlet: Option<String>,
    }

    impl Session {
        fn prepare(simulated: bool) -> Result<(Self, OwnedFd)> {
            let (mut handle, mut fd, mut unit, mut outlet) = (0, -1, 0, 0);
            let (sink, socket) = if simulated {
                let (a, b) = UnixDatagram::pair().map_err(|_| "network")?;
                (Some(a), OwnedFd::from(b))
            } else {
                // SAFETY: the bridge returns one retained connection and a new CLOEXEC fd on success.
                unsafe {
                    result(pico_tun_open(&mut handle, &mut fd, &mut unit, &mut outlet))?;
                    (None, OwnedFd::from_raw_fd(fd))
                }
            };
            let session = Self {
                handle,
                _sink: sink,
                fd: socket.as_raw_fd(),
                device: format!("utun{unit}"),
                outlet: (!simulated).then(|| format!("en{outlet}")),
            };
            Ok((session, socket))
        }

        #[cfg(test)]
        pub fn simulated_socket(&self) -> UnixDatagram {
            self._sink.as_ref().unwrap().try_clone().unwrap()
        }

        pub fn render(&self, bytes: &[u8]) -> Result<String> {
            let mut doc: serde_yaml::Value = serde_yaml::from_slice(bytes).map_err(|_| "yaml")?;
            if !doc["tun"].is_null() || self.fd < 3 {
                return Err("owner".into());
            }
            doc["tun"] = serde_yaml::to_value(serde_json::json!({
                "enable": true, "device": self.device, "file-descriptor": self.fd,
                "auto-route": false, "auto-detect-interface": false, "auto-redirect": false,
                "stack": "gvisor", "mtu": 1500, "recvmsgx": false, "sendmsgx": false,
                "dns-hijack": ["any:53", "tcp://any:53"], "dns-mode": "disabled",
                "inet6-address": ["fdfe:dcba:9876::1/126"]
            }))
            .map_err(|_| "yaml")?;
            if let Some(outlet) = &self.outlet {
                doc["interface-name"] = outlet.clone().into();
            }
            doc["ipv6"] = true.into();
            doc["dns"]["enable"] = true.into();
            doc["dns"]["fake-ip-range"] = "198.18.0.1/16".into();
            serde_yaml::to_string(&doc).map_err(|_| "yaml".into())
        }

        pub async fn verify(&self, child: &Running, commit: bool) -> Result<()> {
            let cfg = child
                .endpoint
                .client
                .local_json("configs")
                .await
                .map_err(|_| "listener")?;
            let tun = &cfg["tun"];
            if !child.alive()
                || tun["enable"] != true
                || tun["file-descriptor"] != self.fd
                || tun["device"] != self.device
                || tun["auto-route"] != false
            {
                return Err("listener".into());
            }
            if self.handle != 0 {
                let pid = if commit { child.pid as i32 } else { 0 };
                // SAFETY: session is alive and mode_switch_lock excludes concurrent release.
                let rc =
                    tokio::task::block_in_place(|| unsafe { pico_tun_check(self.handle, pid) });
                result(rc)?;
            }
            Ok(())
        }

        pub(in crate::core_manager) fn close(&mut self) -> Result<()> {
            let handle = std::mem::take(&mut self.handle);
            if handle == 0 {
                return Ok(());
            }
            // SAFETY: consume exactly once, including during failure unwinding.
            let rc = tokio::task::block_in_place(|| unsafe { pico_tun_close(handle) });
            result(rc).map_err(|_| "cleanup".into())
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            let _ = self.close();
        }
    }

    impl AppState {
        async fn service(&self, action: Action) -> Result<()> {
            let current = self.core.status().tun;
            let service = if current.simulated {
                match action {
                    Action::Install | Action::Repair => "ready",
                    Action::Uninstall => "missing",
                    _ => current.service,
                }
            } else {
                tokio::task::spawn_blocking(move || installer::service(action))
                    .await
                    .map_err(|_| "unavailable")?
            };
            if matches!(service, "denied" | "installFailed") {
                return Err(service.into());
            }
            self.core.update(|s| s.tun.service = service);
            if action == Action::Enable && service != "ready" {
                return Err(service.into());
            }
            Ok(())
        }

        async fn switch_tun(&self, enable: bool) -> Result<()> {
            let mut slot = self.core.running.lock().await;
            let status = self.core.status();
            if enable
                && (status.source != Source::Managed
                    || status.instance.is_none()
                    || slot
                        .as_ref()
                        .is_none_or(|c| !c.alive() || Some(&c.id) != status.instance.as_ref()))
            {
                return Err("core".into());
            }
            if slot.as_ref().is_some_and(|c| c.tun.is_some()) == enable {
                return Ok(());
            }
            // Always allow release, even if disk state or the index has become unreadable.
            let mut cleanup = Ok(());
            if !enable {
                if let Some(mut session) = slot.as_mut().and_then(|c| c.tun.take()) {
                    cleanup = session.close();
                }
                self.core.update(|s| s.tun.active = false);
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
                self.change_endpoint(None, Source::Managed);
            }
            let index = Index::load(&self.app_data_dir)?;
            let active = index.active.ok_or("core")?;
            let bytes = self.version_bytes(&active)?;
            let mut initial = Ok(());
            if enable {
                if status.revision.as_deref() != Some(&active.id) {
                    return Err("core".into());
                }
                process::binary()?;
                let (mut session, socket) =
                    tokio::task::spawn_blocking(move || Session::prepare(status.tun.simulated))
                        .await
                        .map_err(|_| "unavailable")??;
                let yaml = match session.render(&bytes) {
                    Ok(yaml) => yaml,
                    Err(err) => {
                        session.close()?;
                        return Err(err);
                    }
                };
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
                self.change_endpoint(None, Source::Managed);
                initial = async {
                    let startup = Arc::new(self.core.log.clone());
                    let child = process::start(
                        &self.app_data_dir,
                        &active,
                        &startup,
                        self.core.exited.clone(),
                        Some((socket, yaml)),
                    )
                    .await?;
                    *slot = Some(child);
                    let child = slot.as_mut().unwrap();
                    tokio::time::timeout(
                        Duration::from_secs(12),
                        verify::running(child, &active, &bytes, None),
                    )
                    .await
                    .map_err(|_| "listener")?
                    .map_err(|_| "listener")?;
                    #[cfg(test)]
                    self.inject_fault("tun_commit")?;
                    session.verify(child, true).await?;
                    Ok(())
                }
                .await;
                if initial.is_ok() {
                    slot.as_mut().unwrap().tun = Some(session);
                } else {
                    cleanup = session.close();
                    if let Some(child) = slot.take() {
                        child.stop().await;
                    }
                }
            }
            if slot.is_none() && self.run_checked(&mut slot, &active, &bytes).await.is_err() {
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
                cleanup?;
                return Err("fallback".into());
            }
            self.publish_version(&active, slot.as_ref().unwrap(), index.draft);
            cleanup.and(initial)
        }

        async fn check_tun(&self) -> Result<()> {
            let slot = self.core.running.lock().await;
            let child = slot.as_ref().ok_or("core")?;
            child
                .tun
                .as_ref()
                .ok_or("listener")?
                .verify(child, false)
                .await
        }

        pub(crate) async fn poll_tun(&self) {
            let _guard = self.mode_switch_lock.lock().await;
            if !self.core.status.read().tun.active || self.explicit_quit.load(Ordering::Acquire) {
                return;
            }
            let Err(error) = self.check_tun().await else {
                return;
            };
            // A dead core is already queued for the usual supervisor backoff.
            if self
                .core
                .running
                .lock()
                .await
                .as_ref()
                .is_none_or(|c| !c.alive())
            {
                return;
            }
            // Only the TUN failed. Keep Mixed and any system proxy takeover
            // on the same port instead of treating this as a core crash.
            self.core.update(|s| s.busy = true);
            let _transition = TransitionGuard::begin(&self.sysproxy);
            let recovered = self.switch_tun(false).await;
            let ready = self.core.ready();
            if !ready {
                self.sysproxy.handle_core_lost("core_exited_restored").await;
            }
            self.core.update(|s| {
                s.busy = false;
                if error == "unavailable" {
                    s.tun.service = "unavailable";
                }
                s.tun.error = Some(if ready {
                    error
                } else {
                    recovered.err().unwrap_or_else(|| "fallback".into())
                });
            });
            self.sync_sysproxy_core_hint();
        }

        // Called after restoring the system proxy with mode_switch_lock held.
        // A failed release blocks a voluntary restart so the warning is visible.
        pub async fn release_tun_for_exit(&self) -> Result<()> {
            let mut slot = self.core.running.lock().await;
            if self.core.status().tun.simulated
                && self
                    .core
                    .simulated_tun_release_fault
                    .swap(false, Ordering::SeqCst)
            {
                if let Some(mut session) = slot.as_mut().and_then(|child| child.tun.take()) {
                    let _ = session.close();
                }
                self.core.update(|s| {
                    s.tun.active = false;
                    s.tun.error = Some("cleanup".into());
                });
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
                self.change_endpoint(None, Source::Managed);
                return Err("cleanup".into());
            }
            #[cfg(test)]
            if self.inject_fault("tun_release").is_err() {
                if let Some(mut session) = slot.as_mut().and_then(|child| child.tun.take()) {
                    let _ = session.close();
                }
                self.core.update(|s| {
                    s.tun.active = false;
                    s.tun.error = Some("cleanup".into());
                });
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
                self.change_endpoint(None, Source::Managed);
                return Err("cleanup".into());
            }
            if let Some(mut session) = slot.as_mut().and_then(|child| child.tun.take()) {
                let released = session.close();
                self.core.update(|s| {
                    s.tun.active = false;
                    s.tun.error = released.as_ref().err().cloned();
                });
                if released.is_err() {
                    if let Some(child) = slot.take() {
                        child.stop().await;
                    }
                    self.change_endpoint(None, Source::Managed);
                }
                released?;
            }
            Ok(())
        }

        pub async fn tun_action(&self, action: Action, generation: u64) -> Result<Status> {
            let _guard = self.mode_switch_lock.lock().await;
            if matches!(action, Action::Enable | Action::Install) {
                self.expect_core(generation)?;
            }
            self.core.update(|s| {
                s.busy = true;
                s.tun.error = None;
            });
            let was_ready = self.core.ready();
            let _transition = TransitionGuard::begin(&self.sysproxy);
            let outcome: Result<()> = async {
                if action == Action::Uninstall {
                    // An unreadable profile must never strand a registered service.
                    let restored = self.switch_tun(false).await;
                    self.service(action).await?;
                    return restored;
                }
                if matches!(action, Action::Disable | Action::Repair) {
                    self.switch_tun(false).await?;
                }
                if action != Action::Disable {
                    self.service(action).await?;
                }
                if action == Action::Enable {
                    self.switch_tun(true).await?;
                }
                if action == Action::Check && self.core.status().tun.active {
                    if let Err(error) = self.check_tun().await {
                        self.switch_tun(false).await?;
                        return Err(error);
                    }
                }
                Ok(())
            }
            .await;
            if outcome.is_err() && was_ready && !self.core.ready() {
                self.sysproxy.handle_core_lost("core_exited_restored").await;
            }
            self.core.update(|s| {
                s.busy = false;
                s.tun.error = outcome.err();
                if s.tun.error.as_deref() == Some("unavailable") {
                    s.tun.service = "unavailable";
                }
            });
            self.sync_sysproxy_core_hint();
            Ok(self.core.status())
        }
    }
}
