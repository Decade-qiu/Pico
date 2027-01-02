//! Native TUN is an overlay for the current instance, never part of a saved
//! subscription. Isolated runs use an anonymous socket instead of a real utun.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Enable,
    Disable,
    Check,
    System,
    Mixed,
    Gvisor,
}

#[derive(Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Stack {
    #[default]
    System,
    #[cfg(target_os = "macos")]
    Mixed,
    #[cfg(target_os = "macos")]
    Gvisor,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunStatus {
    pub active: bool,
    pub stack: Stack,
    pub error: Option<String>,
}

#[cfg(not(target_os = "macos"))]
impl AppState {
    pub async fn tun_action(&self, _: Action, _: u64) -> Result<Status> {
        Ok(self.core.status())
    }
}

#[cfg(target_os = "macos")]
pub(super) use mac::Config;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::os::{fd::AsRawFd, unix::net::UnixDatagram};

    #[derive(Clone)]
    pub(crate) struct Config {
        pub stack: Stack,
        device: String,
        ipv6: bool,
        simulation: Option<Arc<(UnixDatagram, UnixDatagram)>>,
    }

    impl Config {
        async fn new(child: &Running, stack: Stack) -> Result<Self> {
            if let Some(service) = &child.endpoint.client.service {
                let network = service.network(None).await?;
                Ok(Self {
                    stack,
                    device: format!("utun{}", network & 255),
                    ipv6: network & 256 != 0,
                    simulation: None,
                })
            } else {
                Ok(Self {
                    stack,
                    device: "utun0".into(),
                    ipv6: true,
                    simulation: Some(Arc::new(UnixDatagram::pair().map_err(|_| "network")?)),
                })
            }
        }

        pub fn packet_fd(&self) -> Option<i32> {
            self.simulation.as_ref().map(|pair| pair.1.as_raw_fd())
        }

        #[cfg(test)]
        pub fn simulated_socket(&self) -> UnixDatagram {
            self.simulation.as_ref().unwrap().0.try_clone().unwrap()
        }

        pub fn apply(&self, doc: &mut serde_yaml::Value) {
            let native = self.simulation.is_none();
            let mut routes: Vec<_> = (0..8)
                .map(|i| format!("{}.0.0.0/{}", 1 << i, 8 - i))
                .collect();
            if self.ipv6 {
                routes.push("2000::/3".into());
            }
            let mut tun = serde_json::json!({
                "enable": true, "device": self.device, "mtu": 1500,
                "stack": if native { self.stack } else { Stack::Gvisor },
                "auto-route": native, "auto-detect-interface": native, "auto-redirect": false,
                "recvmsgx": native, "sendmsgx": native, "route-address": routes,
                "dns-mode": "disabled", "dns-hijack": ["any:53", "tcp://any:53"],
                "inet6-address": if self.ipv6 { vec!["fdfe:dcba:9876::1/126"] } else { vec![] }
            });
            if let Some(fd) = self.packet_fd() {
                tun["file-descriptor"] = fd.into();
            }
            doc["tun"] = serde_yaml::to_value(tun).expect("typed TUN settings");
            doc.as_mapping_mut().unwrap().remove("interface-name");
            doc["ipv6"] = self.ipv6.into();
            doc["dns"]["enable"] = true.into();
            doc["dns"]["fake-ip-range"] = "198.18.0.1/16".into();
        }

        pub fn render(&self, bytes: &[u8]) -> Result<String> {
            let mut doc: serde_yaml::Value = serde_yaml::from_slice(bytes).map_err(|_| "yaml")?;
            if !doc["tun"].is_null()
                || !doc.is_mapping()
                || (!doc["dns"].is_null() && !doc["dns"].is_mapping())
            {
                return Err("host_access".into());
            }
            self.apply(&mut doc);
            serde_yaml::to_string(&doc).map_err(|_| "yaml".into())
        }

        pub async fn verify(&self, child: &Running) -> Result<()> {
            let cfg = child
                .endpoint
                .client
                .local_json("configs")
                .await
                .map_err(|_| "listener")?;
            let tun = &cfg["tun"];
            if !child.alive()
                || tun["enable"] != true
                || tun["device"] != self.device
                || tun["auto-route"] != self.simulation.is_none()
            {
                return Err("listener".into());
            }
            if let Some(session) = &child.endpoint.client.service {
                let stack = serde_json::to_value(self.stack).unwrap();
                if !tun["stack"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(stack.as_str().unwrap()))
                    || tun["auto-detect-interface"] != true
                {
                    return Err("listener".into());
                }
                session.network(Some(self.device.clone())).await?;
            } else if tun["file-descriptor"].as_i64() != self.packet_fd().map(i64::from) {
                return Err("listener".into());
            }
            Ok(())
        }
    }

    impl AppState {
        async fn switch_tun(&self, enable: bool) -> Result<()> {
            let status = self.core.status();
            let mut slot = self.core.running.lock().await;
            let child = slot.as_mut().ok_or("core")?;
            if status.source != Source::Managed
                || status.instance.as_ref() != Some(&child.id)
                || !child.alive()
            {
                return Err("core".into());
            }
            if child.tun.is_some() == enable {
                return Ok(());
            }
            let config = if enable {
                Some(Config::new(child, status.tun.stack).await?)
            } else {
                None
            };
            let loaded = Index::load(&self.app_data_dir).and_then(|index| {
                let v = index.active.ok_or("core")?;
                if status.revision.as_ref() != Some(&v.id) {
                    return Err("stale".into());
                }
                let bytes = self.version_bytes(&v)?;
                Ok((v, bytes, index.draft))
            });
            let (v, bytes, draft) = match loaded {
                Ok(data) => data,
                Err(e) => {
                    if !enable {
                        // Disk corruption must never prevent releasing routes.
                        slot.take().unwrap().stop().await;
                        self.change_endpoint(None, Source::Managed);
                    }
                    return Err(e);
                }
            };
            if child.endpoint.client.service.is_some() {
                child.tun = config.clone();
                let hot = self.run_checked(&mut slot, &v, &bytes).await;
                if hot.is_ok() {
                    self.publish_version(&v, slot.as_ref().unwrap(), draft);
                    return Ok(());
                }
            }
            // An ambiguous reload must not be retried on the same instance.
            // Simulation also needs a fresh child to inherit its packet FD.
            slot.take().unwrap().stop().await;
            self.change_endpoint(None, Source::Managed);
            let initial: Result<()> = async {
                if let Some(config) = config {
                    let child = process::start(
                        &self.app_data_dir,
                        &v,
                        &Arc::new(self.core.log.clone()),
                        self.core.exited.clone(),
                        Some(config.clone()),
                        &bytes,
                    )
                    .await?;
                    *slot = Some(child);
                    let child = slot.as_ref().unwrap();
                    tokio::time::timeout(
                        Duration::from_secs(12),
                        verify::running(child, &v, &bytes, None),
                    )
                    .await
                    .map_err(|_| "listener")?
                    .map_err(|_| "listener")?;
                    #[cfg(test)]
                    self.inject_fault("tun_commit")?;
                    config.verify(child).await?;
                }
                Ok(())
            }
            .await;
            if initial.is_err() {
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
            }
            if slot.is_none() && self.run_checked(&mut slot, &v, &bytes).await.is_err() {
                if let Some(child) = slot.take() {
                    child.stop().await;
                }
                return Err("fallback".into());
            }
            self.publish_version(&v, slot.as_ref().unwrap(), draft);
            initial
        }

        async fn check_tun(&self) -> Result<()> {
            let slot = self.core.running.lock().await;
            let child = slot.as_ref().ok_or("core")?;
            child.tun.as_ref().ok_or("listener")?.verify(child).await
        }

        pub(crate) async fn poll_tun(&self) {
            let _guard = self.mode_switch_lock.lock().await;
            if !self.core.status.read().tun.active || self.explicit_quit.load(Ordering::Acquire) {
                return;
            }
            let Err(error) = self.check_tun().await else {
                return;
            };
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
            self.core.update(|s| s.busy = true);
            let _transition = TransitionGuard::begin(&self.sysproxy);
            let result = self.switch_tun(false).await;
            if !self.core.ready() {
                self.sysproxy.handle_core_lost("core_exited_restored").await;
            }
            self.core.update(|s| {
                s.busy = false;
                s.tun.error = Some(result.err().unwrap_or(error));
            });
            self.sync_sysproxy_core_hint();
        }

        pub async fn release_tun_for_exit(&self) -> Result<()> {
            if !self.core.status().tun.active {
                return Ok(());
            }
            let device = self
                .core
                .running
                .lock()
                .await
                .as_ref()
                .and_then(|child| child.tun.as_ref())
                .filter(|tun| tun.simulation.is_none())
                .and_then(|tun| std::ffi::CString::new(tun.device.as_str()).ok());
            let stopped = self.core.stop_checked().await;
            // Reaping the service child closes its utun descriptor. Let the
            // OS retire the interface, without touching routes added by a VPN.
            let mut released = true;
            if let Some(device) = device {
                released = tokio::time::timeout(Duration::from_secs(2), async {
                    // SAFETY: device is a live, NUL-terminated interface name.
                    while unsafe { libc::if_nametoindex(device.as_ptr()) } != 0 {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                })
                .await
                .is_ok();
            }
            if !stopped || !released {
                self.change_endpoint(None, Source::Managed);
                self.core.update(|s| {
                    s.tun.error = Some("cleanup".into());
                    s.service.state = "unavailable";
                    s.service.error = Some("cleanup".into());
                });
                return Err("cleanup".into());
            }
            Ok(())
        }

        pub async fn tun_action(&self, action: Action, generation: u64) -> Result<Status> {
            let _guard = self.mode_switch_lock.lock().await;
            self.expect_core(generation)?;
            let was_ready = self.core.ready();
            self.core.update(|s| {
                s.busy = true;
                s.tun.error = None;
            });
            let _transition = TransitionGuard::begin(&self.sysproxy);
            let outcome: Result<()> = async {
                match action {
                    Action::Enable => {
                        let state = self.core.status().service.state;
                        if state != "ready" {
                            return Err(state.into());
                        }
                        self.switch_tun(true).await
                    }
                    Action::Disable => self.switch_tun(false).await,
                    Action::Check => self.check_tun().await,
                    _ => {
                        if self.core.status().tun.active {
                            return Err("busy".into());
                        }
                        self.core.update(|s| {
                            s.tun.stack = match action {
                                Action::Mixed => Stack::Mixed,
                                Action::Gvisor => Stack::Gvisor,
                                _ => Stack::System,
                            }
                        });
                        Ok(())
                    }
                }
            }
            .await;
            if was_ready && !self.core.ready() {
                self.sysproxy.handle_core_lost("core_exited_restored").await;
            }
            self.core.update(|s| {
                s.busy = false;
                s.tun.error = outcome.err();
            });
            self.sync_sysproxy_core_hint();
            Ok(self.core.status())
        }
    }

    #[test]
    fn native_render_has_no_relay_or_controller() {
        for stack in [Stack::System, Stack::Mixed, Stack::Gvisor] {
            let cfg = Config {
                stack,
                device: "utun8".into(),
                ipv6: true,
                simulation: None,
            };
            let yaml = cfg.render(b"rules: ['MATCH,DIRECT']").unwrap();
            let doc: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
            assert!(doc["tun"]["file-descriptor"].is_null());
            assert_eq!(doc["tun"]["auto-route"], true);
            assert_eq!(doc["tun"]["auto-detect-interface"], true);
            assert_eq!(doc["tun"]["route-address"].as_sequence().unwrap().len(), 9);
            assert_eq!(doc["tun"]["dns-mode"], "disabled");
            assert_eq!(doc["dns"]["enable"], true);
        }
    }
}
