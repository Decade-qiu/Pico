use crate::collector::closed_ring::{ConnViewQuery, LiveConnItem};
use crate::macos::window::MainWindow;
use crate::state::{AppState, ConnViewSub, RealtimeWaveTick};
use serde::Serialize;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{Manager, State};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveSubInit {
    pub sub_id: u64,
    pub initial: RealtimeWaveTick,
    pub history: Option<(Vec<i64>, Vec<u64>, Vec<u64>)>,
}

fn compute_wave_history_end_ts(initial: &RealtimeWaveTick, paused: bool, now_ts: i64) -> i64 {
    // Anchor on `initial.ts` only while actively streaming so we don't fabricate a 0 for the
    // in-flight second. When paused, disconnected, cold-starting, or stale (> 2s clock delta),
    // anchor on `now_ts - 1` so stale pre-pause spikes aren't shown as live and a real tick at
    // `now_ts` is never dropped as a duplicate.
    if !paused && initial.connected && initial.ts > 0 && (now_ts - initial.ts).abs() <= 2 {
        initial.ts
    } else {
        now_ts.saturating_sub(1)
    }
}

#[tauri::command]
pub async fn subscribe_realtime_wave(
    state: State<'_, Arc<AppState>>,
    on_event: Channel<RealtimeWaveTick>,
    include_history: Option<bool>,
) -> Result<WaveSubInit, String> {
    let id = state.next_sub_id.fetch_add(1, Ordering::Relaxed);
    // Register before reading runtime state so no live tick can be missed between snapshotting
    // `second_ring` and attaching the channel (the two locks are never held simultaneously).
    state.wave_subs.write().insert(id, on_event);
    let paused = state.paused.load(Ordering::Relaxed);
    let now_ts = chrono::Utc::now().timestamp();
    let (initial, history) = {
        let rt = state.runtime.read();
        let initial = rt.latest_tick.clone();
        let end_ts = compute_wave_history_end_ts(&initial, paused, now_ts);
        let ring = rt.second_ring.clone();
        drop(rt);
        let history = include_history
            .unwrap_or(true)
            .then(|| ring.recent_rate_series(end_ts, 60));
        (initial, history)
    };
    Ok(WaveSubInit {
        sub_id: id,
        initial,
        history,
    })
}

#[tauri::command]
pub async fn subscribe_connections_view(
    state: State<'_, Arc<AppState>>,
    query: ConnViewQuery,
    on_event: Channel<Vec<LiveConnItem>>,
) -> Result<u64, String> {
    let id = state.next_sub_id.fetch_add(1, Ordering::Relaxed);
    let can_serve_immediately = {
        let rt = state.runtime.read();
        query.tab == "closed" || rt.active_conns_fresh || !rt.latest_tick.connected
    };

    if can_serve_immediately {
        let initial = state.filter_and_sort_conns(&query);
        let _ = on_event.send(initial);
        state.conn_subs.write().insert(
            id,
            ConnViewSub {
                query,
                channel: on_event,
            },
        );
    } else {
        state.conn_subs.write().insert(
            id,
            ConnViewSub {
                query,
                channel: on_event,
            },
        );
        state.conn_snapshot_notify.notify_one();
    }
    Ok(id)
}

#[tauri::command]
pub async fn subscribe_system_monitor(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    on_event: Channel<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    super::commands::require_main(&window)?;
    // Read loading state and release MainWindow's mutex before querying native window properties.
    let is_loading = window.state::<MainWindow>().is_loading();
    // The restored system page subscribes during preload, before reveal().
    // Monitor::subscribe still requires a foreground panel.
    if (!is_loading && !window.is_visible().unwrap_or(false))
        || window.is_minimized().unwrap_or(true)
    {
        return Err("hidden".into());
    }
    state
        .monitor
        .subscribe(state.next_sub_id.fetch_add(1, Ordering::Relaxed), on_event)
}
#[tauri::command]
pub async fn unsubscribe_stream(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    sub_id: u64,
) -> Result<(), String> {
    if super::commands::require_main(&window).is_err() {
        return Ok(());
    }
    state.monitor.unsubscribe(sub_id);
    state.wave_subs.write().remove(&sub_id);
    state.conn_subs.write().remove(&sub_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::compute_wave_history_end_ts;
    use crate::state::RealtimeWaveTick;

    #[test]
    fn wave_history_end_ts_handles_live_cold_start_paused_and_stale() {
        let now = 1_700_005_000i64;

        // Actively connected & fresh -> anchor at initial.ts so in-flight second isn't zero-filled
        let live = RealtimeWaveTick {
            ts: now - 1,
            connected: true,
            ..Default::default()
        };
        assert_eq!(compute_wave_history_end_ts(&live, false, now), now - 1);

        let live_same_sec = RealtimeWaveTick {
            ts: now,
            connected: true,
            ..Default::default()
        };
        assert_eq!(compute_wave_history_end_ts(&live_same_sec, false, now), now);

        // Cold start (ts == 0) -> anchor at now - 1 so incoming tick at `now` is never dropped
        let cold = RealtimeWaveTick::default();
        assert_eq!(compute_wave_history_end_ts(&cold, false, now), now - 1);

        // Paused -> anchor at now - 1 even if initial.ts was fresh or minutes old
        assert_eq!(
            compute_wave_history_end_ts(&live_same_sec, true, now),
            now - 1
        );
        let stale_paused = RealtimeWaveTick {
            ts: now - 180,
            connected: true,
            ..Default::default()
        };
        assert_eq!(
            compute_wave_history_end_ts(&stale_paused, true, now),
            now - 1
        );

        // Disconnected or stale (> 2s behind or ahead) -> anchor at now - 1
        let disconnected = RealtimeWaveTick {
            ts: now,
            connected: false,
            ..Default::default()
        };
        assert_eq!(
            compute_wave_history_end_ts(&disconnected, false, now),
            now - 1
        );

        let stale_behind = RealtimeWaveTick {
            ts: now - 5,
            connected: true,
            ..Default::default()
        };
        assert_eq!(
            compute_wave_history_end_ts(&stale_behind, false, now),
            now - 1
        );

        let clock_ahead = RealtimeWaveTick {
            ts: now + 10,
            connected: true,
            ..Default::default()
        };
        assert_eq!(
            compute_wave_history_end_ts(&clock_ahead, false, now),
            now - 1
        );
    }
}
