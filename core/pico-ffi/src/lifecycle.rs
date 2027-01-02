use crate::error::{classify_core_error, encode_error_payload, PicoStatus};
use crate::events::{make_host_event_sink, CallbackGate, PicoHostEventCallback};
use crate::request::{copy_input_bytes, RequestRegistry};
use crate::streams::StreamRegistry;
use parking_lot::Mutex;
use pico_core::api;
use pico_core::config::AppSettings;
use pico_core::core_manager::Status;
use pico_core::runtime::panel::PanelEvent;
use pico_core::runtime::policy::{RuntimeCapabilities, RuntimePolicyInput};
use pico_core::runtime::shutdown::ShutdownReason;
use pico_core::runtime::tray::TraySnapshot;
use pico_core::runtime::PicoCore;
use pico_core::sysproxy_mgr::SysProxyStatus;
use serde::{Deserialize, Serialize};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub const PICO_ABI_VERSION: u32 = 1;

/// Build-time embedded identity banner linked directly into `Pico` binary so bundle verification
/// can validate the exact embedded `pico-tun` CDHash and SHA-256 on both native and cross-arch builds.
#[used]
#[no_mangle]
pub static PICO_EMBEDDED_BUILD_IDENTITY: &str = pico_core::EMBEDDED_BUILD_IDENTITY;

pub type PicoInitResultCallback = Option<
    extern "C" fn(init_token: u64, status: i32, handle: u64, json_ptr: *const u8, json_len: usize),
>;

pub type PicoShutdownCallback = Option<
    extern "C" fn(handle: u64, round_id: u64, status: i32, json_ptr: *const u8, json_len: usize),
>;

pub struct InstanceSlot {
    pub handle: u64,
    pub is_test: bool,
    pub core: Arc<PicoCore>,
    pub gate: Arc<CallbackGate>,
    pub requests: RequestRegistry,
    pub streams: StreamRegistry,
    /// Owned multi-threaded Tokio runtime destroyed outside the runtime on `pico_destroy`.
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static ACTIVE_INSTANCE: Mutex<Option<Arc<InstanceSlot>>> = Mutex::new(None);

pub fn get_instance(handle: u64) -> Option<Arc<InstanceSlot>> {
    if handle == 0 {
        return None;
    }
    ACTIVE_INSTANCE
        .lock()
        .as_ref()
        .filter(|slot| slot.handle == handle)
        .cloned()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitConfigInput {
    production_root: String,
    #[serde(default)]
    override_data_dir: Option<String>,
    bundle_geo_dir: String,
    #[serde(default)]
    is_dev_host: bool,
    #[serde(default)]
    is_test: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitResultPayload {
    handle: u64,
    abi_version: u32,
    data_root: String,
    capabilities: RuntimeCapabilities,
    settings: AppSettings,
    core_status: Status,
    sysproxy_status: SysProxyStatus,
    tray_snapshot: TraySnapshot,
}

fn invoke_init_result(
    cb: PicoInitResultCallback,
    init_token: u64,
    status: PicoStatus,
    handle: u64,
    payload: &[u8],
) {
    if let Some(callback) = cb {
        let ptr = if payload.is_empty() {
            std::ptr::null()
        } else {
            payload.as_ptr()
        };
        let _ = catch_unwind(AssertUnwindSafe(|| {
            callback(init_token, status.as_i32(), handle, ptr, payload.len());
        }));
    }
}

#[no_mangle]
pub extern "C" fn pico_abi_version() -> u32 {
    // Keep the embedded build identity banner alive even under aggressive Release dead-stripping.
    let banner = std::hint::black_box(PICO_EMBEDDED_BUILD_IDENTITY.as_bytes());
    if banner.starts_with(b"PICO_BUILD_IDENTITY_V1|") {
        PICO_ABI_VERSION
    } else {
        0
    }
}

/// Read-only link probe exercising pico-core, SQLite (rusqlite), and macOS native bindings.
#[no_mangle]
pub extern "C" fn pico_core_link_probe() -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let mut settings = pico_core::config::AppSettings {
            appearance_mode: "invalid".into(),
            ..Default::default()
        };
        pico_core::appearance::normalize_settings(&mut settings);
        if settings.appearance_mode != "system" {
            return -1;
        }
        let validation = api::validate_custom_range(api::ValidateCustomRangeParams {
            start_date: "2099-01-01".into(),
            start_time: None,
            start_utc_offset_sec: None,
            end_date: "2099-01-02".into(),
            end_time: None,
            end_utc_offset_sec: None,
            anchor_ts: Some(1_798_308_000),
        });
        if validation.ok || validation.error_code.as_deref() != Some("future_start") {
            return -2;
        }
        let _levels = pico_core::system_monitor::platform::levels();
        let conn = match pico_core::db::open_in_memory_for_probe() {
            Ok(c) => c,
            Err(_) => return -3,
        };
        drop(conn);
        0
    }))
    .unwrap_or(-99)
}

#[no_mangle]
pub extern "C" fn pico_run_script_worker_stdio() -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        pico_core::run_script_worker_stdio();
        0
    }))
    .unwrap_or(1)
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn pico_init(
    init_token: u64,
    config_json_ptr: *const u8,
    config_json_len: usize,
    event_cb: PicoHostEventCallback,
    init_cb: PicoInitResultCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if init_token == 0 || init_cb.is_none() {
            return PicoStatus::InvalidArg.as_i32();
        }
        let bytes = match unsafe { copy_input_bytes(config_json_ptr, config_json_len) } {
            Ok(b) => b,
            Err(status) => {
                let err = encode_error_payload(status, "invalid_arg");
                invoke_init_result(init_cb, init_token, status, 0, &err);
                return status.as_i32();
            }
        };
        let cfg = match serde_json::from_slice::<InitConfigInput>(&bytes) {
            Ok(c) => c,
            Err(_) => {
                let err = encode_error_payload(PicoStatus::InvalidArg, "invalid_init_json");
                invoke_init_result(init_cb, init_token, PicoStatus::InvalidArg, 0, &err);
                return PicoStatus::InvalidArg.as_i32();
            }
        };

        let mut active = ACTIVE_INSTANCE.lock();
        if active.is_some() {
            let err = encode_error_payload(PicoStatus::AlreadyInitialized, "already_initialized");
            invoke_init_result(init_cb, init_token, PicoStatus::AlreadyInitialized, 0, &err);
            return PicoStatus::AlreadyInitialized.as_i32();
        }

        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("pico-core-rt")
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(_) => {
                let err = encode_error_payload(PicoStatus::RuntimeError, "tokio_init_failed");
                invoke_init_result(init_cb, init_token, PicoStatus::RuntimeError, 0, &err);
                return PicoStatus::RuntimeError.as_i32();
            }
        };

        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let gate = Arc::new(CallbackGate::default());
        let host_sink = make_host_event_sink(handle, event_cb, Arc::clone(&gate));

        let env_dir = std::env::var_os("PICO_DATA_DIR").map(PathBuf::from);
        let ffi_dir = cfg.override_data_dir.map(PathBuf::from);
        let policy_input = RuntimePolicyInput {
            production_root: PathBuf::from(cfg.production_root),
            env_data_dir: env_dir,
            ffi_data_dir: ffi_dir,
            is_debug: cfg!(debug_assertions),
            is_test: cfg.is_test || cfg!(test),
            is_dev_host: cfg.is_dev_host,
        };

        let core = match PicoCore::init(
            policy_input,
            runtime.handle().clone(),
            PathBuf::from(cfg.bundle_geo_dir),
            host_sink,
        ) {
            Ok(core) => core,
            Err(err_str) => {
                drop(runtime);
                let (status, code) = classify_core_error(&err_str);
                let err = encode_error_payload(status, &code);
                invoke_init_result(init_cb, init_token, status, 0, &err);
                return status.as_i32();
            }
        };

        let init_payload = InitResultPayload {
            handle,
            abi_version: PICO_ABI_VERSION,
            data_root: core.policy.data_root.to_string_lossy().into_owned(),
            capabilities: core.policy.capabilities.clone(),
            settings: api::get_settings(&core.state).unwrap_or_default(),
            core_status: core.state.core.status(),
            sysproxy_status: core.state.sysproxy.status(),
            tray_snapshot: core.tray_snapshot(),
        };

        let slot = Arc::new(InstanceSlot {
            handle,
            is_test: cfg.is_test || cfg!(test),
            core,
            gate,
            requests: RequestRegistry::default(),
            streams: StreamRegistry::default(),
            runtime: Mutex::new(Some(runtime)),
        });
        *active = Some(slot);
        drop(active);

        let payload_bytes = serde_json::to_vec(&init_payload).unwrap_or_default();
        invoke_init_result(init_cb, init_token, PicoStatus::Ok, handle, &payload_bytes);
        PicoStatus::Ok.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_start_background(handle: u64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        match slot.core.start_background() {
            Ok(()) => PicoStatus::Ok.as_i32(),
            Err(err) => classify_core_error(&err).0.as_i32(),
        }
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_cancel(handle: u64, request_id: u64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || request_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        let _ = slot.requests.cancel(request_id);
        PicoStatus::Ok.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_set_panel_state(
    handle: u64,
    window_generation: u64,
    action_seq: u64,
    event_kind: u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        let event = match event_kind {
            0 => PanelEvent::Foreground,
            1 => PanelEvent::Blur,
            2 => PanelEvent::Hide,
            3 => PanelEvent::Close,
            4 => PanelEvent::Wake,
            _ => return PicoStatus::InvalidArg.as_i32(),
        };
        slot.core
            .set_panel_state(window_generation, action_seq, event);
        PicoStatus::Ok.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_notify_system_wake(handle: u64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        slot.core.notify_wake();
        PicoStatus::Ok.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

#[no_mangle]
pub extern "C" fn pico_begin_graceful_shutdown(
    handle: u64,
    round_id: u64,
    reason: u32,
    cb: PicoShutdownCallback,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 || round_id == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let Some(callback) = cb else {
            return PicoStatus::InvalidArg.as_i32();
        };
        let shutdown_reason = match reason {
            0 => ShutdownReason::UserQuit,
            1 => ShutdownReason::Restart,
            2 => ShutdownReason::Update,
            3 => ShutdownReason::Signal,
            _ => return PicoStatus::InvalidArg.as_i32(),
        };
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };

        let slot_run = Arc::clone(&slot);
        slot.core.runtime_handle().spawn(async move {
            let outcome = slot_run.core.begin_graceful_shutdown(shutdown_reason).await;
            if matches!(
                outcome,
                pico_core::runtime::shutdown::ShutdownOutcome::Committed { .. }
            ) {
                slot_run.requests.close_admission_and_cancel_cancellable();
                let slot_streams = Arc::clone(&slot_run);
                let _ = tokio::task::spawn_blocking(move || {
                    slot_streams
                        .streams
                        .close_all_blocking(&slot_streams.gate, handle, "shutdown");
                })
                .await;
                // Drain every accepted write & terminal request callback to completion
                // before emitting the shutdown completion notification.
                slot_run.requests.wait_zero().await;
            }
            let json = serde_json::to_vec(&outcome).unwrap_or_default();
            if let Some(_lease) = slot_run.gate.try_enter() {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    callback(
                        handle,
                        round_id,
                        PicoStatus::Ok.as_i32(),
                        json.as_ptr(),
                        json.len(),
                    );
                }));
            }
        });
        PicoStatus::Accepted.as_i32()
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

/// Destroy the active core handle. Must be called outside any Rust callback or Tokio thread.
/// Drains all in-flight callbacks, shuts down the Tokio runtime, and releases the instance lock last.
#[no_mangle]
pub extern "C" fn pico_destroy(handle: u64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 {
            return PicoStatus::InvalidArg.as_i32();
        }
        let slot = {
            let mut guard = ACTIVE_INSTANCE.lock();
            let Some(current) = guard.as_ref() else {
                return PicoStatus::InvalidHandle.as_i32();
            };
            if current.handle != handle {
                return PicoStatus::InvalidHandle.as_i32();
            }
            if current.core.is_started()
                && current.core.shutdown_phase()
                    != pico_core::runtime::shutdown::ShutdownPhase::Stopped
            {
                return PicoStatus::ShutdownRequired.as_i32();
            }
            guard.take().unwrap()
        };

        slot.requests.close_admission_and_cancel_cancellable();
        slot.streams
            .close_all_blocking(&slot.gate, handle, "destroy");
        // Stop accepting new callbacks and wait for every in-flight callback to return.
        slot.gate.close_and_drain();

        // Drop Tokio runtime outside any runtime context so all blocking pool tasks
        // finish cleanly before the exclusive directory lock is released.
        if let Some(rt) = slot.runtime.lock().take() {
            drop(rt);
        }

        match slot.core.destroy() {
            Ok(()) => PicoStatus::Ok.as_i32(),
            Err(err) => classify_core_error(&err).0.as_i32(),
        }
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}

/// Read-only count of real OS system-proxy writes performed by the live macOS adapter.
/// Must stay strictly 0 across all debug, isolated, and automated test runs.
#[no_mangle]
pub extern "C" fn pico_real_os_write_count() -> u64 {
    pico_core::sysproxy_mgr::backend::real_os_write_count()
}

/// Read-only count of currently pending FFI business requests for this handle.
#[no_mangle]
pub extern "C" fn pico_pending_request_count(handle: u64) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        get_instance(handle)
            .map(|slot| slot.requests.pending_count() as u64)
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// Read-only count of active FFI stream subscriptions for this handle.
#[no_mangle]
pub extern "C" fn pico_active_stream_count(handle: u64) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        get_instance(handle)
            .map(|slot| slot.streams.active_count() as u64)
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// Strictly isolated test-only simulated fault injection.
/// Returns `InvalidArg` if the instance is not running in isolated simulated test mode.
/// kind: 1 = fail next simulated sysproxy write, 2 = fail next simulated TUN release on exit,
///       3 = enable simulated OS PAC, 4 = disable simulated OS PAC.
#[no_mangle]
pub extern "C" fn pico_inject_simulated_fault(handle: u64, kind: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(slot) = get_instance(handle) else {
            return PicoStatus::InvalidHandle.as_i32();
        };
        if !slot.is_test
            || !slot.core.policy.capabilities.isolated
            || !slot.core.policy.capabilities.simulated_sysproxy
        {
            return PicoStatus::InvalidArg.as_i32();
        }
        let ok = match kind {
            1 => slot
                .core
                .state
                .sysproxy
                .inject_simulated_fault("simulated_restore_failure"),
            2 => slot.core.state.core.set_simulated_tun_release_fault(true),
            3 => slot
                .core
                .state
                .sysproxy
                .set_simulated_pac(true, "http://127.0.0.1:8888/proxy.pac"),
            4 => slot.core.state.sysproxy.set_simulated_pac(false, ""),
            _ => false,
        };
        if ok {
            PicoStatus::Ok.as_i32()
        } else {
            PicoStatus::InvalidArg.as_i32()
        }
    }))
    .unwrap_or_else(|_| PicoStatus::InternalPanic.as_i32())
}
