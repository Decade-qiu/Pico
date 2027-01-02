use crate::error::{classify_core_error, encode_error_payload, PicoStatus};
use crate::events::CallbackGate;
use crate::lifecycle::get_instance;
use crate::request::copy_input_bytes;
use parking_lot::{Condvar, Mutex};
use pico_core::collector::closed_ring::{ConnViewQuery, LiveConnItem};
use pico_core::runtime::host::StreamSink;
use pico_core::runtime::shutdown::ShutdownPhase;
use pico_core::state::RealtimeWaveTick;
use rustc_hash::FxHashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicoRoutingMode {
    Unknown = 0,
    Rule = 1,
    Direct = 2,
    Global = 3,
}

impl PicoRoutingMode {
    pub fn from_str_mode(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "rule" => Self::Rule,
            "direct" => Self::Direct,
            "global" => Self::Global,
            _ => Self::Unknown,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PicoWaveTickV1 {
    pub ts: i64,
    pub up_rate: u64,
    pub down_rate: u64,
    pub today_proxy_up: u64,
    pub today_proxy_down: u64,
    pub today_direct_up: u64,
    pub today_direct_down: u64,
    pub active_conns: u64,
    pub core_memory_bytes: u64,
    pub connected: u8,
    pub backend_mode: u8,
    pub find_process_off: u8,
    pub _reserved: [u8; 5],
}

impl From<&RealtimeWaveTick> for PicoWaveTickV1 {
    fn from(tick: &RealtimeWaveTick) -> Self {
        Self {
            ts: tick.ts,
            up_rate: tick.up_rate,
            down_rate: tick.down_rate,
            today_proxy_up: tick.today_proxy_up,
            today_proxy_down: tick.today_proxy_down,
            today_direct_up: tick.today_direct_up,
            today_direct_down: tick.today_direct_down,
            active_conns: tick.active_conns as u64,
            core_memory_bytes: tick.core_memory_bytes,
            connected: u8::from(tick.connected),
            backend_mode: PicoRoutingMode::from_str_mode(&tick.backend_mode) as u8,
            find_process_off: u8::from(tick.find_process_off),
            _reserved: [0u8; 5],
        }
    }
}

pub type PicoStreamInitCallback = Option<
    extern "C" fn(handle: u64, sub_id: u64, status: i32, json_ptr: *const u8, json_len: usize),
>;
pub type PicoWaveTickCallback =
    Option<extern "C" fn(handle: u64, sub_id: u64, tick: PicoWaveTickV1)>;
pub type PicoJsonStreamCallback =
    Option<extern "C" fn(handle: u64, sub_id: u64, json_ptr: *const u8, json_len: usize)>;
pub type PicoStreamEndCallback = Option<
    extern "C" fn(handle: u64, sub_id: u64, status: i32, reason_ptr: *const u8, reason_len: usize),
>;

/// Per-subscription concurrency gate ensuring every in-flight frame / init callback
/// finishes returning BEFORE the single terminal `end_cb` is invoked.
#[derive(Default)]
struct SubGateInner {
    closed: bool,
    in_flight: usize,
    end_sent: bool,
}

#[derive(Default)]
pub struct SubGate {
    inner: Mutex<SubGateInner>,
    cv: Condvar,
}

struct SubLease {
    gate: Arc<SubGate>,
}

impl Drop for SubLease {
    fn drop(&mut self) {
        let mut guard = self.gate.inner.lock();
        guard.in_flight = guard.in_flight.saturating_sub(1);
        if guard.in_flight == 0 {
            self.gate.cv.notify_all();
        }
    }
}

impl SubGate {
    fn try_enter(self: &Arc<Self>) -> Option<SubLease> {
        let mut guard = self.inner.lock();
        if guard.closed {
            return None;
        }
        guard.in_flight += 1;
        Some(SubLease {
            gate: Arc::clone(self),
        })
    }

    fn is_closed(&self) -> bool {
        self.inner.lock().closed
    }

    fn mark_closed(&self) {
        self.inner.lock().closed = true;
    }

    /// Close admission, wait until every in-flight frame/init callback for this subscription
    /// has returned, and claim exclusive permission to fire `end_cb` once.
    fn close_drain_and_claim_end(&self) -> bool {
        let mut guard = self.inner.lock();
        guard.closed = true;
        while guard.in_flight > 0 {
            self.cv.wait(&mut guard);
        }
        if guard.end_sent {
            return false;
        }
        guard.end_sent = true;
        true
    }
}

struct StreamEntry {
    sub_gate: Arc<SubGate>,
    end_cb: extern "C" fn(u64, u64, i32, *const u8, usize),
}

#[derive(Default)]
struct StreamRegistryState {
    admission_closed: bool,
    active: FxHashMap<u64, StreamEntry>,
    /// Number of subscriptions removed from `active` whose in-flight callback drain
    /// and terminal `end_cb` invocation are still executing.
    closing_in_flight: usize,
}

#[derive(Default)]
pub struct StreamRegistry {
    state: Mutex<StreamRegistryState>,
    drained: Condvar,
}

struct ClosingGuard<'a> {
    registry: &'a StreamRegistry,
}

impl Drop for ClosingGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self.registry.state.lock();
        guard.closing_in_flight = guard.closing_in_flight.saturating_sub(1);
        if guard.closing_in_flight == 0 {
            self.registry.drained.notify_all();
        }
    }
}

impl StreamRegistry {
    fn register(
        &self,
        sub_id: u64,
        shutdown_phase: ShutdownPhase,
        end_cb: extern "C" fn(u64, u64, i32, *const u8, usize),
    ) -> Result<Arc<SubGate>, PicoStatus> {
        let mut guard = self.state.lock();
        if guard.admission_closed || shutdown_phase != ShutdownPhase::Running {
            return Err(PicoStatus::ShuttingDown);
        }
        if guard.active.contains_key(&sub_id) {
            return Err(PicoStatus::InvalidArg);
        }
        let sub_gate = Arc::new(SubGate::default());
        guard.active.insert(
            sub_id,
            StreamEntry {
                sub_gate: Arc::clone(&sub_gate),
                end_cb,
            },
        );
        Ok(sub_gate)
    }

    pub fn mark_closing(&self, sub_id: u64) {
        if let Some(entry) = self.state.lock().active.get(&sub_id) {
            entry.sub_gate.mark_closed();
        }
    }

    /// Close admission for `sub_id`, drain all in-flight frame callbacks for this subscription,
    /// invoke `end_cb` exactly once, and keep this subscription accounted for in `closing_in_flight`
    /// until `end_cb` returns so concurrent shutdown/destroy always awaits completion.
    pub fn notify_end_blocking(
        &self,
        gate: &Arc<CallbackGate>,
        handle: u64,
        sub_id: u64,
        status: PicoStatus,
        reason: &str,
    ) {
        let entry = {
            let mut guard = self.state.lock();
            let Some(entry) = guard.active.remove(&sub_id) else {
                return;
            };
            entry.sub_gate.mark_closed();
            guard.closing_in_flight += 1;
            entry
        };
        let _closing_guard = ClosingGuard { registry: self };
        if !entry.sub_gate.close_drain_and_claim_end() {
            return;
        }
        invoke_end_cb(gate, entry.end_cb, handle, sub_id, status, reason);
    }

    /// Close stream admission permanently, drain every active subscription's in-flight callbacks,
    /// deliver each subscription's terminal end callback once, and wait until all concurrently
    /// closing subscriptions (e.g. racing `pico_unsubscribe`) have finished returning from `end_cb`.
    pub fn close_all_blocking(&self, gate: &Arc<CallbackGate>, handle: u64, reason: &str) {
        let entries: Vec<(u64, StreamEntry)> = {
            let mut guard = self.state.lock();
            guard.admission_closed = true;
            for entry in guard.active.values() {
                entry.sub_gate.mark_closed();
            }
            let drained: Vec<(u64, StreamEntry)> = guard.active.drain().collect();
            guard.closing_in_flight += drained.len();
            drained
        };
        for (sub_id, entry) in entries {
            let _closing_guard = ClosingGuard { registry: self };
            if entry.sub_gate.close_drain_and_claim_end() {
                invoke_end_cb(gate, entry.end_cb, handle, sub_id, PicoStatus::Ok, reason);
            }
        }
        let mut guard = self.state.lock();
        while guard.closing_in_flight > 0 {
            self.drained.wait(&mut guard);
        }
    }

    pub fn active_count(&self) -> usize {
        let guard = self.state.lock();
        guard.active.len() + guard.closing_in_flight
    }
}

fn invoke_end_cb(
    gate: &Arc<CallbackGate>,
    cb: extern "C" fn(u64, u64, i32, *const u8, usize),
    handle: u64,
    sub_id: u64,
    status: PicoStatus,
    reason: &str,
) {
    let Some(_lease) = gate.try_enter() else {
        return;
    };
    let bytes = reason.as_bytes();
    let ptr = if bytes.is_empty() {
        std::ptr::null()
    } else {
        bytes.as_ptr()
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        cb(handle, sub_id, status.as_i32(), ptr, bytes.len());
    }));
}

fn invoke_init_cb(
    gate: &Arc<CallbackGate>,
    sub_gate: &Arc<SubGate>,
    cb: extern "C" fn(u64, u64, i32, *const u8, usize),
    handle: u64,
    sub_id: u64,
    status: PicoStatus,
    json: &[u8],
) {
    let Some(_sub_lease) = sub_gate.try_enter() else {
        return;
    };
    let Some(_lease) = gate.try_enter() else {
        return;
    };
    let ptr = if json.is_empty() {
        std::ptr::null()
    } else {
        json.as_ptr()
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        cb(handle, sub_id, status.as_i32(), ptr, json.len());
    }));
}

#[no_mangle]
pub extern "C" fn pico_subscribe_wave(
    handle: u64,
    sub_id: u64,
    include_history: bool,
    init_cb: PicoStreamInitCallback,
    tick_cb: PicoWaveTickCallback,
    end_cb: PicoStreamEndCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || sub_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let (Some(init_cb), Some(tick_cb), Some(end_cb)) = (init_cb, tick_cb, end_cb) else {
            return PicoStatus::InvalidArg.as_i32();
        };
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        let sub_gate = match slot
            .streams
            .register(sub_id, slot.core.shutdown_phase(), end_cb)
        {
            Ok(g) => g,
            Err(st) => return st.as_i32(),
        };

        let gate_tick = Arc::clone(&slot.gate);
        let sub_gate_tick = Arc::clone(&sub_gate);
        let slot_close = Arc::clone(&slot);

        let sink = StreamSink::with_close(
            move |tick: RealtimeWaveTick| {
                let Some(_sub_lease) = sub_gate_tick.try_enter() else {
                    return false;
                };
                let Some(_lease) = gate_tick.try_enter() else {
                    return false;
                };
                let c_tick = PicoWaveTickV1::from(&tick);
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    tick_cb(handle, sub_id, c_tick);
                }));
                true
            },
            move || {
                let slot_bg = Arc::clone(&slot_close);
                slot_close.core.runtime_handle().spawn_blocking(move || {
                    slot_bg.streams.notify_end_blocking(
                        &slot_bg.gate,
                        handle,
                        sub_id,
                        PicoStatus::Ok,
                        "closed",
                    );
                });
            },
        );

        let slot_run = Arc::clone(&slot);
        slot.core.runtime_handle().spawn(async move {
            let init = pico_core::streams::subscribe_realtime_wave(
                &slot_run.core.state,
                Some(sub_id),
                sink,
                Some(include_history),
            );
            if sub_gate.is_closed() {
                pico_core::streams::unsubscribe_stream(&slot_run.core.state, sub_id);
                let slot_end = Arc::clone(&slot_run);
                let _ = tokio::task::spawn_blocking(move || {
                    slot_end.streams.notify_end_blocking(
                        &slot_end.gate,
                        handle,
                        sub_id,
                        PicoStatus::Cancelled,
                        "unsubscribed",
                    );
                })
                .await;
                return;
            }
            if let Ok(bytes) = serde_json::to_vec(&init) {
                invoke_init_cb(
                    &slot_run.gate,
                    &sub_gate,
                    init_cb,
                    handle,
                    sub_id,
                    PicoStatus::Ok,
                    &bytes,
                );
            }
            if sub_gate.is_closed() {
                pico_core::streams::unsubscribe_stream(&slot_run.core.state, sub_id);
                let slot_end = Arc::clone(&slot_run);
                let _ = tokio::task::spawn_blocking(move || {
                    slot_end.streams.notify_end_blocking(
                        &slot_end.gate,
                        handle,
                        sub_id,
                        PicoStatus::Cancelled,
                        "unsubscribed",
                    );
                })
                .await;
            }
        });

        PicoStatus::Accepted.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn pico_subscribe_conns(
    handle: u64,
    sub_id: u64,
    query_json_ptr: *const u8,
    query_json_len: usize,
    frame_cb: PicoJsonStreamCallback,
    end_cb: PicoStreamEndCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || sub_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let (Some(frame_cb), Some(end_cb)) = (frame_cb, end_cb) else {
            return PicoStatus::InvalidArg.as_i32();
        };
        let bytes = match unsafe { copy_input_bytes(query_json_ptr, query_json_len) } {
            Ok(b) => b,
            Err(status) => return status.as_i32(),
        };
        let Ok(query) = serde_json::from_slice::<ConnViewQuery>(&bytes) else {
            return PicoStatus::InvalidArg.as_i32();
        };
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        let sub_gate = match slot
            .streams
            .register(sub_id, slot.core.shutdown_phase(), end_cb)
        {
            Ok(g) => g,
            Err(st) => return st.as_i32(),
        };

        let gate_frame = Arc::clone(&slot.gate);
        let sub_gate_frame = Arc::clone(&sub_gate);
        let slot_close = Arc::clone(&slot);

        let sink = StreamSink::with_close(
            move |items: Vec<LiveConnItem>| {
                let Some(_sub_lease) = sub_gate_frame.try_enter() else {
                    return false;
                };
                let Some(_lease) = gate_frame.try_enter() else {
                    return false;
                };
                let Ok(payload) = serde_json::to_vec(&items) else {
                    return true;
                };
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    frame_cb(handle, sub_id, payload.as_ptr(), payload.len());
                }));
                true
            },
            move || {
                let slot_bg = Arc::clone(&slot_close);
                slot_close.core.runtime_handle().spawn_blocking(move || {
                    slot_bg.streams.notify_end_blocking(
                        &slot_bg.gate,
                        handle,
                        sub_id,
                        PicoStatus::Ok,
                        "closed",
                    );
                });
            },
        );

        let slot_run = Arc::clone(&slot);
        slot.core.runtime_handle().spawn(async move {
            if sub_gate.is_closed() {
                let slot_end = Arc::clone(&slot_run);
                let _ = tokio::task::spawn_blocking(move || {
                    slot_end.streams.notify_end_blocking(
                        &slot_end.gate,
                        handle,
                        sub_id,
                        PicoStatus::Cancelled,
                        "unsubscribed",
                    );
                })
                .await;
                return;
            }
            pico_core::streams::subscribe_connections_view(
                &slot_run.core.state,
                Some(sub_id),
                query,
                sink,
            );
            if sub_gate.is_closed() {
                pico_core::streams::unsubscribe_stream(&slot_run.core.state, sub_id);
                let slot_end = Arc::clone(&slot_run);
                let _ = tokio::task::spawn_blocking(move || {
                    slot_end.streams.notify_end_blocking(
                        &slot_end.gate,
                        handle,
                        sub_id,
                        PicoStatus::Cancelled,
                        "unsubscribed",
                    );
                })
                .await;
            }
        });

        PicoStatus::Accepted.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_subscribe_monitor(
    handle: u64,
    sub_id: u64,
    init_cb: PicoStreamInitCallback,
    frame_cb: PicoJsonStreamCallback,
    end_cb: PicoStreamEndCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || sub_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let (Some(init_cb), Some(frame_cb), Some(end_cb)) = (init_cb, frame_cb, end_cb) else {
            return PicoStatus::InvalidArg.as_i32();
        };
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        let sub_gate = match slot
            .streams
            .register(sub_id, slot.core.shutdown_phase(), end_cb)
        {
            Ok(g) => g,
            Err(st) => return st.as_i32(),
        };

        let gate_frame = Arc::clone(&slot.gate);
        let sub_gate_frame = Arc::clone(&sub_gate);
        let slot_close = Arc::clone(&slot);

        let sink = StreamSink::with_close(
            move |val: serde_json::Value| {
                let Some(_sub_lease) = sub_gate_frame.try_enter() else {
                    return false;
                };
                let Some(_lease) = gate_frame.try_enter() else {
                    return false;
                };
                let Ok(payload) = serde_json::to_vec(&val) else {
                    return true;
                };
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    frame_cb(handle, sub_id, payload.as_ptr(), payload.len());
                }));
                true
            },
            move || {
                let slot_bg = Arc::clone(&slot_close);
                slot_close.core.runtime_handle().spawn_blocking(move || {
                    slot_bg.streams.notify_end_blocking(
                        &slot_bg.gate,
                        handle,
                        sub_id,
                        PicoStatus::Ok,
                        "closed",
                    );
                });
            },
        );

        let slot_run = Arc::clone(&slot);
        slot.core.runtime_handle().spawn(async move {
            if sub_gate.is_closed() {
                let slot_end = Arc::clone(&slot_run);
                let _ = tokio::task::spawn_blocking(move || {
                    slot_end.streams.notify_end_blocking(
                        &slot_end.gate,
                        handle,
                        sub_id,
                        PicoStatus::Cancelled,
                        "unsubscribed",
                    );
                })
                .await;
                return;
            }
            match pico_core::streams::subscribe_system_monitor(
                &slot_run.core.state,
                Some(sub_id),
                sink,
            ) {
                Ok(init_val) => {
                    if let Ok(bytes) = serde_json::to_vec(&init_val) {
                        invoke_init_cb(
                            &slot_run.gate,
                            &sub_gate,
                            init_cb,
                            handle,
                            sub_id,
                            PicoStatus::Ok,
                            &bytes,
                        );
                    }
                    if sub_gate.is_closed() {
                        pico_core::streams::unsubscribe_stream(&slot_run.core.state, sub_id);
                        let slot_end = Arc::clone(&slot_run);
                        let _ = tokio::task::spawn_blocking(move || {
                            slot_end.streams.notify_end_blocking(
                                &slot_end.gate,
                                handle,
                                sub_id,
                                PicoStatus::Cancelled,
                                "unsubscribed",
                            );
                        })
                        .await;
                    }
                }
                Err(err) => {
                    let (status, code) = classify_core_error(&err);
                    let bytes = encode_error_payload(status, &code);
                    invoke_init_cb(
                        &slot_run.gate,
                        &sub_gate,
                        init_cb,
                        handle,
                        sub_id,
                        status,
                        &bytes,
                    );
                    let slot_end = Arc::clone(&slot_run);
                    let _ = tokio::task::spawn_blocking(move || {
                        slot_end.streams.notify_end_blocking(
                            &slot_end.gate,
                            handle,
                            sub_id,
                            status,
                            &code,
                        );
                    })
                    .await;
                }
            }
        });

        PicoStatus::Accepted.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_unsubscribe(handle: u64, sub_id: u64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || sub_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        slot.streams.mark_closing(sub_id);
        let slot_run = Arc::clone(&slot);
        slot.core.runtime_handle().spawn_blocking(move || {
            pico_core::streams::unsubscribe_stream(&slot_run.core.state, sub_id);
            slot_run.streams.notify_end_blocking(
                &slot_run.gate,
                handle,
                sub_id,
                PicoStatus::Ok,
                "unsubscribed",
            );
        });
        PicoStatus::Ok.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}
