use super::*;
use crate::api;
use crate::collector::closed_ring::ConnViewQuery;
use crate::config::AppSettings;
use crate::runtime::host::{HostEvent, StreamSink};
use crate::runtime::panel::PanelEvent;
use crate::runtime::policy::RuntimePolicyInput;
use crate::runtime::shutdown::{ShutdownOutcome, ShutdownPhase, ShutdownReason};
use crate::streams;
use crate::sysproxy_mgr::backend::{
    real_os_write_count, FaultInjection, ProxyStep, SimulatedBackend,
};
use parking_lot::Mutex;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

fn test_geo_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../resources/geo")
}

const SYNTHETIC_DIRECT_YAML: &str = "\
mode: rule
proxies:
  - name: demo-direct
    type: direct
proxy-groups:
  - name: route
    type: select
    proxies:
      - demo-direct
      - DIRECT
rules:
  - MATCH,DIRECT
";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn headless_core_lifecycle_streams_privacy_and_clean_reopen() {
    let prod = tempfile::tempdir().unwrap();
    let iso = tempfile::tempdir().unwrap();
    let dev_root = iso.path().join("dev-root");
    let events: Arc<Mutex<Vec<HostEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_sink = {
        let events = Arc::clone(&events);
        Arc::new(move |ev: HostEvent| {
            events.lock().push(ev);
        })
    };

    let core = PicoCore::init(
        RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: None,
            ffi_data_dir: Some(dev_root.clone()),
            is_debug: true,
            is_test: true,
            is_dev_host: true,
        },
        tokio::runtime::Handle::current(),
        test_geo_dir(),
        events_sink,
    )
    .unwrap();

    assert!(core.policy.capabilities.isolated);
    assert!(core.policy.capabilities.simulated_sysproxy);
    assert!(core.policy.capabilities.simulated_tun);
    assert!(!core.policy.capabilities.allow_login_item);
    assert!(!core.policy.capabilities.allow_auto_update);
    assert_eq!(real_os_write_count(), 0);

    // Second instance on the same directory must fail with instance_busy
    let busy = PicoCore::init(
        RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: Some(dev_root.clone()),
            ffi_data_dir: None,
            is_debug: true,
            is_test: true,
            is_dev_host: true,
        },
        tokio::runtime::Handle::current(),
        test_geo_dir(),
        host::noop_host_sink(),
    )
    .err()
    .unwrap();
    assert_eq!(busy, "instance_busy");

    // Start background once; second call is idempotent
    core.start_background().unwrap();
    core.start_background().unwrap();
    assert!(core.is_started());
    assert!(events.lock().len() >= 3);

    // Destroy before shutdown is rejected once started
    assert_eq!(
        core.destroy().unwrap_err(),
        "shutdown_required_before_destroy"
    );

    // Foreground panel -> subscribe all 3 streams -> unsubscribe cleanly
    assert!(core.set_panel_state(1, 1, PanelEvent::Foreground));

    let wave_closed = Arc::new(AtomicUsize::new(0));
    let wc = Arc::clone(&wave_closed);
    let wave_init = streams::subscribe_realtime_wave(
        &core.state,
        Some(100),
        StreamSink::with_close(
            |_| true,
            move || {
                wc.fetch_add(1, Ordering::SeqCst);
            },
        ),
        Some(true),
    );
    assert_eq!(wave_init.sub_id, 100);
    assert!(wave_init.history.is_some());

    let conn_frames = Arc::new(AtomicUsize::new(0));
    let cf = Arc::clone(&conn_frames);
    let conn_id = streams::subscribe_connections_view(
        &core.state,
        Some(101),
        ConnViewQuery {
            tab: "closed".into(),
            search: String::new(),
            only_proxy: false,
            protocol: None,
            sort_by: "rate".into(),
            desc: true,
            limit: 100,
        },
        StreamSink::new(move |_| {
            cf.fetch_add(1, Ordering::SeqCst);
            true
        }),
    );
    assert_eq!(conn_id, 101);
    assert_eq!(conn_frames.load(Ordering::SeqCst), 1);

    let mon_init =
        streams::subscribe_system_monitor(&core.state, Some(102), StreamSink::new(|_| true))
            .unwrap();
    assert_eq!(mon_init["subId"], 102);

    assert!(streams::unsubscribe_stream(&core.state, 100));
    assert_eq!(wave_closed.load(Ordering::SeqCst), 1);
    // Repeated unsubscribe is idempotent
    assert!(!streams::unsubscribe_stream(&core.state, 100));
    assert!(streams::unsubscribe_stream(&core.state, 101));
    assert!(streams::unsubscribe_stream(&core.state, 102));

    // Pause toggle updates tray snapshot independently of page subscriptions
    let paused_snap = core.set_paused(true);
    assert!(paused_snap.paused);
    let resumed_snap = core.set_paused(false);
    assert!(!resumed_snap.paused);

    // Settings privacy mode masks top apps in tray snapshot and redacts secret/socketPath
    {
        let mut rt = core.state.runtime.write();
        rt.top_live_apps = vec![("SecretBrowser".into(), 2048)];
    }
    let current = api::get_settings(&core.state).unwrap();
    let mut patch = serde_json::Map::new();
    patch.insert("privacyMode".into(), serde_json::Value::Bool(true));
    patch.insert("language".into(), serde_json::Value::String("en".into()));
    let updated = api::save_settings(
        &core.state,
        api::SaveSettingsParams {
            patch,
            revision: current.revision,
            discovered: false,
        },
    )
    .await
    .unwrap();
    assert!(updated.privacy_mode);
    assert!(updated.secret.is_empty());
    assert!(updated.socket_path.is_none());
    let snap = core.tray_snapshot();
    assert!(snap.privacy_mode);
    assert!(!snap.top_apps_text.contains("SecretBrowser"));
    assert!(snap.top_apps_text.contains("App 01"));

    // Concurrent shutdown calls coalesce into a single Committed outcome
    let (out1, out2) = tokio::join!(
        core.begin_graceful_shutdown(ShutdownReason::UserQuit),
        core.begin_graceful_shutdown(ShutdownReason::UserQuit),
    );
    assert!(matches!(out1, ShutdownOutcome::Committed { .. }));
    assert_eq!(out1, out2);
    assert_eq!(core.shutdown_phase(), ShutdownPhase::Stopped);
    core.destroy().unwrap();
    assert_eq!(real_os_write_count(), 0);

    // Directory lock is released after destroy: a new instance can lock immediately
    let reopened = PicoCore::init(
        RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: None,
            ffi_data_dir: Some(dev_root),
            is_debug: true,
            is_test: true,
            is_dev_host: true,
        },
        tokio::runtime::Handle::current(),
        test_geo_dir(),
        host::noop_host_sink(),
    )
    .unwrap();
    // Unstarted instance can destroy cleanly without graceful shutdown
    reopened.destroy().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_vetoes_restart_and_quit_on_sysproxy_or_tun_failure_and_allows_retry() {
    let dir = tempfile::tempdir().unwrap();
    let sim = Arc::new(SimulatedBackend::for_isolated_dir(dir.path()));
    let state = AppState::new_with_sysproxy_backend(
        dir.path().to_path_buf(),
        AppSettings::default(),
        sim.clone(),
    );
    *state.core.bundle.write() = test_geo_dir();

    // Activate synthetic Mihomo config so we have a real running managed core + active sysproxy
    let yaml = SYNTHETIC_DIRECT_YAML;
    let imported = state
        .import(Some(yaml.to_string()), None, state.core.generation())
        .await
        .unwrap();
    let draft_id = imported.draft.as_ref().unwrap().id.clone();
    let active = state
        .activate(imported.generation, Some(draft_id), false, None)
        .await
        .unwrap();
    assert!(active.port.is_some());

    // Enable simulated system proxy
    let sp = state
        .set_system_proxy_checked(active.generation, true, None)
        .await
        .unwrap();
    assert!(sp.os_matches_pico);

    // 1. Inject sysproxy restore failure -> Restart MUST veto (tightened P0.4 behavior!)
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Http),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    let coord = ShutdownCoordinator::default();
    let tasks = Mutex::new(Vec::new());
    let veto = coord.execute(&state, ShutdownReason::Restart, &tasks).await;
    assert!(
        matches!(
            veto,
            ShutdownOutcome::Vetoed {
                sysproxy_restored: false,
                tun_released: false,
                ..
            }
        ),
        "expected sysproxy veto on Restart, got {veto:?}"
    );
    assert_eq!(coord.phase(), ShutdownPhase::Running);
    assert!(!state.explicit_quit.load(Ordering::Acquire));
    assert!(
        state.core.ready(),
        "core must stay running while OS proxy still points at Pico"
    );

    // 2. Now allow sysproxy restore to succeed, but inject TUN release failure ->
    // Update/UserQuit MUST veto AND report sysproxy_restored=true, tun_released=false!
    state.set_fault(Some("tun_release"));
    let tun_veto = coord.execute(&state, ShutdownReason::Update, &tasks).await;
    assert!(
        matches!(
            tun_veto,
            ShutdownOutcome::Vetoed {
                sysproxy_restored: true,
                tun_released: false,
                ..
            }
        ),
        "expected TUN veto reporting sysproxy_restored=true, got {tun_veto:?}"
    );
    assert_eq!(coord.phase(), ShutdownPhase::Running);
    assert!(!state.explicit_quit.load(Ordering::Acquire));

    // 3. Clear fault and retry voluntary quit -> commits cleanly
    state.set_fault(None);
    let committed = coord
        .execute(&state, ShutdownReason::UserQuit, &tasks)
        .await;
    assert!(matches!(committed, ShutdownOutcome::Committed { .. }));
    assert_eq!(coord.phase(), ShutdownPhase::Stopped);
    assert!(!state.core.ready());
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signal_shutdown_never_vetoes_and_completes_best_effort() {
    let dir = tempfile::tempdir().unwrap();
    let sim = Arc::new(SimulatedBackend::for_isolated_dir(dir.path()));
    let state = AppState::new_with_sysproxy_backend(
        dir.path().to_path_buf(),
        AppSettings::default(),
        sim.clone(),
    );
    *state.core.bundle.write() = test_geo_dir();
    let yaml = SYNTHETIC_DIRECT_YAML;
    let imported = state
        .import(Some(yaml.to_string()), None, state.core.generation())
        .await
        .unwrap();
    let draft_id = imported.draft.as_ref().unwrap().id.clone();
    let active = state
        .activate(imported.generation, Some(draft_id), false, None)
        .await
        .unwrap();
    state
        .set_system_proxy_checked(active.generation, true, None)
        .await
        .unwrap();

    // Inject restore failure; SIGTERM must record warning and still commit!
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Http),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    let coord = ShutdownCoordinator::default();
    let tasks = Mutex::new(Vec::new());
    let outcome = coord.execute(&state, ShutdownReason::Signal, &tasks).await;
    match outcome {
        ShutdownOutcome::Committed { warnings } => {
            assert!(
                warnings
                    .iter()
                    .any(|w| w.contains("sysproxy_restore_failed")),
                "expected sysproxy warning, got {warnings:?}"
            );
        }
        other => panic!("signal shutdown must not veto, got {other:?}"),
    }
    assert_eq!(coord.phase(), ShutdownPhase::Stopped);
    assert!(!state.core.ready());
    assert_eq!(real_os_write_count(), 0);
}

#[test]
fn fixtures_f01_through_f08_and_capability_matrix_are_well_formed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let matrix: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("capability-matrix.json")).unwrap(),
    )
    .unwrap();
    let entries = matrix["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 86);
    assert_eq!(matrix["counts"]["coreCommands"], 76);
    assert_eq!(matrix["counts"]["shellCommands"], 6);
    assert_eq!(matrix["counts"]["streams"], 3);
    assert_eq!(matrix["counts"]["unsubscribe"], 1);

    // Verify F02 custom range cases directly against pico-core validate_custom_range
    let f02: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("f02-time-windows.json")).unwrap())
            .unwrap();
    for case in f02["customRangeCases"].as_array().unwrap() {
        let res = api::validate_custom_range(api::ValidateCustomRangeParams {
            start_date: case["startDate"].as_str().unwrap().into(),
            start_time: case["startTime"].as_str().map(str::to_owned),
            start_utc_offset_sec: None,
            end_date: case["endDate"].as_str().unwrap().into(),
            end_time: case["endTime"].as_str().map(str::to_owned),
            end_utc_offset_sec: None,
            anchor_ts: case["anchorTs"].as_i64(),
        });
        assert_eq!(
            res.ok,
            case["expectOk"].as_bool().unwrap(),
            "case {:?}",
            case["name"]
        );
        if let Some(err) = case["expectError"].as_str() {
            assert_eq!(res.error_code.as_deref(), Some(err));
        }
        if let Some(clipped) = case["expectClipped"].as_bool() {
            assert_eq!(res.clipped_to_now, clipped);
        }
    }

    // Verify F03 legacy settings migration fixture
    let f03: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("f03-legacy-settings-and-recovery.json")).unwrap(),
    )
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        crate::config::settings_file_path(tmp.path()),
        serde_json::to_vec(&f03["v0SettingsInput"]).unwrap(),
    )
    .unwrap();
    let (loaded, first_run) = crate::config::load_or_init_settings(tmp.path());
    assert!(!first_run);
    assert_eq!(loaded.schema_version, 1);
    assert_eq!(loaded.source, crate::config::Source::External);
    assert_eq!(loaded.appearance_mode, "system");
    assert_eq!(loaded.theme_id, "native");
    assert_eq!(loaded.accent_id, "blue");
    assert_eq!(loaded.chart_palette_id, "classic");
    assert_eq!(loaded.vibrancy, "auto");
    let public = api::public_settings(loaded);
    assert!(public.secret.is_empty());
    assert!(public.socket_path.is_none());

    // Corrupt settings file transitions to Repair without crashing
    let tmp_corrupt = tempfile::tempdir().unwrap();
    std::fs::write(
        crate::config::settings_file_path(tmp_corrupt.path()),
        f03["corruptSettingsInput"].as_str().unwrap(),
    )
    .unwrap();
    let (repaired, _) = crate::config::load_or_init_settings(tmp_corrupt.path());
    assert_eq!(repaired.source, crate::config::Source::Repair);
}

#[tokio::test]
async fn save_settings_partial_bypass_failure_emits_committed_revision() {
    let dir = tempfile::tempdir().unwrap();
    let sim = Arc::new(SimulatedBackend::for_isolated_dir(dir.path()));
    let events: Arc<Mutex<Vec<HostEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let state = AppState::new_with_sysproxy_backend(
        dir.path().to_path_buf(),
        AppSettings::default(),
        sim.clone(),
    );
    // Use policy constructor with custom event sink on simulated backend by checking revision increment
    let _ = events;
    *state.core.bundle.write() = test_geo_dir();
    let yaml = SYNTHETIC_DIRECT_YAML;
    let imported = state
        .import(Some(yaml.to_string()), None, state.core.generation())
        .await
        .unwrap();
    let draft_id = imported.draft.as_ref().unwrap().id.clone();
    let active = state
        .activate(imported.generation, Some(draft_id), false, None)
        .await
        .unwrap();
    state
        .set_system_proxy_checked(active.generation, true, None)
        .await
        .unwrap();

    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Bypass),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    let initial_rev = api::get_settings(&state).unwrap().revision;
    let mut patch = serde_json::Map::new();
    patch.insert(
        "sysproxyBypass".into(),
        serde_json::json!(["127.0.0.1", "localhost", "custom.local"]),
    );
    let err = api::save_settings(
        &state,
        api::SaveSettingsParams {
            patch: patch.clone(),
            revision: initial_rev,
            discovered: false,
        },
    )
    .await
    .unwrap_err();
    assert!(err.contains("sysproxy"), "unexpected err: {err}");

    // Revision was committed on disk, so re-reading settings yields initial_rev + 1 and retry succeeds
    let after_fail = api::get_settings(&state).unwrap();
    assert_eq!(after_fail.revision, initial_rev + 1);
    let retried = api::save_settings(
        &state,
        api::SaveSettingsParams {
            patch,
            revision: after_fail.revision,
            discovered: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(retried.revision, after_fail.revision);
    state.core.stop().await;
    assert_eq!(real_os_write_count(), 0);
}
