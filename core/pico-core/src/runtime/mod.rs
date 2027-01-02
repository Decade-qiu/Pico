pub mod host;
pub mod panel;
pub mod policy;
pub mod shutdown;
pub mod tray;

use crate::collector::engine::spawn_collector_loop;
use crate::config::load_or_init_settings;
use crate::core_manager::storage::InstanceLock;
use crate::runtime::host::{HostEvent, HostEventSink};
use crate::runtime::panel::{apply_panel_state, PanelEvent};
use crate::runtime::policy::{RuntimePolicy, RuntimePolicyInput};
use crate::runtime::shutdown::{
    ShutdownCoordinator, ShutdownOutcome, ShutdownPhase, ShutdownReason,
};
use crate::runtime::tray::{build_tray_snapshot, TraySnapshot};
use crate::state::AppState;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::task::JoinHandle;

/// Single-instance headless Pico core controller owned by either `pico-ffi` or a test harness.
pub struct PicoCore {
    pub state: Arc<AppState>,
    pub policy: RuntimePolicy,
    lock: InstanceLock,
    rt: tokio::runtime::Handle,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    started: AtomicBool,
    destroyed: AtomicBool,
    shutdown: Arc<ShutdownCoordinator>,
}

impl PicoCore {
    pub fn init(
        policy_input: RuntimePolicyInput,
        rt: tokio::runtime::Handle,
        bundle_geo_dir: PathBuf,
        host_events: HostEventSink,
    ) -> Result<Arc<Self>, String> {
        let (policy, lock_file) = RuntimePolicy::resolve_and_lock(policy_input)?;
        let (initial_settings, _first_run) = load_or_init_settings(&policy.data_root);
        let state = AppState::new_with_policy(
            policy.data_root.clone(),
            initial_settings,
            policy.capabilities.isolated,
            host_events,
        );
        *state.core.bundle.write() = bundle_geo_dir;

        Ok(Arc::new(Self {
            state,
            policy,
            lock: InstanceLock::new(lock_file),
            rt,
            tasks: Mutex::new(Vec::new()),
            started: AtomicBool::new(false),
            destroyed: AtomicBool::new(false),
            shutdown: Arc::new(ShutdownCoordinator::default()),
        }))
    }

    pub fn runtime_handle(&self) -> &tokio::runtime::Handle {
        &self.rt
    }

    pub fn is_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }

    pub fn shutdown_phase(&self) -> ShutdownPhase {
        self.shutdown.phase()
    }

    /// Start background watchers, proxy guard, core supervisor, profile updater,
    /// traffic collector, and system monitor. Idempotent: only starts once.
    pub fn start_background(&self) -> Result<(), String> {
        if self.destroyed.load(Ordering::Acquire) || self.shutdown.phase() != ShutdownPhase::Running
        {
            return Err("already_shutdown".into());
        }
        if self.started.swap(true, Ordering::SeqCst) {
            return Ok(());
        }

        let mut handles = self.tasks.lock();

        // 1. Core state change watcher -> emit CoreStateChanged + TraySnapshotUpdated
        {
            let mut changed = self.state.core.changed.subscribe();
            let mut stop = self.state.shutdown_tx.subscribe();
            let st = Arc::clone(&self.state);
            handles.push(self.rt.spawn(async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.wait_for(|&quit| quit) => break,
                        res = changed.changed() => {
                            if res.is_err() { break; }
                            let status = st.core.status();
                            st.emit_host_event(HostEvent::CoreStateChanged { status });
                            st.publish_tray_snapshot();
                        }
                    }
                }
            }));
        }

        // 2. Profile catalog change watcher -> emit ProfilesUpdated
        {
            let mut profiles_changed = crate::profiles::CHANGES.subscribe();
            let mut stop = self.state.shutdown_tx.subscribe();
            let st = Arc::clone(&self.state);
            handles.push(self.rt.spawn(async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.wait_for(|&quit| quit) => break,
                        res = profiles_changed.changed() => {
                            if res.is_err() { break; }
                            let change = profiles_changed.borrow_and_update().clone();
                            st.emit_host_event(HostEvent::ProfilesUpdated { change });
                        }
                    }
                }
            }));
        }

        // 3. System proxy status watcher -> emit SysProxyStateChanged + TraySnapshotUpdated
        {
            let mut sp_changed = self.state.sysproxy.changed.subscribe();
            let mut stop = self.state.shutdown_tx.subscribe();
            let st = Arc::clone(&self.state);
            handles.push(self.rt.spawn(async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.wait_for(|&quit| quit) => break,
                        res = sp_changed.changed() => {
                            if res.is_err() { break; }
                            let status = st.sysproxy.status();
                            st.emit_host_event(HostEvent::SysProxyStateChanged { status });
                            st.publish_tray_snapshot();
                        }
                    }
                }
            }));
        }

        // 4. SysProxy guard loop, Core supervisor, Profile update scheduler
        handles.push(
            self.rt.spawn(
                self.state
                    .sysproxy
                    .clone()
                    .run_guard_loop(Arc::clone(&self.state)),
            ),
        );
        handles.push(self.rt.spawn(Arc::clone(&self.state).supervise()));
        handles.push(
            self.rt
                .spawn(crate::profiles::run_update_loop(Arc::clone(&self.state))),
        );

        // 5. Traffic collector loop (SQLite failure marks statistics_offline without blocking forwarding)
        self.state.collector_started.store(true, Ordering::Release);
        handles.push(spawn_collector_loop(&self.rt, Arc::clone(&self.state)));

        // 6. System monitor loop + wake observer
        handles.push(crate::system_monitor::spawn(
            &self.rt,
            Arc::clone(&self.state),
        ));

        drop(handles);

        // Publish initial state snapshots immediately so listeners stay in sync.
        self.state.emit_host_event(HostEvent::CoreStateChanged {
            status: self.state.core.status(),
        });
        self.state.emit_host_event(HostEvent::SysProxyStateChanged {
            status: self.state.sysproxy.status(),
        });
        self.state.publish_tray_snapshot();
        Ok(())
    }

    pub fn set_panel_state(
        &self,
        window_generation: u64,
        action_seq: u64,
        event: PanelEvent,
    ) -> bool {
        apply_panel_state(&self.state, &self.rt, window_generation, action_seq, event)
    }

    pub fn notify_wake(&self) {
        self.state.monitor.redetect();
    }

    pub fn set_paused(&self, paused: bool) -> TraySnapshot {
        self.state.paused.store(paused, Ordering::SeqCst);
        self.state.publish_tray_snapshot();
        build_tray_snapshot(&self.state)
    }

    pub fn tray_snapshot(&self) -> TraySnapshot {
        build_tray_snapshot(&self.state)
    }

    pub async fn begin_graceful_shutdown(&self, reason: ShutdownReason) -> ShutdownOutcome {
        self.shutdown
            .execute(&self.state, reason, &self.tasks)
            .await
    }

    /// Final teardown: allowed only when background tasks were never started or
    /// graceful shutdown has already reached `Stopped`. Releases `InstanceLock` last.
    pub fn destroy(&self) -> Result<(), String> {
        if self.started.load(Ordering::Acquire) && !self.shutdown.is_stopped() {
            return Err("shutdown_required_before_destroy".into());
        }
        if self.destroyed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.state.logs.close();
        self.state.clear_page_streams();
        self.state.monitor.hide_background();
        self.state.shutdown_tx.send_replace(true);
        for handle in std::mem::take(&mut *self.tasks.lock()) {
            handle.abort();
        }
        self.lock.release();
        Ok(())
    }
}

impl Drop for PicoCore {
    fn drop(&mut self) {
        if !self.destroyed.swap(true, Ordering::SeqCst) {
            self.state.logs.close();
            self.state.clear_page_streams();
            self.state.shutdown_tx.send_replace(true);
            for handle in std::mem::take(&mut *self.tasks.lock()) {
                handle.abort();
            }
            self.lock.release();
        }
    }
}

#[cfg(test)]
mod tests;
