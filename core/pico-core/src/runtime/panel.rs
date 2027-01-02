use crate::state::AppState;
use crate::system_monitor::PROCESS_GRACE;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PanelEvent {
    Foreground,
    Blur,
    Hide,
    Close,
    Wake,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PanelSnapshot {
    pub window_generation: u64,
    pub action_seq: u64,
    pub visible: bool,
    pub focused: bool,
}

#[derive(Default)]
pub struct PanelState {
    inner: Mutex<PanelSnapshot>,
}

impl PanelState {
    pub fn snapshot(&self) -> PanelSnapshot {
        *self.inner.lock()
    }

    pub fn is_visible(&self) -> bool {
        self.inner.lock().visible
    }

    pub fn is_focused(&self) -> bool {
        self.inner.lock().focused
    }

    /// Validates monotonicity of `(window_generation, action_seq)` and updates state.
    /// Returns `false` if the notification is stale and must be ignored.
    fn accept(&self, window_generation: u64, action_seq: u64, event: PanelEvent) -> bool {
        let mut guard = self.inner.lock();
        if event == PanelEvent::Wake {
            return true;
        }
        if window_generation < guard.window_generation {
            return false;
        }
        if window_generation == guard.window_generation && action_seq <= guard.action_seq {
            return false;
        }
        guard.window_generation = window_generation;
        guard.action_seq = action_seq;
        match event {
            PanelEvent::Foreground => {
                guard.visible = true;
                guard.focused = true;
            }
            PanelEvent::Blur => {
                guard.focused = false;
            }
            PanelEvent::Hide | PanelEvent::Close => {
                guard.visible = false;
                guard.focused = false;
            }
            PanelEvent::Wake => {}
        }
        true
    }
}

pub fn apply_panel_state(
    state: &Arc<AppState>,
    rt: &tokio::runtime::Handle,
    window_generation: u64,
    action_seq: u64,
    event: PanelEvent,
) -> bool {
    apply_panel_state_with_grace(
        state,
        rt,
        window_generation,
        action_seq,
        event,
        PROCESS_GRACE,
    )
}

pub(crate) fn apply_panel_state_with_grace(
    state: &Arc<AppState>,
    rt: &tokio::runtime::Handle,
    window_generation: u64,
    action_seq: u64,
    event: PanelEvent,
    grace: Duration,
) -> bool {
    if !state.panel.accept(window_generation, action_seq, event) {
        return false;
    }
    match event {
        PanelEvent::Wake => {
            state.monitor.redetect();
        }
        PanelEvent::Foreground => {
            state.readers.set_visible(true);
            state.monitor.cancel_process_grace();
            if state.monitor.foreground() {
                state.trigger_flush_async();
            }
        }
        PanelEvent::Blur => {
            if state.monitor.processes_active() {
                let token = state.monitor.arm_process_grace();
                let st = Arc::clone(state);
                rt.spawn(async move {
                    tokio::time::sleep(grace).await;
                    if !st.monitor.process_grace_is(token) {
                        return;
                    }
                    let hidden = !st.panel.is_visible();
                    st.monitor.expire_process_grace(token, hidden);
                });
            }
        }
        PanelEvent::Hide => {
            state.logs.detach(None);
            state.readers.set_visible(false);
            state.monitor.hide_background();
            state.clear_page_streams();
        }
        PanelEvent::Close => {
            detach_main_window(state);
        }
    }
    true
}

/// Immediately clean up all main-window-scoped state (logs, editing session,
/// page subscriptions, process grace, and idle reader pool) while leaving core
/// forwarding and menu bar telemetry running.
pub fn detach_main_window(state: &AppState) {
    state.logs.close();
    state.editing_profile.write().take();
    state.monitor.cancel_process_grace();
    state.readers.set_visible(false);
    state.monitor.hide_background();
    state.clear_page_streams();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppSettings;
    use crate::runtime::host::StreamSink;
    use crate::system_monitor::ProcessControl;

    #[tokio::test]
    async fn panel_state_rejects_stale_sequences_and_enforces_close_and_blur_grace() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::new(dir.path().to_path_buf(), AppSettings::default());
        let rt = tokio::runtime::Handle::current();

        // Foreground gen 1 seq 1
        assert!(apply_panel_state(&state, &rt, 1, 1, PanelEvent::Foreground));
        assert!(state.panel.is_visible() && state.panel.is_focused());
        // Stale seq rejected
        assert!(!apply_panel_state(&state, &rt, 1, 1, PanelEvent::Hide));
        assert!(state.panel.is_visible());

        // Subscribe monitor and enable processes
        state
            .monitor
            .subscribe(1, StreamSink::new(|_| true))
            .unwrap();
        state
            .monitor
            .set_processes(
                1,
                ProcessControl {
                    revision: 1,
                    active: true,
                },
            )
            .unwrap();

        // Blur arms grace; short grace pauses process sampling while keeping sub
        assert!(apply_panel_state_with_grace(
            &state,
            &rt,
            1,
            2,
            PanelEvent::Blur,
            Duration::from_millis(20),
        ));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(state.monitor.has_subscription(1));
        assert!(!state.monitor.processes_active());

        // Open log view, editing session, and wave sub, then Close
        let batch = state.logs.open_view();
        *state.editing_profile.write() = Some(("uid".into(), "sess".into()));
        state
            .wave_subs
            .write()
            .insert(99, StreamSink::new(|_| true));
        assert!(apply_panel_state(&state, &rt, 1, 3, PanelEvent::Close));
        assert!(state.editing_profile.read().is_none());
        assert!(state.wave_subs.read().is_empty());
        assert!(!state.monitor.has_subscription(1));
        // Stale log cursor from closed window rejected
        assert!(state
            .logs
            .control(
                batch.cursor,
                crate::mihomo::logs::Action::Start,
                &state.core.endpoint
            )
            .is_none());

        // Old generation cannot revive state after new generation opens
        assert!(apply_panel_state(&state, &rt, 2, 1, PanelEvent::Foreground));
        assert!(!apply_panel_state(&state, &rt, 1, 99, PanelEvent::Close));
        assert!(state.panel.is_visible());
    }
}
