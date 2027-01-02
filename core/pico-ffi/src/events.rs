use parking_lot::{Condvar, Mutex};
use pico_core::runtime::host::HostEvent;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

pub type PicoHostEventCallback =
    Option<extern "C" fn(handle: u64, json_ptr: *const u8, json_len: usize)>;

struct GateState {
    accepting: bool,
    in_flight: usize,
}

/// Tracks all in-flight C callbacks for a core instance so `pico_destroy` can
/// stop new deliveries and wait until every active callback has returned before
/// releasing the handle and directory lock.
pub struct CallbackGate {
    state: Mutex<GateState>,
    drained: Condvar,
}

impl Default for CallbackGate {
    fn default() -> Self {
        Self {
            state: Mutex::new(GateState {
                accepting: true,
                in_flight: 0,
            }),
            drained: Condvar::new(),
        }
    }
}

pub struct CallbackLease {
    gate: Arc<CallbackGate>,
}

impl Drop for CallbackLease {
    fn drop(&mut self) {
        let mut guard = self.gate.state.lock();
        guard.in_flight = guard.in_flight.saturating_sub(1);
        if !guard.accepting && guard.in_flight == 0 {
            self.gate.drained.notify_all();
        }
    }
}

impl CallbackGate {
    pub fn try_enter(self: &Arc<Self>) -> Option<CallbackLease> {
        let mut guard = self.state.lock();
        if !guard.accepting {
            return None;
        }
        guard.in_flight += 1;
        Some(CallbackLease {
            gate: Arc::clone(self),
        })
    }

    pub fn close_and_drain(&self) {
        let mut guard = self.state.lock();
        guard.accepting = false;
        while guard.in_flight > 0 {
            self.drained.wait(&mut guard);
        }
    }

    pub fn in_flight_count(&self) -> usize {
        self.state.lock().in_flight
    }
}

pub fn make_host_event_sink(
    handle: u64,
    cb: PicoHostEventCallback,
    gate: Arc<CallbackGate>,
) -> pico_core::runtime::host::HostEventSink {
    Arc::new(move |event: HostEvent| {
        let Some(callback) = cb else {
            return;
        };
        let Some(_lease) = gate.try_enter() else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec(&event) else {
            return;
        };
        let _ = catch_unwind(AssertUnwindSafe(|| {
            callback(handle, bytes.as_ptr(), bytes.len());
        }));
    })
}
