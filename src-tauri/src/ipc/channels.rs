use crate::collector::closed_ring::{ConnViewQuery, LiveConnItem};
use crate::state::{AppState, ConnViewSub, RealtimeWaveTick};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::State;

#[tauri::command]
pub fn subscribe_realtime_wave(
    state: State<'_, Arc<AppState>>,
    on_event: Channel<RealtimeWaveTick>,
) -> u64 {
    let id = state.next_sub_id.fetch_add(1, Ordering::Relaxed);
    let initial = state.runtime.read().latest_tick.clone();
    let _ = on_event.send(initial);
    state.wave_subs.write().insert(id, on_event);
    // Flush any minute buckets buffered during headless 30s batching as soon as UI subscribes
    state.trigger_flush_async();
    id
}

#[tauri::command]
pub fn subscribe_connections_view(
    state: State<'_, Arc<AppState>>,
    query: ConnViewQuery,
    on_event: Channel<Vec<LiveConnItem>>,
) -> u64 {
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
    id
}

#[tauri::command]
pub fn unsubscribe_stream(state: State<'_, Arc<AppState>>, sub_id: u64) {
    state.wave_subs.write().remove(&sub_id);
    state.conn_subs.write().remove(&sub_id);
}
