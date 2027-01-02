use crate::collector::closed_ring::{ConnViewQuery, LiveConnItem};
use crate::runtime::host::StreamSink;
use crate::state::{AppState, ConnViewSub, RealtimeWaveTick};
use serde::Serialize;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveSubInit {
    pub sub_id: u64,
    pub initial: RealtimeWaveTick,
    pub history: Option<(Vec<i64>, Vec<u64>, Vec<u64>)>,
}

pub fn compute_wave_history_end_ts(initial: &RealtimeWaveTick, paused: bool, now_ts: i64) -> i64 {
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

/// Subscribe to the 1 Hz realtime wave stream.
/// When `explicit_sub_id` is `Some(id)` (non-zero, caller-allocated by FFI), uses it;
/// otherwise allocates a unique ID from `state.next_sub_id`.
pub fn subscribe_realtime_wave(
    state: &AppState,
    explicit_sub_id: Option<u64>,
    on_event: StreamSink<RealtimeWaveTick>,
    include_history: Option<bool>,
) -> WaveSubInit {
    let id = explicit_sub_id
        .filter(|&id| id != 0)
        .unwrap_or_else(|| state.next_sub_id.fetch_add(1, Ordering::Relaxed));
    // Register before reading runtime state so no live tick can be missed between snapshotting
    // `second_ring` and attaching the sink (the two locks are never held simultaneously).
    if let Some(previous) = state.wave_subs.write().insert(id, on_event) {
        previous.close();
    }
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
    WaveSubInit {
        sub_id: id,
        initial,
        history,
    }
}

pub fn subscribe_connections_view(
    state: &AppState,
    explicit_sub_id: Option<u64>,
    query: ConnViewQuery,
    on_event: StreamSink<Vec<LiveConnItem>>,
) -> u64 {
    let id = explicit_sub_id
        .filter(|&id| id != 0)
        .unwrap_or_else(|| state.next_sub_id.fetch_add(1, Ordering::Relaxed));
    let can_serve_immediately = {
        let rt = state.runtime.read();
        query.tab == "closed" || rt.active_conns_fresh || !rt.latest_tick.connected
    };

    if can_serve_immediately {
        let initial = state.filter_and_sort_conns(&query);
        let _ = on_event.send(initial);
        if let Some(previous) = state.conn_subs.write().insert(
            id,
            ConnViewSub {
                query,
                sink: on_event,
            },
        ) {
            previous.sink.close();
        }
    } else {
        if let Some(previous) = state.conn_subs.write().insert(
            id,
            ConnViewSub {
                query,
                sink: on_event,
            },
        ) {
            previous.sink.close();
        }
        state.conn_snapshot_notify.notify_one();
    }
    id
}

pub fn subscribe_system_monitor(
    state: &AppState,
    explicit_sub_id: Option<u64>,
    on_event: StreamSink<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    if !state.monitor.is_visible() {
        return Err("hidden".into());
    }
    let id = explicit_sub_id
        .filter(|&id| id != 0)
        .unwrap_or_else(|| state.next_sub_id.fetch_add(1, Ordering::Relaxed));
    state.monitor.subscribe(id, on_event)
}

pub fn unsubscribe_stream(state: &AppState, sub_id: u64) -> bool {
    let mut removed = state.monitor.unsubscribe(sub_id);
    if let Some(sink) = state.wave_subs.write().remove(&sub_id) {
        sink.close();
        removed = true;
    }
    if let Some(sub) = state.conn_subs.write().remove(&sub_id) {
        sub.sink.close();
        removed = true;
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::compute_wave_history_end_ts;
    use crate::state::RealtimeWaveTick;

    #[test]
    fn wave_history_end_ts_handles_live_cold_start_paused_and_stale() {
        let now = 1_700_005_000i64;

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

        let cold = RealtimeWaveTick::default();
        assert_eq!(compute_wave_history_end_ts(&cold, false, now), now - 1);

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
