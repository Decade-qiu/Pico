#![cfg(target_os = "macos")]

pub mod api;
pub mod error;
pub mod events;
pub mod lifecycle;
pub mod request;
pub mod streams;

pub use api::*;
pub use lifecycle::*;
pub use streams::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::PicoStatus;
    use crate::streams::{PicoRoutingMode, PicoWaveTickV1};
    use parking_lot::Mutex;
    use std::mem::{align_of, offset_of, size_of};
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    static TEST_SERIAL: Mutex<()> = Mutex::new(());
    static INIT_RESULT: Mutex<Option<(u64, i32, u64, String)>> = Mutex::new(None);
    static REQ_RESULTS: Mutex<Vec<(u64, i32, String, String)>> = Mutex::new(Vec::new());
    static STREAM_ENDS: AtomicUsize = AtomicUsize::new(0);
    static WAVE_INITS: AtomicUsize = AtomicUsize::new(0);
    static HOST_EVENTS: AtomicUsize = AtomicUsize::new(0);
    static SHUTDOWN_TX: Mutex<Option<mpsc::Sender<(i32, String)>>> = Mutex::new(None);

    extern "C" fn on_init(token: u64, status: i32, handle: u64, ptr: *const u8, len: usize) {
        let json = if ptr.is_null() || len == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(ptr, len) }).into_owned()
        };
        *INIT_RESULT.lock() = Some((token, status, handle, json));
    }

    extern "C" fn on_host_event(_handle: u64, _ptr: *const u8, _len: usize) {
        HOST_EVENTS.fetch_add(1, Ordering::SeqCst);
    }

    extern "C" fn on_request(
        _handle: u64,
        req_id: u64,
        status: i32,
        code_ptr: *const u8,
        code_len: usize,
        payload_ptr: *const u8,
        payload_len: usize,
    ) {
        let code = if code_ptr.is_null() || code_len == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(code_ptr, code_len) })
                .into_owned()
        };
        let payload = if payload_ptr.is_null() || payload_len == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(payload_ptr, payload_len) })
                .into_owned()
        };
        REQ_RESULTS.lock().push((req_id, status, code, payload));
    }

    extern "C" fn on_stream_init(
        _handle: u64,
        _sub: u64,
        _status: i32,
        _ptr: *const u8,
        _len: usize,
    ) {
        WAVE_INITS.fetch_add(1, Ordering::SeqCst);
    }

    extern "C" fn on_wave_tick(_handle: u64, _sub: u64, _tick: PicoWaveTickV1) {}

    extern "C" fn on_stream_end(
        _handle: u64,
        _sub: u64,
        _status: i32,
        _ptr: *const u8,
        _len: usize,
    ) {
        STREAM_ENDS.fetch_add(1, Ordering::SeqCst);
    }

    extern "C" fn on_shutdown(_handle: u64, _round: u64, status: i32, ptr: *const u8, len: usize) {
        let json = if ptr.is_null() || len == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(ptr, len) }).into_owned()
        };
        if let Some(tx) = SHUTDOWN_TX.lock().take() {
            let _ = tx.send((status, json));
        }
    }

    #[test]
    fn wave_tick_v1_layout_matches_c_header() {
        assert_eq!(size_of::<PicoWaveTickV1>(), 80);
        assert_eq!(align_of::<PicoWaveTickV1>(), 8);
        assert_eq!(offset_of!(PicoWaveTickV1, ts), 0);
        assert_eq!(offset_of!(PicoWaveTickV1, up_rate), 8);
        assert_eq!(offset_of!(PicoWaveTickV1, down_rate), 16);
        assert_eq!(offset_of!(PicoWaveTickV1, today_proxy_up), 24);
        assert_eq!(offset_of!(PicoWaveTickV1, today_proxy_down), 32);
        assert_eq!(offset_of!(PicoWaveTickV1, today_direct_up), 40);
        assert_eq!(offset_of!(PicoWaveTickV1, today_direct_down), 48);
        assert_eq!(offset_of!(PicoWaveTickV1, active_conns), 56);
        assert_eq!(offset_of!(PicoWaveTickV1, core_memory_bytes), 64);
        assert_eq!(offset_of!(PicoWaveTickV1, connected), 72);
        assert_eq!(offset_of!(PicoWaveTickV1, backend_mode), 73);
        assert_eq!(offset_of!(PicoWaveTickV1, find_process_off), 74);

        // Verify > 2^53 byte preservation & unknown mode mapping
        let big = (1u64 << 55) + 123_456_789;
        let tick = pico_core::state::RealtimeWaveTick {
            ts: -42,
            up_rate: big,
            down_rate: u64::MAX - 1,
            today_proxy_up: big,
            today_proxy_down: big + 1,
            today_direct_up: 0,
            today_direct_down: 1,
            active_conns: 77,
            core_memory_bytes: big + 2,
            connected: true,
            backend_mode: "ExperimentalMode".into(),
            find_process_off: true,
        };
        let c = PicoWaveTickV1::from(&tick);
        assert_eq!(c.ts, -42);
        assert_eq!(c.up_rate, big);
        assert_eq!(c.down_rate, u64::MAX - 1);
        assert_eq!(c.backend_mode, PicoRoutingMode::Unknown as u8);
        assert_eq!(c.connected, 1);
        assert_eq!(c.find_process_off, 1);
    }

    #[test]
    fn c_header_declares_every_capability_symbol_in_matrix() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let header = std::fs::read_to_string(root.join("include/pico_ffi.h")).unwrap();
        let matrix: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("../../tests/fixtures/capability-matrix.json"))
                .unwrap(),
        )
        .unwrap();
        for entry in matrix["entries"].as_array().unwrap() {
            if let Some(sym) = entry["cSymbol"].as_str() {
                assert!(
                    header.contains(sym),
                    "pico_ffi.h missing C symbol '{sym}' for baseline '{}'",
                    entry["baseline"]
                );
            }
        }
    }

    #[test]
    fn ffi_lifecycle_requests_cancellation_panic_and_1000_stream_cycles() {
        let _lock = TEST_SERIAL.lock();
        *INIT_RESULT.lock() = None;
        REQ_RESULTS.lock().clear();
        STREAM_ENDS.store(0, Ordering::SeqCst);
        WAVE_INITS.store(0, Ordering::SeqCst);
        HOST_EVENTS.store(0, Ordering::SeqCst);

        let prod = tempfile::tempdir().unwrap();
        let dev = tempfile::tempdir().unwrap();
        let iso = dev.path().join("ffi-test-root");
        let geo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/geo");

        let init_cfg = serde_json::json!({
            "productionRoot": prod.path().to_string_lossy(),
            "overrideDataDir": iso.to_string_lossy(),
            "bundleGeoDir": geo.to_string_lossy(),
            "isDevHost": true,
            "isTest": true,
        });
        let cfg_bytes = serde_json::to_vec(&init_cfg).unwrap();
        let rc = pico_init(
            1,
            cfg_bytes.as_ptr(),
            cfg_bytes.len(),
            Some(on_host_event),
            Some(on_init),
        );
        assert_eq!(rc, PicoStatus::Ok.as_i32());
        let (tok, st, handle, init_json) = INIT_RESULT.lock().take().unwrap();
        assert_eq!(tok, 1);
        assert_eq!(st, PicoStatus::Ok.as_i32());
        assert_ne!(handle, 0);
        let parsed: serde_json::Value = serde_json::from_str(&init_json).unwrap();
        assert_eq!(parsed["capabilities"]["isolated"], true);
        assert_eq!(parsed["capabilities"]["simulatedSysproxy"], true);
        assert_eq!(parsed["capabilities"]["simulatedTun"], true);
        assert_eq!(parsed["capabilities"]["allowLoginItem"], false);

        // Second init while active -> AlreadyInitialized
        assert_eq!(
            pico_init(
                2,
                cfg_bytes.as_ptr(),
                cfg_bytes.len(),
                Some(on_host_event),
                Some(on_init),
            ),
            PicoStatus::AlreadyInitialized.as_i32()
        );

        assert_eq!(pico_start_background(handle), PicoStatus::Ok.as_i32());

        // Destroy before shutdown rejected
        assert_eq!(pico_destroy(handle), PicoStatus::ShutdownRequired.as_i32());

        // Sync rejection: invalid handle, invalid request_id, null pointer with nonzero len
        assert_eq!(
            pico_get_core_status(handle + 999, 10, std::ptr::null(), 0, Some(on_request)),
            PicoStatus::InvalidHandle.as_i32()
        );
        assert_eq!(
            pico_get_core_status(handle, 0, std::ptr::null(), 0, Some(on_request)),
            PicoStatus::InvalidArg.as_i32()
        );
        assert_eq!(
            pico_get_core_status(handle, 10, std::ptr::null(), 5, Some(on_request)),
            PicoStatus::InvalidArg.as_i32()
        );

        // Real core status & public settings queries + malformed JSON test
        assert_eq!(
            pico_get_core_status(handle, 101, std::ptr::null(), 0, Some(on_request)),
            PicoStatus::Accepted.as_i32()
        );
        assert_eq!(
            pico_get_settings(handle, 102, std::ptr::null(), 0, Some(on_request)),
            PicoStatus::Accepted.as_i32()
        );
        let bad_json = b"{broken";
        assert_eq!(
            pico_validate_custom_range(
                handle,
                103,
                bad_json.as_ptr(),
                bad_json.len(),
                Some(on_request)
            ),
            PicoStatus::Accepted.as_i32()
        );

        // Async panic containment: dispatch a panicking task through request::dispatch_async
        assert_eq!(
            request::dispatch_async::<(), _, _>(
                handle,
                104,
                std::ptr::null(),
                0,
                Some(on_request),
                true,
                |_slot, _bytes| async move {
                    panic!("simulated async panic across FFI boundary");
                },
            ),
            PicoStatus::Accepted.as_i32()
        );

        // Wait for all 4 request callbacks
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while REQ_RESULTS.lock().len() < 4 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let results = REQ_RESULTS.lock().clone();
        assert_eq!(results.len(), 4);
        let find = |id: u64| results.iter().find(|r| r.0 == id).unwrap();
        assert_eq!(find(101).1, PicoStatus::Ok.as_i32());
        assert_eq!(find(102).1, PicoStatus::Ok.as_i32());
        assert_eq!(find(103).1, PicoStatus::BusinessError.as_i32());
        assert_eq!(find(103).2, "invalid_json");
        assert_eq!(find(104).1, PicoStatus::InternalPanic.as_i32());
        assert_eq!(find(104).2, "internal_panic");

        // 1,000 rapid subscribe/unsubscribe wave cycles -> zero leaked subscriptions
        static SUB_COUNTER: AtomicU64 = AtomicU64::new(1000);
        for _ in 0..1000 {
            let sub_id = SUB_COUNTER.fetch_add(1, Ordering::Relaxed);
            assert_eq!(
                pico_subscribe_wave(
                    handle,
                    sub_id,
                    false,
                    Some(on_stream_init),
                    Some(on_wave_tick),
                    Some(on_stream_end),
                ),
                PicoStatus::Accepted.as_i32()
            );
            assert_eq!(pico_unsubscribe(handle, sub_id), PicoStatus::Ok.as_i32());
            // Duplicate unsubscribe is idempotent
            assert_eq!(pico_unsubscribe(handle, sub_id), PicoStatus::Ok.as_i32());
        }
        let end_deadline = std::time::Instant::now() + Duration::from_secs(10);
        while STREAM_ENDS.load(Ordering::SeqCst) < 1000 && std::time::Instant::now() < end_deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(STREAM_ENDS.load(Ordering::SeqCst), 1000);
        assert_eq!(
            lifecycle::get_instance(handle)
                .unwrap()
                .streams
                .active_count(),
            0
        );

        // Graceful shutdown -> Committed -> destroy -> invalid handle thereafter
        let (tx, rx) = mpsc::channel();
        *SHUTDOWN_TX.lock() = Some(tx);
        assert_eq!(
            pico_begin_graceful_shutdown(handle, 1, 0, Some(on_shutdown)),
            PicoStatus::Accepted.as_i32()
        );
        let (sh_status, sh_json) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(sh_status, PicoStatus::Ok.as_i32());
        let sh_val: serde_json::Value = serde_json::from_str(&sh_json).unwrap();
        assert_eq!(sh_val["outcome"], "committed");

        assert_eq!(pico_destroy(handle), PicoStatus::Ok.as_i32());
        assert_eq!(pico_destroy(handle), PicoStatus::InvalidHandle.as_i32());
        assert_eq!(
            pico_get_core_status(handle, 999, std::ptr::null(), 0, Some(on_request)),
            PicoStatus::InvalidHandle.as_i32()
        );
    }

    #[test]
    fn graceful_shutdown_drains_in_flight_non_cancellable_request_before_callback() {
        let _lock = TEST_SERIAL.lock();
        *INIT_RESULT.lock() = None;
        REQ_RESULTS.lock().clear();

        static WRITE_CB_DONE: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static SHUTDOWN_SAW_WRITE_DONE: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static SHUTDOWN_SAW_PENDING: AtomicU64 = AtomicU64::new(u64::MAX);

        WRITE_CB_DONE.store(false, Ordering::SeqCst);
        SHUTDOWN_SAW_WRITE_DONE.store(false, Ordering::SeqCst);
        SHUTDOWN_SAW_PENDING.store(u64::MAX, Ordering::SeqCst);

        extern "C" fn on_slow_write(
            _handle: u64,
            _req_id: u64,
            _status: i32,
            _code_ptr: *const u8,
            _code_len: usize,
            _payload_ptr: *const u8,
            _payload_len: usize,
        ) {
            std::thread::sleep(Duration::from_millis(80));
            WRITE_CB_DONE.store(true, Ordering::SeqCst);
        }

        extern "C" fn on_shutdown_check(
            handle: u64,
            _round: u64,
            status: i32,
            ptr: *const u8,
            len: usize,
        ) {
            SHUTDOWN_SAW_WRITE_DONE.store(WRITE_CB_DONE.load(Ordering::SeqCst), Ordering::SeqCst);
            SHUTDOWN_SAW_PENDING.store(pico_pending_request_count(handle), Ordering::SeqCst);
            on_shutdown(handle, _round, status, ptr, len);
        }

        let prod = tempfile::tempdir().unwrap();
        let dev = tempfile::tempdir().unwrap();
        let iso = dev.path().join("ffi-shutdown-drain");
        let geo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/geo");

        let init_cfg = serde_json::json!({
            "productionRoot": prod.path().to_string_lossy(),
            "overrideDataDir": iso.to_string_lossy(),
            "bundleGeoDir": geo.to_string_lossy(),
            "isDevHost": true,
            "isTest": true,
        });
        let cfg_bytes = serde_json::to_vec(&init_cfg).unwrap();
        assert_eq!(
            pico_init(
                10,
                cfg_bytes.as_ptr(),
                cfg_bytes.len(),
                Some(on_host_event),
                Some(on_init),
            ),
            PicoStatus::Ok.as_i32()
        );
        let (_, _, handle, _) = INIT_RESULT.lock().take().unwrap();
        assert_eq!(pico_start_background(handle), PicoStatus::Ok.as_i32());

        // Dispatch a non-cancellable blocking write whose callback also takes 80ms.
        assert_eq!(
            request::dispatch_async(
                handle,
                7001,
                std::ptr::null(),
                0,
                Some(on_slow_write),
                false,
                |_slot, _bytes| async move {
                    tokio::task::spawn_blocking(|| {
                        std::thread::sleep(Duration::from_millis(120));
                    })
                    .await
                    .unwrap();
                    Ok(serde_json::json!({"ok": true}))
                },
            ),
            PicoStatus::Accepted.as_i32()
        );

        let (tx, rx) = mpsc::channel();
        *SHUTDOWN_TX.lock() = Some(tx);
        assert_eq!(
            pico_begin_graceful_shutdown(handle, 1, 0, Some(on_shutdown_check)),
            PicoStatus::Accepted.as_i32()
        );
        let (sh_status, sh_json) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(sh_status, PicoStatus::Ok.as_i32());
        let sh_val: serde_json::Value = serde_json::from_str(&sh_json).unwrap();
        assert_eq!(sh_val["outcome"], "committed");
        assert!(
            SHUTDOWN_SAW_WRITE_DONE.load(Ordering::SeqCst),
            "shutdown callback fired before in-flight non-cancellable request callback returned"
        );
        assert_eq!(SHUTDOWN_SAW_PENDING.load(Ordering::SeqCst), 0);

        // Requests submitted after shutdown admission closes must be rejected synchronously.
        assert_eq!(
            pico_get_core_status(handle, 7002, std::ptr::null(), 0, Some(on_request)),
            PicoStatus::ShuttingDown.as_i32()
        );

        assert_eq!(pico_destroy(handle), PicoStatus::Ok.as_i32());
    }

    #[test]
    fn stream_unsubscribe_waits_for_in_flight_init_callback_before_end_cb() {
        let _lock = TEST_SERIAL.lock();
        *INIT_RESULT.lock() = None;

        static INIT_ENTERED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static INIT_FINISHED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static END_SAW_INIT_FINISHED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static END_TX: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);

        INIT_ENTERED.store(false, Ordering::SeqCst);
        INIT_FINISHED.store(false, Ordering::SeqCst);
        END_SAW_INIT_FINISHED.store(false, Ordering::SeqCst);

        extern "C" fn on_slow_stream_init(
            _handle: u64,
            _sub: u64,
            _status: i32,
            _ptr: *const u8,
            _len: usize,
        ) {
            INIT_ENTERED.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(120));
            INIT_FINISHED.store(true, Ordering::SeqCst);
        }

        extern "C" fn on_end_check(
            _handle: u64,
            _sub: u64,
            _status: i32,
            _ptr: *const u8,
            _len: usize,
        ) {
            END_SAW_INIT_FINISHED.store(INIT_FINISHED.load(Ordering::SeqCst), Ordering::SeqCst);
            if let Some(tx) = END_TX.lock().take() {
                let _ = tx.send(());
            }
        }

        let prod = tempfile::tempdir().unwrap();
        let dev = tempfile::tempdir().unwrap();
        let iso = dev.path().join("ffi-stream-drain");
        let geo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/geo");

        let init_cfg = serde_json::json!({
            "productionRoot": prod.path().to_string_lossy(),
            "overrideDataDir": iso.to_string_lossy(),
            "bundleGeoDir": geo.to_string_lossy(),
            "isDevHost": true,
            "isTest": true,
        });
        let cfg_bytes = serde_json::to_vec(&init_cfg).unwrap();
        assert_eq!(
            pico_init(
                11,
                cfg_bytes.as_ptr(),
                cfg_bytes.len(),
                Some(on_host_event),
                Some(on_init),
            ),
            PicoStatus::Ok.as_i32()
        );
        let (_, _, handle, _) = INIT_RESULT.lock().take().unwrap();

        let (end_tx, end_rx) = mpsc::channel();
        *END_TX.lock() = Some(end_tx);

        assert_eq!(
            pico_subscribe_wave(
                handle,
                9001,
                false,
                Some(on_slow_stream_init),
                Some(on_wave_tick),
                Some(on_end_check),
            ),
            PicoStatus::Accepted.as_i32()
        );

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !INIT_ENTERED.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(INIT_ENTERED.load(Ordering::SeqCst));

        // Unsubscribe while `on_slow_stream_init` is actively running.
        assert_eq!(pico_unsubscribe(handle, 9001), PicoStatus::Ok.as_i32());

        end_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            END_SAW_INIT_FINISHED.load(Ordering::SeqCst),
            "stream end_cb fired while init_cb was still in flight"
        );
        assert_eq!(pico_destroy(handle), PicoStatus::Ok.as_i32());
    }

    #[test]
    fn concurrent_unsubscribe_and_shutdown_during_in_flight_init_always_delivers_end_cb() {
        let _lock = TEST_SERIAL.lock();
        *INIT_RESULT.lock() = None;

        static INIT_ENTERED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static END_CALLS: AtomicUsize = AtomicUsize::new(0);
        static SHUTDOWN_SAW_END_CALLS: AtomicUsize = AtomicUsize::new(usize::MAX);

        INIT_ENTERED.store(false, Ordering::SeqCst);
        END_CALLS.store(0, Ordering::SeqCst);
        SHUTDOWN_SAW_END_CALLS.store(usize::MAX, Ordering::SeqCst);

        extern "C" fn on_slow_init(
            _handle: u64,
            _sub: u64,
            _status: i32,
            _ptr: *const u8,
            _len: usize,
        ) {
            INIT_ENTERED.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(150));
        }

        extern "C" fn on_counted_end(
            _handle: u64,
            _sub: u64,
            _status: i32,
            _ptr: *const u8,
            _len: usize,
        ) {
            std::thread::sleep(Duration::from_millis(50));
            END_CALLS.fetch_add(1, Ordering::SeqCst);
        }

        extern "C" fn on_shutdown_verify(
            handle: u64,
            round: u64,
            status: i32,
            ptr: *const u8,
            len: usize,
        ) {
            SHUTDOWN_SAW_END_CALLS.store(END_CALLS.load(Ordering::SeqCst), Ordering::SeqCst);
            on_shutdown(handle, round, status, ptr, len);
        }

        let prod = tempfile::tempdir().unwrap();
        let dev = tempfile::tempdir().unwrap();
        let iso = dev.path().join("ffi-race-unsub-shutdown");
        let geo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/geo");

        let init_cfg = serde_json::json!({
            "productionRoot": prod.path().to_string_lossy(),
            "overrideDataDir": iso.to_string_lossy(),
            "bundleGeoDir": geo.to_string_lossy(),
            "isDevHost": true,
            "isTest": true,
        });
        let cfg_bytes = serde_json::to_vec(&init_cfg).unwrap();
        assert_eq!(
            pico_init(
                12,
                cfg_bytes.as_ptr(),
                cfg_bytes.len(),
                Some(on_host_event),
                Some(on_init),
            ),
            PicoStatus::Ok.as_i32()
        );
        let (_, _, handle, _) = INIT_RESULT.lock().take().unwrap();
        assert_eq!(pico_start_background(handle), PicoStatus::Ok.as_i32());

        assert_eq!(
            pico_subscribe_wave(
                handle,
                9100,
                false,
                Some(on_slow_init),
                Some(on_wave_tick),
                Some(on_counted_end),
            ),
            PicoStatus::Accepted.as_i32()
        );

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !INIT_ENTERED.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(INIT_ENTERED.load(Ordering::SeqCst));

        // Race unsubscribe with immediate graceful shutdown while init_cb is still running.
        assert_eq!(pico_unsubscribe(handle, 9100), PicoStatus::Ok.as_i32());
        let (tx, rx) = mpsc::channel();
        *SHUTDOWN_TX.lock() = Some(tx);
        assert_eq!(
            pico_begin_graceful_shutdown(handle, 1, 0, Some(on_shutdown_verify)),
            PicoStatus::Accepted.as_i32()
        );

        let (sh_status, sh_json) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(sh_status, PicoStatus::Ok.as_i32());
        let sh_val: serde_json::Value = serde_json::from_str(&sh_json).unwrap();
        assert_eq!(sh_val["outcome"], "committed");
        assert_eq!(
            SHUTDOWN_SAW_END_CALLS.load(Ordering::SeqCst),
            1,
            "shutdown completed before racing unsubscribe's terminal end_cb returned"
        );
        assert_eq!(pico_destroy(handle), PicoStatus::Ok.as_i32());
        assert_eq!(END_CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shutdown_while_workers_briefly_occupied_during_startup_does_not_hang() {
        let _lock = TEST_SERIAL.lock();
        *INIT_RESULT.lock() = None;

        let prod = tempfile::tempdir().unwrap();
        let dev = tempfile::tempdir().unwrap();
        let iso = dev.path().join("ffi-startup-shutdown-race");
        let geo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/geo");

        let init_cfg = serde_json::json!({
            "productionRoot": prod.path().to_string_lossy(),
            "overrideDataDir": iso.to_string_lossy(),
            "bundleGeoDir": geo.to_string_lossy(),
            "isDevHost": true,
            "isTest": true,
        });
        let cfg_bytes = serde_json::to_vec(&init_cfg).unwrap();
        assert_eq!(
            pico_init(
                13,
                cfg_bytes.as_ptr(),
                cfg_bytes.len(),
                Some(on_host_event),
                Some(on_init),
            ),
            PicoStatus::Ok.as_i32()
        );
        let (_, _, handle, _) = INIT_RESULT.lock().take().unwrap();

        // Briefly occupy all 4 Tokio worker threads before starting background tasks so some
        // tasks (like profiles::run_update_loop) are first polled AFTER shutdown commits.
        let slot = lifecycle::get_instance(handle).unwrap();
        for _ in 0..4 {
            slot.core.runtime_handle().spawn(async {
                std::thread::sleep(Duration::from_millis(80));
            });
        }

        assert_eq!(pico_start_background(handle), PicoStatus::Ok.as_i32());

        let (tx, rx) = mpsc::channel();
        *SHUTDOWN_TX.lock() = Some(tx);
        assert_eq!(
            pico_begin_graceful_shutdown(handle, 1, 0, Some(on_shutdown)),
            PicoStatus::Accepted.as_i32()
        );

        let (sh_status, sh_json) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("graceful shutdown hung waiting on background tasks during startup");
        assert_eq!(sh_status, PicoStatus::Ok.as_i32());
        let sh_val: serde_json::Value = serde_json::from_str(&sh_json).unwrap();
        assert_eq!(sh_val["outcome"], "committed");
        assert_eq!(pico_destroy(handle), PicoStatus::Ok.as_i32());
    }
}
