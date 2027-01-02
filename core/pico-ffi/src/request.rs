use crate::error::{classify_core_error, encode_error_payload, PicoStatus};
use crate::events::CallbackGate;
use crate::lifecycle::{get_instance, InstanceSlot};
use parking_lot::Mutex;
use pico_core::runtime::shutdown::ShutdownPhase;
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;
use tokio::task::AbortHandle;

pub type PicoRequestCallback = Option<
    extern "C" fn(
        handle: u64,
        request_id: u64,
        status: i32,
        code_ptr: *const u8,
        code_len: usize,
        payload_ptr: *const u8,
        payload_len: usize,
    ),
>;

struct PendingRequest {
    cancellable: bool,
    cancelled: Arc<AtomicBool>,
    abort: Option<AbortHandle>,
    /// True once a single owner has claimed terminal delivery (kept in map until callback returns).
    delivering: bool,
}

#[derive(Default)]
struct RegistryState {
    admission_closed: bool,
    pending: FxHashMap<u64, PendingRequest>,
}

#[derive(Default)]
pub struct RequestRegistry {
    state: Mutex<RegistryState>,
    drained: Notify,
}

/// RAII guard keeping a request entry present in `RequestRegistry` across serialization
/// and C callback execution so shutdown cannot complete before every accepted request's
/// terminal callback has actually returned.
pub(crate) struct DeliveryLease<'a> {
    registry: &'a RequestRegistry,
    request_id: u64,
}

impl Drop for DeliveryLease<'_> {
    fn drop(&mut self) {
        let mut guard = self.registry.state.lock();
        guard.pending.remove(&self.request_id);
        if guard.pending.is_empty() {
            self.registry.drained.notify_waiters();
        }
    }
}

impl RequestRegistry {
    /// Atomically validate admission state and register a request under a single lock.
    pub fn register(
        &self,
        request_id: u64,
        cancellable: bool,
        shutdown_phase: ShutdownPhase,
    ) -> Result<Arc<AtomicBool>, PicoStatus> {
        let mut guard = self.state.lock();
        if guard.admission_closed {
            return Err(PicoStatus::ShuttingDown);
        }
        match shutdown_phase {
            ShutdownPhase::Committed | ShutdownPhase::Stopped => {
                return Err(PicoStatus::ShuttingDown);
            }
            ShutdownPhase::Preparing if !cancellable => {
                return Err(PicoStatus::ShuttingDown);
            }
            _ => {}
        }
        if guard.pending.contains_key(&request_id) {
            return Err(PicoStatus::InvalidArg);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        guard.pending.insert(
            request_id,
            PendingRequest {
                cancellable,
                cancelled: Arc::clone(&cancelled),
                abort: None,
                delivering: false,
            },
        );
        Ok(cancelled)
    }

    /// Atomically stop accepting new requests and cancel all in-flight cancellable requests.
    /// Non-cancellable accepted writes keep running and drain cleanly via `wait_zero()`.
    pub fn close_admission_and_cancel_cancellable(&self) {
        let mut guard = self.state.lock();
        guard.admission_closed = true;
        for entry in guard.pending.values_mut() {
            if entry.cancellable && !entry.delivering {
                entry.cancelled.store(true, Ordering::SeqCst);
                if let Some(abort) = entry.abort.take() {
                    abort.abort();
                }
            }
        }
    }

    pub fn attach_abort(&self, request_id: u64, abort: AbortHandle) {
        let mut guard = self.state.lock();
        if let Some(entry) = guard.pending.get_mut(&request_id) {
            if entry.delivering {
                return;
            }
            if entry.cancelled.load(Ordering::Acquire) && entry.cancellable {
                abort.abort();
            } else {
                entry.abort = Some(abort);
            }
        }
    }

    /// Claim exclusive right to deliver the terminal callback for `request_id`.
    /// The entry remains counted as pending until the returned `DeliveryLease` drops
    /// AFTER the C callback has returned.
    pub(crate) fn claim_delivery(&self, request_id: u64) -> Option<DeliveryLease<'_>> {
        let mut guard = self.state.lock();
        let entry = guard.pending.get_mut(&request_id)?;
        if entry.delivering {
            return None;
        }
        entry.delivering = true;
        entry.abort = None;
        Some(DeliveryLease {
            registry: self,
            request_id,
        })
    }

    pub fn cancel(&self, request_id: u64) -> bool {
        let mut guard = self.state.lock();
        let Some(entry) = guard.pending.get_mut(&request_id) else {
            return false;
        };
        if entry.delivering {
            return false;
        }
        entry.cancelled.store(true, Ordering::SeqCst);
        if entry.cancellable {
            if let Some(abort) = entry.abort.take() {
                abort.abort();
            }
        }
        true
    }

    pub fn pending_count(&self) -> usize {
        self.state.lock().pending.len()
    }

    /// Wait until every accepted request has finished executing AND its terminal callback has returned.
    pub async fn wait_zero(&self) {
        loop {
            let notified = self.drained.notified();
            if self.state.lock().pending.is_empty() {
                return;
            }
            notified.await;
        }
    }
}

/// Validate and copy borrowed C input bytes before returning from FFI.
///
/// # Safety
/// If `len > 0`, `ptr` must point to at least `len` readable bytes for the duration of the call.
pub(crate) unsafe fn copy_input_bytes(ptr: *const u8, len: usize) -> Result<Vec<u8>, PicoStatus> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if ptr.is_null() {
        return Err(PicoStatus::InvalidArg);
    }
    if len > 64 * 1024 * 1024 {
        return Err(PicoStatus::InvalidArg);
    }
    Ok(std::slice::from_raw_parts(ptr, len).to_vec())
}

pub fn invoke_request_cb(
    gate: &Arc<CallbackGate>,
    cb: extern "C" fn(u64, u64, i32, *const u8, usize, *const u8, usize),
    handle: u64,
    request_id: u64,
    status: PicoStatus,
    code: &str,
    payload: &[u8],
) {
    let Some(_lease) = gate.try_enter() else {
        return;
    };
    let code_bytes = code.as_bytes();
    let code_ptr = if code_bytes.is_empty() {
        std::ptr::null()
    } else {
        code_bytes.as_ptr()
    };
    let payload_ptr = if payload.is_empty() {
        std::ptr::null()
    } else {
        payload.as_ptr()
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        cb(
            handle,
            request_id,
            status.as_i32(),
            code_ptr,
            code_bytes.len(),
            payload_ptr,
            payload.len(),
        );
    }));
}

fn finish_result<T: Serialize>(
    slot: &InstanceSlot,
    cb: extern "C" fn(u64, u64, i32, *const u8, usize, *const u8, usize),
    request_id: u64,
    res: Result<T, String>,
) {
    let Some(_delivery_lease) = slot.requests.claim_delivery(request_id) else {
        return;
    };
    match res {
        Ok(val) => match serde_json::to_vec(&val) {
            Ok(bytes) => invoke_request_cb(
                &slot.gate,
                cb,
                slot.handle,
                request_id,
                PicoStatus::Ok,
                "",
                &bytes,
            ),
            Err(_) => {
                let bytes = encode_error_payload(PicoStatus::RuntimeError, "serialize_failed");
                invoke_request_cb(
                    &slot.gate,
                    cb,
                    slot.handle,
                    request_id,
                    PicoStatus::RuntimeError,
                    "serialize_failed",
                    &bytes,
                );
            }
        },
        Err(err) => {
            let (status, code) = classify_core_error(&err);
            let bytes = encode_error_payload(status, &code);
            invoke_request_cb(
                &slot.gate,
                cb,
                slot.handle,
                request_id,
                status,
                &code,
                &bytes,
            );
        }
    }
}

/// Dispatch an async business request with guaranteed single terminal callback,
/// atomic admission closing, direct AbortHandle cancellation, and panic containment.
pub(crate) fn dispatch_async<T, F, Fut>(
    handle: u64,
    request_id: u64,
    input_ptr: *const u8,
    input_len: usize,
    cb: PicoRequestCallback,
    cancellable: bool,
    work: F,
) -> i32
where
    T: Serialize + Send + 'static,
    F: FnOnce(Arc<InstanceSlot>, Vec<u8>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
{
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || request_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let Some(callback) = cb else {
            return PicoStatus::InvalidArg.as_i32();
        };
        let input = match unsafe { copy_input_bytes(input_ptr, input_len) } {
            Ok(b) => b,
            Err(status) => return status.as_i32(),
        };
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        let cancelled =
            match slot
                .requests
                .register(request_id, cancellable, slot.core.shutdown_phase())
            {
                Ok(flag) => flag,
                Err(status) => return status.as_i32(),
            };

        let slot_run = Arc::clone(&slot);
        let slot_guard = Arc::clone(&slot);
        let cancelled_run = Arc::clone(&cancelled);
        let rt = slot.core.runtime_handle().clone();

        let inner = rt.spawn(async move {
            let fut = work(Arc::clone(&slot_run), input);
            let res = fut.await;
            if cancellable && cancelled_run.load(Ordering::Acquire) {
                if let Some(_delivery_lease) = slot_run.requests.claim_delivery(request_id) {
                    let bytes = encode_error_payload(PicoStatus::Cancelled, "cancelled");
                    invoke_request_cb(
                        &slot_run.gate,
                        callback,
                        slot_run.handle,
                        request_id,
                        PicoStatus::Cancelled,
                        "cancelled",
                        &bytes,
                    );
                }
                return;
            }
            finish_result(&slot_run, callback, request_id, res);
        });

        if cancellable {
            slot.requests.attach_abort(request_id, inner.abort_handle());
        }

        // Supervisor task guarantees exactly one terminal callback even on abort or async panic.
        rt.spawn(async move {
            match inner.await {
                Ok(()) => {}
                Err(join_err) => {
                    if let Some(_delivery_lease) = slot_guard.requests.claim_delivery(request_id) {
                        if join_err.is_cancelled() {
                            let bytes = encode_error_payload(PicoStatus::Cancelled, "cancelled");
                            invoke_request_cb(
                                &slot_guard.gate,
                                callback,
                                slot_guard.handle,
                                request_id,
                                PicoStatus::Cancelled,
                                "cancelled",
                                &bytes,
                            );
                        } else {
                            let bytes =
                                encode_error_payload(PicoStatus::InternalPanic, "internal_panic");
                            invoke_request_cb(
                                &slot_guard.gate,
                                callback,
                                slot_guard.handle,
                                request_id,
                                PicoStatus::InternalPanic,
                                "internal_panic",
                                &bytes,
                            );
                        }
                    }
                }
            }
        });

        PicoStatus::Accepted.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

/// Dispatch a fast synchronous core service on the Tokio runtime so callbacks
/// always follow the exact same async delivery contract and never block the caller thread.
pub(crate) fn dispatch_sync<T, F>(
    handle: u64,
    request_id: u64,
    input_ptr: *const u8,
    input_len: usize,
    cb: PicoRequestCallback,
    work: F,
) -> i32
where
    T: Serialize + Send + 'static,
    F: FnOnce(Arc<InstanceSlot>, Vec<u8>) -> Result<T, String> + Send + 'static,
{
    dispatch_async(
        handle,
        request_id,
        input_ptr,
        input_len,
        cb,
        true,
        move |slot, input| async move { work(slot, input) },
    )
}
