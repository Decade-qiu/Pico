use crate::runtime::host::HostEvent;
use crate::state::AppState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShutdownReason {
    UserQuit,
    Restart,
    Update,
    Signal,
}

impl ShutdownReason {
    pub fn allows_veto(self) -> bool {
        !matches!(self, Self::Signal)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShutdownPhase {
    Running,
    Preparing,
    Committed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum ShutdownOutcome {
    Committed {
        warnings: Vec<String>,
    },
    Vetoed {
        reason: String,
        #[serde(rename = "sysproxyRestored")]
        sysproxy_restored: bool,
        #[serde(rename = "tunReleased")]
        tun_released: bool,
    },
}

struct CoordinatorState {
    phase: ShutdownPhase,
    in_flight: Option<broadcast::Sender<ShutdownOutcome>>,
    final_outcome: Option<ShutdownOutcome>,
}

pub struct ShutdownCoordinator {
    inner: Mutex<CoordinatorState>,
}

impl Default for ShutdownCoordinator {
    fn default() -> Self {
        Self {
            inner: Mutex::new(CoordinatorState {
                phase: ShutdownPhase::Running,
                in_flight: None,
                final_outcome: None,
            }),
        }
    }
}

impl ShutdownCoordinator {
    pub fn phase(&self) -> ShutdownPhase {
        self.inner.lock().phase
    }

    pub fn is_stopped(&self) -> bool {
        self.inner.lock().phase == ShutdownPhase::Stopped
    }

    /// Execute the single-flight graceful shutdown state machine:
    /// Running -> Preparing -> (Vetoed -> Running) | (Committed -> Stopped).
    /// Concurrent callers coalesce onto the in-flight attempt.
    /// Note: voluntary UserQuit, Restart, and Update ALL veto on sysproxy or TUN restore failure.
    pub async fn execute(
        &self,
        state: &Arc<AppState>,
        reason: ShutdownReason,
        tasks: &Mutex<Vec<tokio::task::JoinHandle<()>>>,
    ) -> ShutdownOutcome {
        enum Entry {
            Done(ShutdownOutcome),
            Wait(broadcast::Receiver<ShutdownOutcome>),
            Owner(broadcast::Sender<ShutdownOutcome>),
        }
        let entry = {
            let mut guard = self.inner.lock();
            if let Some(outcome) = &guard.final_outcome {
                Entry::Done(outcome.clone())
            } else if let Some(existing) = &guard.in_flight {
                Entry::Wait(existing.subscribe())
            } else {
                guard.phase = ShutdownPhase::Preparing;
                let (tx, _) = broadcast::channel(4);
                guard.in_flight = Some(tx.clone());
                Entry::Owner(tx)
            }
        };
        let tx = match entry {
            Entry::Done(outcome) => return outcome,
            Entry::Wait(mut rx) => {
                return rx.recv().await.unwrap_or(ShutdownOutcome::Committed {
                    warnings: vec!["shutdown_channel_closed".into()],
                });
            }
            Entry::Owner(tx) => tx,
        };

        state.explicit_quit.store(true, Ordering::SeqCst);
        let mut flush_done_rx = state.flush_done_tx.subscribe();
        let mut warnings = Vec::new();

        // 1. Wait for any in-flight config commit or port migration before tearing down.
        let mode_guard = state.mode_switch_lock.lock().await;

        // 2. Drain Proxy Guard and restore Pico-owned system proxy settings while Mihomo is still running.
        let sysproxy_res = state.sysproxy.begin_shutdown_and_restore().await;
        if let Err(err) = sysproxy_res {
            if reason.allows_veto() {
                state.sysproxy.cancel_shutdown();
                state.explicit_quit.store(false, Ordering::SeqCst);
                drop(mode_guard);
                let outcome = ShutdownOutcome::Vetoed {
                    reason: format!("sysproxy_restore_failed:{err}"),
                    sysproxy_restored: false,
                    tun_released: false,
                };
                self.finish_veto(&tx, outcome.clone());
                state.publish_tray_snapshot();
                state.emit_host_event(HostEvent::ShutdownVetoed {
                    reason: format!("sysproxy_restore_failed:{err}"),
                    sysproxy_restored: false,
                    tun_released: false,
                });
                return outcome;
            }
            warnings.push(format!("sysproxy_restore_failed:{err}"));
        }

        // 3. Release active TUN session while holding mode_switch_lock.
        let tun_res = state.release_tun_for_exit().await;
        if let Err(err) = tun_res {
            if reason.allows_veto() {
                state.sysproxy.cancel_shutdown();
                state.explicit_quit.store(false, Ordering::SeqCst);
                drop(mode_guard);
                let outcome = ShutdownOutcome::Vetoed {
                    reason: format!("tun_release_failed:{err}"),
                    sysproxy_restored: true,
                    tun_released: false,
                };
                self.finish_veto(&tx, outcome.clone());
                state.publish_tray_snapshot();
                state.emit_host_event(HostEvent::ShutdownVetoed {
                    reason: format!("tun_release_failed:{err}"),
                    sysproxy_restored: true,
                    tun_released: false,
                });
                return outcome;
            }
            warnings.push(format!("tun_release_failed:{err}"));
        }

        // 4. Commit point: no further vetoes possible.
        {
            let mut guard = self.inner.lock();
            guard.phase = ShutdownPhase::Committed;
        }
        state.logs.close();
        state.clear_page_streams();
        state.monitor.hide_background();
        state.shutdown_tx.send_replace(true);

        // 5. Flush SQLite (up to 2s budget, skipped immediately when statistics are offline).
        if !state.core.status().statistics_offline
            && state.collector_started.load(Ordering::Acquire)
        {
            match tokio::time::timeout(Duration::from_secs(2), flush_done_rx.wait_for(|&done| done))
                .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(_)) => warnings.push("flush_channel_closed".into()),
                Err(_) => warnings.push("flush_timeout".into()),
            }
        }

        // 6. Stop and reap owned Mihomo child after OS proxy & TUN have been restored.
        state.core.stop().await;
        state.change_endpoint(None, state.core.status().source);
        drop(mode_guard);

        // 7. Reap every tracked background task to completion (never detach unfinished tasks
        //    before releasing the instance lock; the 2s budget above applies ONLY to flush_done).
        let handles: Vec<_> = std::mem::take(&mut *tasks.lock());
        for handle in handles {
            if let Err(err) = handle.await {
                if !err.is_cancelled() {
                    warnings.push("background_task_panicked".into());
                }
            }
        }

        let outcome = ShutdownOutcome::Committed { warnings };
        {
            let mut guard = self.inner.lock();
            guard.phase = ShutdownPhase::Stopped;
            guard.in_flight = None;
            guard.final_outcome = Some(outcome.clone());
        }
        let _ = tx.send(outcome.clone());
        outcome
    }

    fn finish_veto(&self, tx: &broadcast::Sender<ShutdownOutcome>, outcome: ShutdownOutcome) {
        let mut guard = self.inner.lock();
        guard.phase = ShutdownPhase::Running;
        guard.in_flight = None;
        let _ = tx.send(outcome);
    }
}
