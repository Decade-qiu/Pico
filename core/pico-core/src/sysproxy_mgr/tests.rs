use super::backend::{
    real_os_write_count, FaultInjection, NetworkServiceInfo, OsNetworkState, PacConfig,
    ProtocolProxy, ProxyStep, ServiceProxySnapshot, SimulatedBackend, UnsupportedBackend,
};
use super::*;
use crate::config::AppSettings;
use std::sync::Arc;

fn complex_initial_os() -> OsNetworkState {
    OsNetworkState {
        primary_service_id: Some("svc-wifi-uuid".into()),
        primary_interface: Some("en0".into()),
        all_service_ids: Some(vec!["svc-wifi-uuid".into(), "svc-eth-uuid".into()]),
        services: vec![
            NetworkServiceInfo {
                service_id: "svc-wifi-uuid".into(),
                name: "Wi-Fi".into(),
                bsd_device: Some("en0".into()),
                interface_type: Some("IEEE80211".into()),
                enabled: true,
                is_primary: true,
                has_active_ip: true,
                is_vpn: false,
                service_order: 0,
                snapshot: ServiceProxySnapshot {
                    http: ProtocolProxy {
                        enabled: true,
                        host: "10.1.0.1".into(),
                        port: 8080,
                        authenticated: false,
                    },
                    // Disabled-but-configured value that MUST be preserved on restore.
                    https: ProtocolProxy {
                        enabled: false,
                        host: "10.1.0.2".into(),
                        port: 8443,
                        authenticated: false,
                    },
                    socks: ProtocolProxy {
                        enabled: true,
                        host: "10.1.0.3".into(),
                        port: 1080,
                        authenticated: false,
                    },
                    pac: PacConfig {
                        enabled: true,
                        url: "http://corp.internal/secret-token/proxy.pac".into(),
                    },
                    auto_discovery: true,
                    bypass: vec!["*.corp.internal".into(), "10.0.0.0/8".into()],
                    exclude_simple_hostnames: false,
                },
            },
            NetworkServiceInfo {
                service_id: "svc-eth-uuid".into(),
                name: "USB Ethernet".into(),
                bsd_device: Some("en5".into()),
                interface_type: Some("Ethernet".into()),
                enabled: true,
                is_primary: false,
                has_active_ip: false,
                is_vpn: false,
                service_order: 1,
                snapshot: ServiceProxySnapshot {
                    bypass: vec!["*.office.local".into()],
                    ..Default::default()
                },
            },
        ],
    }
}

fn make_mgr(root: &Path, backend: Arc<dyn SysProxyBackend>) -> SysProxyManager {
    let cfg = AppSettings {
        source: Source::Managed,
        ..Default::default()
    };
    let mgr = SysProxyManager::with_backend(root, &cfg, backend);
    mgr.sync_core_hint(true, true, Some(18100));
    mgr
}

#[tokio::test]
async fn b1_protocol_snapshot_pac_conflict_auth_guard_and_stepwise_compensation() {
    let dir = tempfile::tempdir().unwrap();
    let initial = complex_initial_os();
    let sim = Arc::new(SimulatedBackend::with_state(initial.clone(), None));
    let mgr = make_mgr(dir.path(), sim.clone());
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];

    // 1. Active PAC + AutoDiscovery requires explicit confirmation; zero writes and PAC URL stays private.
    let err = mgr
        .enable(18100, bypass.clone(), None, true)
        .await
        .unwrap_err();
    assert_eq!(err, "pac_conflict");
    assert_eq!(sim.write_count(), 0);
    assert_eq!(sim.state(), initial);
    let status_json = serde_json::to_string(&mgr.status()).unwrap();
    assert!(!status_json.contains("secret-token"));
    assert!(!status_json.contains("proxy.pac"));
    assert!(!status_json.contains("10.1.0.1"));
    assert_eq!(
        mgr.status().conflict.as_ref().map(|c| c.kind.as_str()),
        Some("pac_conflict")
    );
    let pac_token = mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .expect("pac_conflict must issue confirm_token");

    // 2. Step-by-step write failure on HTTPS (both non-mutating and mutating-before-error)
    // must compensate all earlier written steps cleanly back to exact original snapshot.
    for mutate_before_error in [false, true] {
        let token = if mutate_before_error {
            let _ = mgr.enable(18100, bypass.clone(), None, true).await;
            mgr.status()
                .conflict
                .as_ref()
                .and_then(|c| c.confirm_token.clone())
                .unwrap()
        } else {
            pac_token.clone()
        };
        sim.push_fault(FaultInjection {
            step: Some(ProxyStep::Https),
            mutate_before_error,
            error: "sysproxy_write_failed".into(),
        });
        let err = mgr
            .enable(18100, bypass.clone(), Some(token), true)
            .await
            .unwrap_err();
        assert_eq!(err, "sysproxy_write_failed");
        assert_eq!(sim.state(), initial);
        assert!(!mgr.has_pending_recovery());
        assert_eq!(mgr.status().state, SysProxyDisplayState::Off);
    }

    // 3. Confirmed takeover succeeds and OS readback matches Pico's target.
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let pac_token = mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    let st = mgr
        .enable(18100, bypass.clone(), Some(pac_token), true)
        .await
        .unwrap();
    assert_eq!(st.state, SysProxyDisplayState::Active);
    assert!(st.os_matches_pico);
    assert_eq!(st.active_port, Some(18100));
    let active_wifi = sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(active_wifi.http, ProtocolProxy::enabled_local(18100));
    assert_eq!(active_wifi.https, ProtocolProxy::enabled_local(18100));
    assert_eq!(active_wifi.socks, ProtocolProxy::enabled_local(18100));
    assert!(!active_wifi.pac.enabled);
    assert!(!active_wifi.auto_discovery);
    assert_eq!(active_wifi.bypass, bypass);

    // 4. Restore failure on one step keeps record for retry; retry finishes exact restore.
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Pac),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    let err = mgr.disable(None).await.unwrap_err();
    assert_eq!(err, "sysproxy_restore_failed");
    assert_eq!(mgr.status().state, SysProxyDisplayState::NeedsRepair);
    assert!(mgr.has_pending_recovery());
    assert_eq!(
        mgr.status()
            .conflict
            .as_ref()
            .map(|c| c.failed_steps.clone()),
        Some(vec!["pac".to_string()])
    );

    // Retry restore succeeds and recovers exact original snapshot including disabled-but-configured HTTPS.
    let repaired = mgr.restore_or_repair(None).await.unwrap();
    assert_eq!(repaired.state, SysProxyDisplayState::Off);
    assert!(!repaired.has_pending_recovery);
    assert_eq!(sim.state(), initial);

    // 5. Authenticated proxy & unreadable PAC refuse takeover with zero writes.
    sim.mutate_state(|s| {
        s.find_service_mut("svc-wifi-uuid")
            .unwrap()
            .snapshot
            .http
            .authenticated = true;
    });
    let before_auth = sim.write_count();
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "authenticated_proxy"
    );
    assert_eq!(sim.write_count(), before_auth);

    sim.mutate_state(|s| {
        let snap = &mut s.find_service_mut("svc-wifi-uuid").unwrap().snapshot;
        snap.http.authenticated = false;
        snap.pac = PacConfig {
            enabled: true,
            url: String::new(),
        };
    });
    assert_eq!(
        mgr.enable(18100, bypass, None, true).await.unwrap_err(),
        "unreadable_pac"
    );
    assert_eq!(sim.write_count(), before_auth);
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn b2_network_switch_vpn_external_edit_retakeover_and_guard_shutdown_race() {
    let dir = tempfile::tempdir().unwrap();
    let initial = OsNetworkState {
        primary_service_id: Some("svc-wifi-uuid".into()),
        primary_interface: Some("en0".into()),
        all_service_ids: Some(vec!["svc-wifi-uuid".into(), "svc-eth-uuid".into()]),
        services: vec![
            NetworkServiceInfo {
                service_id: "svc-wifi-uuid".into(),
                name: "Wi-Fi".into(),
                bsd_device: Some("en0".into()),
                interface_type: Some("IEEE80211".into()),
                enabled: true,
                is_primary: true,
                has_active_ip: true,
                is_vpn: false,
                service_order: 0,
                snapshot: ServiceProxySnapshot {
                    http: ProtocolProxy {
                        enabled: true,
                        host: "192.168.1.5".into(),
                        port: 3128,
                        authenticated: false,
                    },
                    bypass: vec!["*.home.local".into()],
                    ..Default::default()
                },
            },
            NetworkServiceInfo {
                service_id: "svc-eth-uuid".into(),
                name: "USB Ethernet".into(),
                bsd_device: Some("en5".into()),
                interface_type: Some("Ethernet".into()),
                enabled: true,
                is_primary: false,
                has_active_ip: false,
                is_vpn: false,
                service_order: 1,
                snapshot: ServiceProxySnapshot {
                    bypass: vec!["*.office.local".into()],
                    ..Default::default()
                },
            },
        ],
    };
    let sim = Arc::new(SimulatedBackend::with_state(initial.clone(), None));
    let mgr = make_mgr(dir.path(), sim.clone());
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];

    // Take over Wi-Fi.
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();

    // 1. VPN modifies ONLY HTTP on Wi-Fi; Guard pauses after wake without force-overwriting!
    sim.mutate_state(|s| {
        s.find_service_mut("svc-wifi-uuid").unwrap().snapshot.http = ProtocolProxy {
            enabled: true,
            host: "10.8.0.1".into(),
            port: 9000,
            authenticated: false,
        };
    });
    let writes_before_guard = sim.write_count();
    let guard_status = mgr
        .audit_guard(GuardCheckReason::SystemWake, true, Some(18100))
        .await
        .unwrap();
    assert!(guard_status.guard_paused);
    assert_eq!(guard_status.state, SysProxyDisplayState::ExternalModified);
    assert_eq!(
        guard_status
            .conflict
            .as_ref()
            .map(|c| c.changed_fields.clone()),
        Some(vec!["http".to_string()])
    );
    // Guard MUST NEVER force-reclaim!
    assert_eq!(sim.write_count(), writes_before_guard);

    // 2. "Keep external & turn off" preserves VPN's HTTP while restoring Pico-owned HTTPS/SOCKS/bypass.
    mgr.disable(None).await.unwrap();
    let wifi_after = sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(
        wifi_after.http,
        ProtocolProxy {
            enabled: true,
            host: "10.8.0.1".into(),
            port: 9000,
            authenticated: false,
        }
    );
    assert!(!wifi_after.https.enabled);
    assert!(!wifi_after.socks.enabled);
    assert_eq!(wifi_after.bypass, vec!["*.home.local"]);

    // 3. Re-takeover based on new snapshot preserves original pre-Pico values for untouched steps
    //    and snapshots the externally modified value for the changed step!
    sim.mutate_state(|s| *s = initial.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    sim.mutate_state(|s| {
        s.find_service_mut("svc-wifi-uuid").unwrap().snapshot.http = ProtocolProxy {
            enabled: true,
            host: "10.8.0.1".into(),
            port: 9000,
            authenticated: false,
        };
    });
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    mgr.disable(None).await.unwrap();
    let wifi_restored = sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    // HTTP captured the VPN value from the new snapshot:
    assert_eq!(wifi_restored.http.host, "10.8.0.1");
    assert_eq!(wifi_restored.http.port, 9000);
    // HTTPS/SOCKS/bypass still restored to true pre-Pico original (NOT 127.0.0.1:18100!):
    assert!(!wifi_restored.https.enabled);
    assert!(!wifi_restored.socks.enabled);
    assert_eq!(wifi_restored.bypass, vec!["*.home.local"]);

    // 4. Network switch Wi-Fi -> USB Ethernet:
    //    Guard pauses with `network_changed`; new service NEVER inherits Wi-Fi's backup!
    sim.mutate_state(|s| *s = initial.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    sim.mutate_state(|s| {
        s.primary_service_id = Some("svc-eth-uuid".into());
        s.primary_interface = Some("en5".into());
        s.find_service_mut("svc-wifi-uuid").unwrap().is_primary = false;
        let eth = s.find_service_mut("svc-eth-uuid").unwrap();
        eth.is_primary = true;
        eth.has_active_ip = true;
    });
    let writes_before = sim.write_count();
    let net_status = mgr
        .audit_guard(GuardCheckReason::Periodic, true, Some(18100))
        .await
        .unwrap();
    assert!(net_status.guard_paused);
    assert_eq!(net_status.state, SysProxyDisplayState::ExternalModified);
    assert_eq!(
        net_status.conflict.as_ref().map(|c| c.kind.as_str()),
        Some("network_changed")
    );
    assert_eq!(sim.write_count(), writes_before);

    // Re-takeover on Ethernet restores Wi-Fi using Wi-Fi's snapshot and snapshots Ethernet cleanly.
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    let wifi_now = sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(wifi_now.http.host, "192.168.1.5");
    assert_eq!(wifi_now.http.port, 3128);
    assert_eq!(wifi_now.bypass, vec!["*.home.local"]);
    let eth_now = sim
        .state()
        .find_service("svc-eth-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(eth_now.http, ProtocolProxy::enabled_local(18100));

    // Closing restores Ethernet to Ethernet's OWN original (direct + *.office.local), NOT Wi-Fi's!
    mgr.disable(None).await.unwrap();
    let eth_restored = sim
        .state()
        .find_service("svc-eth-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert!(!eth_restored.http.enabled);
    assert_eq!(eth_restored.bypass, vec!["*.office.local"]);

    // 5. Shutdown drains Guard and blocks any late Guard writes after exit!
    mgr.enable(18100, bypass, None, true).await.unwrap();
    mgr.begin_shutdown_and_restore().await.unwrap();
    let writes_after_shutdown = sim.write_count();
    assert!(mgr
        .audit_guard(GuardCheckReason::Periodic, true, Some(18100))
        .await
        .is_none());
    assert_eq!(sim.write_count(), writes_after_shutdown);
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn b3_startup_crash_recovery_ambiguous_orphan_and_unsupported_platform() {
    let dir = tempfile::tempdir().unwrap();
    let initial = complex_initial_os();
    let persist = dir.path().join("recovery/sim_os_proxy.json");
    let sim = Arc::new(SimulatedBackend::with_state(
        initial.clone(),
        Some(persist.clone()),
    ));
    let mgr = make_mgr(dir.path(), sim.clone());
    let bypass = vec!["127.0.0.1".into()];

    // 1. Enable, then simulate SIGKILL of Pico (new manager instance reads persisted journal).
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let token = mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    mgr.enable(18100, bypass.clone(), Some(token), true)
        .await
        .unwrap();
    drop(mgr);

    // 1a. If a live orphan core process still owns child.json, startup preserves OS state!
    let sim2 = Arc::new(SimulatedBackend::for_isolated_dir(dir.path()));
    let mgr2 = make_mgr(dir.path(), sim2.clone());
    let writes_before = sim2.write_count();
    let st = mgr2.recover_on_startup(true).await;
    assert_eq!(sim2.write_count(), writes_before);
    assert_eq!(
        st.last_notice.as_deref(),
        Some("owner_orphan_proxy_preserved")
    );

    // 1b. Once orphan is dead, startup recovery restores OS back to exact original and does NOT auto-enable.
    let st = mgr2.recover_on_startup(false).await;
    assert_eq!(st.state, SysProxyDisplayState::Off);
    assert!(!st.desired);
    assert_eq!(st.last_notice.as_deref(), Some("startup_recovered"));
    assert_eq!(sim2.state(), initial);

    // 2. Crash mid-write with ambiguous in_flight_step requires user confirmation!
    let mut target = initial
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    target.http = ProtocolProxy::enabled_local(18100);
    target.https = ProtocolProxy::enabled_local(18100);
    let crashed_record = ServiceTakeoverRecord {
        takeover_id: unique_id(),
        service_id: "svc-wifi-uuid".into(),
        service_name: "Wi-Fi".into(),
        observed_primary_service_id: Some("svc-wifi-uuid".into()),
        original: initial
            .find_service("svc-wifi-uuid")
            .unwrap()
            .snapshot
            .clone(),
        target: target.clone(),
        previous_target: None,
        planned_steps: vec![ProxyStep::Http, ProxyStep::Https],
        written_steps: vec![ProxyStep::Http],
        in_flight_step: Some(ProxyStep::Https),
        active_port: None,
        target_port: 18100,
        phase: RecordPhase::Applying,
        pending_restore_steps: vec![],
        ambiguous_steps: vec![],
        external_modified_steps: vec![],
        updated_at: 1,
    };
    save(
        &dir.path().join("recovery/sysproxy.json"),
        &SysProxyJournal {
            version: 1,
            records: vec![crashed_record],
        },
    )
    .unwrap();
    // Set HTTP = Pico's target, HTTPS = third-party ambiguous value (neither original nor target).
    sim2.mutate_state(|s| {
        let snap = &mut s.find_service_mut("svc-wifi-uuid").unwrap().snapshot;
        snap.http = ProtocolProxy::enabled_local(18100);
        snap.https = ProtocolProxy {
            enabled: true,
            host: "10.9.9.9".into(),
            port: 9999,
            authenticated: false,
        };
    });

    let mgr3 = make_mgr(dir.path(), sim2.clone());
    let st3 = mgr3.recover_on_startup(false).await;
    assert_eq!(st3.state, SysProxyDisplayState::NeedsRepair);
    assert_eq!(
        st3.conflict.as_ref().map(|c| c.kind.as_str()),
        Some("ambiguous_recovery")
    );
    // Ambiguous HTTPS was NOT overwritten automatically!
    assert_eq!(
        sim2.state()
            .find_service("svc-wifi-uuid")
            .unwrap()
            .snapshot
            .https
            .host,
        "10.9.9.9"
    );
    // User chooses to keep current OS setting for ambiguous step; confirmed HTTP still restores!
    let resolved = mgr3.restore_or_repair(Some(false)).await.unwrap();
    assert_eq!(resolved.state, SysProxyDisplayState::Off);
    let final_snap = sim2
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(final_snap.http.host, "10.1.0.1");
    assert_eq!(final_snap.https.host, "10.9.9.9");

    // 3. Unsupported platform stays strictly closed.
    let unsupported = make_mgr(dir.path(), Arc::new(UnsupportedBackend));
    assert!(!unsupported.supported());
    assert_eq!(
        unsupported.status().state,
        SysProxyDisplayState::Unsupported
    );
    assert_eq!(
        unsupported
            .enable(18100, bypass, None, true)
            .await
            .unwrap_err(),
        "unsupported_platform"
    );

    // 4. Bypass sanitization blocks CLI flag injection and whitespace.
    assert!(sanitize_bypass_list(&["-setwebproxy".into()]).is_err());
    assert!(sanitize_bypass_list(&["bad host".into()]).is_err());
    assert_eq!(
        sanitize_bypass_list(&[" 127.0.0.1 ".into(), "localhost".into(), "127.0.0.1".into()])
            .unwrap(),
        vec!["127.0.0.1", "localhost"]
    );
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn b4_port_migration_failure_rollback_and_true_original_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let initial = complex_initial_os();
    let sim = Arc::new(SimulatedBackend::with_state(initial.clone(), None));
    let mgr = make_mgr(dir.path(), sim.clone());
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];

    // Take over on port 18100.
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let token = mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    mgr.enable(18100, bypass, Some(token), true).await.unwrap();

    // 1. Inject write failure mid-migration (Http succeeds to 18200, Https fails).
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Https),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        mgr.migrate_port(18100, 18200).await.unwrap_err(),
        "sysproxy_migrate_failed"
    );
    // All protocols must be rolled back to 18100!
    let snap_rolled = sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(snap_rolled.http, ProtocolProxy::enabled_local(18100));
    assert_eq!(snap_rolled.https, ProtocolProxy::enabled_local(18100));
    assert_eq!(snap_rolled.socks, ProtocolProxy::enabled_local(18100));
    assert!(mgr.is_active_on_port(18100));

    // 2. Successful migration moves OS to 18200 without overwriting pre-Pico `original`.
    mgr.migrate_port(18100, 18200).await.unwrap();
    let snap_new = sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(snap_new.http, ProtocolProxy::enabled_local(18200));
    assert_eq!(snap_new.https, ProtocolProxy::enabled_local(18200));
    assert_eq!(snap_new.socks, ProtocolProxy::enabled_local(18200));
    assert!(mgr.is_active_on_port(18200));

    // 3. Disabling restores the TRUE pre-takeover original (10.1.0.1 + PAC + custom bypass), NEVER 18100!
    mgr.disable(None).await.unwrap();
    assert_eq!(sim.state(), initial);
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn review_p1_retakeover_readback_migration_location_and_pac_token_regressions() {
    let dir = tempfile::tempdir().unwrap();
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];

    // --- Finding #1: Re-takeover failing on HTTP before reaching HTTPS/SOCKS MUST still restore HTTPS/SOCKS ---
    let base_os = SimulatedBackend::default_os_state();
    let sim = Arc::new(SimulatedBackend::with_state(base_os.clone(), None));
    let mgr = make_mgr(dir.path(), sim.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    // VPN modifies HTTP while HTTPS & SOCKS still point at Pico.
    sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.http = ProtocolProxy {
            enabled: true,
            host: "10.8.0.1".into(),
            port: 9000,
            authenticated: false,
        };
    });
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Http),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "sysproxy_write_failed"
    );
    let snap = sim
        .state()
        .find_service("sim-wifi-001")
        .unwrap()
        .snapshot
        .clone();
    // VPN HTTP is preserved; HTTPS & SOCKS are restored off (NOT stranded on 18100!).
    assert_eq!(snap.http.host, "10.8.0.1");
    assert!(!snap.https.enabled);
    assert!(!snap.socks.enabled);
    assert_eq!(snap.bypass, vec!["*.local", "169.254/16"]);

    // --- Finding #2: Successful OS write followed by transient readback failure preserves in_flight_step ---
    sim.mutate_state(|s| *s = base_os.clone());
    sim.push_after_write_hook(Some(ProxyStep::Http), |ctx| {
        // Immediately after HTTP write lands on OS, fail the readback call once.
        ctx.read_faults.push_back("sysproxy_read_failed".into());
    });
    let err = mgr
        .enable(18100, bypass.clone(), None, true)
        .await
        .unwrap_err();
    assert_eq!(err, "sysproxy_read_failed");
    // Compensation reconciled `in_flight_step = Some(Http)` and reverted HTTP cleanly!
    let snap = sim
        .state()
        .find_service("sim-wifi-001")
        .unwrap()
        .snapshot
        .clone();
    assert!(!snap.http.enabled);
    assert!(!snap.https.enabled);
    assert!(!snap.socks.enabled);
    assert!(!mgr.has_pending_recovery());

    // --- Finding #3a: Port migration rollback failure retains both targets & RestoreFailed ---
    sim.mutate_state(|s| *s = base_os.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    // HTTP succeeds moving to 18200, then HTTPS fails, and rollback write of HTTP back to 18100 ALSO fails!
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Https),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    sim.push_after_write_hook(Some(ProxyStep::Http), |ctx| {
        ctx.faults.push_back(FaultInjection {
            step: Some(ProxyStep::Http),
            mutate_before_error: false,
            error: "sysproxy_write_failed".into(),
        });
    });
    assert_eq!(
        mgr.migrate_port(18100, 18200).await.unwrap_err(),
        "sysproxy_migrate_failed"
    );
    // HTTP is still on 18200, HTTPS/SOCKS on 18100; journal MUST be RestoreFailed with both targets!
    assert!(mgr.has_pending_recovery());
    assert_eq!(mgr.status().state, SysProxyDisplayState::NeedsRepair);
    let journal = mgr.journal_snapshot();
    assert_eq!(journal.records.len(), 1);
    assert_eq!(journal.records[0].phase, RecordPhase::RestoreFailed);
    assert!(journal.records[0].previous_target.is_some());
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .http,
        ProtocolProxy::enabled_local(18200)
    );
    // Subsequent repair recognizes BOTH 18200 and 18100 as Pico-owned and restores everything!
    mgr.restore_or_repair(None).await.unwrap();
    let snap = sim
        .state()
        .find_service("sim-wifi-001")
        .unwrap()
        .snapshot
        .clone();
    assert!(!snap.http.enabled);
    assert!(!snap.https.enabled);
    assert!(!snap.socks.enabled);
    assert!(!mgr.has_pending_recovery());

    // --- Finding #3b: Final Active journal persist failure after migration OS writes rolls back OS ---
    let mgr_arc = Arc::new(make_mgr(dir.path(), sim.clone()));
    sim.mutate_state(|s| *s = base_os.clone());
    mgr_arc
        .enable(18100, bypass.clone(), None, true)
        .await
        .unwrap();
    {
        let mgr_for_hook = mgr_arc.clone();
        sim.push_after_write_hook(Some(ProxyStep::Socks), move |_| {
            mgr_for_hook.inject_next_persist_fault();
        });
    }
    assert_eq!(
        mgr_arc.migrate_port(18100, 18200).await.unwrap_err(),
        "sysproxy_migrate_failed"
    );
    let snap = sim
        .state()
        .find_service("sim-wifi-001")
        .unwrap()
        .snapshot
        .clone();
    assert_eq!(snap.http, ProtocolProxy::enabled_local(18100));
    assert_eq!(snap.https, ProtocolProxy::enabled_local(18100));
    assert_eq!(snap.socks, ProtocolProxy::enabled_local(18100));
    mgr_arc.disable(None).await.unwrap();

    // --- Finding #5: Switching macOS network Location preserves backup instead of deleting journal ---
    let loc_initial = complex_initial_os();
    let loc_sim = Arc::new(SimulatedBackend::with_state(loc_initial.clone(), None));
    let loc_mgr = make_mgr(dir.path(), loc_sim.clone());
    assert_eq!(
        loc_mgr
            .enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let token = loc_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    loc_mgr
        .enable(18100, bypass.clone(), Some(token), true)
        .await
        .unwrap();
    let saved_wifi_in_loc_a = loc_sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .clone();
    // User switches to Location B: `svc-wifi-uuid` disappears from active `services`,
    // but remains in `all_service_ids`!
    loc_sim.mutate_state(|s| {
        s.services.retain(|svc| svc.service_id != "svc-wifi-uuid");
        s.primary_service_id = Some("svc-eth-uuid".into());
    });
    assert_eq!(
        loc_mgr.disable(None).await.unwrap_err(),
        "sysproxy_restore_failed"
    );
    assert!(loc_mgr.has_pending_recovery());
    assert_eq!(loc_mgr.journal_snapshot().records.len(), 1);
    // Returning to Location A restores Wi-Fi cleanly from the preserved backup!
    loc_sim.mutate_state(|s| {
        s.services.insert(0, saved_wifi_in_loc_a);
        s.primary_service_id = Some("svc-wifi-uuid".into());
    });
    loc_mgr.restore_or_repair(None).await.unwrap();
    assert!(!loc_mgr.has_pending_recovery());
    assert_eq!(loc_sim.state(), loc_initial);

    // --- Finding #6: PAC confirmation token bound to service ID and PAC state ---
    let mut pac_os = complex_initial_os();
    pac_os
        .find_service_mut("svc-eth-uuid")
        .unwrap()
        .snapshot
        .pac = PacConfig {
        enabled: true,
        url: "http://eth.internal/proxy.pac".into(),
    };
    let pac_sim = Arc::new(SimulatedBackend::with_state(pac_os, None));
    let pac_mgr = make_mgr(dir.path(), pac_sim.clone());
    assert_eq!(
        pac_mgr
            .enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let wifi_token = pac_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    // Primary switches to USB Ethernet before user confirms Wi-Fi's dialog.
    pac_sim.mutate_state(|s| {
        s.primary_service_id = Some("svc-eth-uuid".into());
        s.find_service_mut("svc-wifi-uuid").unwrap().is_primary = false;
        let eth = s.find_service_mut("svc-eth-uuid").unwrap();
        eth.is_primary = true;
        eth.has_active_ip = true;
    });
    // Wi-Fi's token MUST be rejected for Ethernet and a fresh Ethernet token issued!
    assert_eq!(
        pac_mgr
            .enable(18100, bypass.clone(), Some(wifi_token.clone()), true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let eth_conflict = pac_mgr.status().conflict.unwrap();
    assert_eq!(eth_conflict.service_name, "USB Ethernet");
    let eth_token = eth_conflict.confirm_token.unwrap();
    assert_ne!(eth_token, wifi_token);
    // Changing Ethernet's PAC URL also invalidates `eth_token`.
    pac_sim.mutate_state(|s| {
        s.find_service_mut("svc-eth-uuid").unwrap().snapshot.pac.url =
            "http://eth.internal/other.pac".into();
    });
    assert_eq!(
        pac_mgr
            .enable(18100, bypass.clone(), Some(eth_token), true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let fresh_eth_token = pac_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    pac_mgr
        .enable(18100, bypass, Some(fresh_eth_token), true)
        .await
        .unwrap();
    assert_eq!(pac_mgr.status().state, SysProxyDisplayState::Active);
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn review_p2_concurrent_migration_pac_retakeover_canceled_quit_and_bypass_retry() {
    let dir = tempfile::tempdir().unwrap();
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];
    let base_os = SimulatedBackend::default_os_state();

    // --- Finding #10: Concurrent VPN edit / auth flag mid-migration stops and compensates ---
    let sim = Arc::new(SimulatedBackend::with_state(base_os.clone(), None));
    let mgr = make_mgr(dir.path(), sim.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    sim.push_after_write_hook(Some(ProxyStep::Http), |ctx| {
        // Right after HTTP migrates to 18200, a VPN alters HTTPS (and marks it authenticated).
        ctx.state
            .find_service_mut("sim-wifi-001")
            .unwrap()
            .snapshot
            .https = ProtocolProxy {
            enabled: true,
            host: "10.8.0.1".into(),
            port: 8443,
            authenticated: true,
        };
    });
    assert_eq!(
        mgr.migrate_port(18100, 18200).await.unwrap_err(),
        "sysproxy_migrate_failed"
    );
    let snap = sim
        .state()
        .find_service("sim-wifi-001")
        .unwrap()
        .snapshot
        .clone();
    // HTTP rolled back to 18100; VPN's HTTPS was NOT overwritten!
    assert_eq!(snap.http, ProtocolProxy::enabled_local(18100));
    assert_eq!(snap.https.host, "10.8.0.1");
    assert!(snap.https.authenticated);
    mgr.disable(None).await.unwrap();

    // --- Finding #11: Externally enabled PAC prevents re-takeover fast-path no-op ---
    sim.mutate_state(|s| *s = base_os.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.pac = PacConfig {
            enabled: true,
            url: "http://corp.local/new.pac".into(),
        };
    });
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let token = mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    mgr.enable(18100, bypass.clone(), Some(token), true)
        .await
        .unwrap();
    assert!(
        !sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .pac
            .enabled
    );
    mgr.disable(None).await.unwrap();

    // --- Finding #12: Canceled quit keeps run_guard_loop alive and reactive ---
    let guard_dir = tempfile::tempdir().unwrap();
    let guard_sim = Arc::new(SimulatedBackend::with_state(base_os.clone(), None));
    let mut cfg = AppSettings {
        source: Source::Managed,
        sysproxy_guard: true,
        sysproxy_guard_interval_sec: 30,
        ..Default::default()
    };
    cfg.sysproxy_bypass = bypass.clone();
    let state =
        AppState::new_with_sysproxy_backend(guard_dir.path().to_owned(), cfg, guard_sim.clone());
    state.sysproxy.sync_core_hint(true, true, Some(18100));
    let guard_task = tokio::spawn(state.sysproxy.clone().run_guard_loop(state.clone()));

    state
        .sysproxy
        .enable(18100, bypass.clone(), None, true)
        .await
        .unwrap();
    // Voluntary quit fails to restore HTTP -> cancel_shutdown() MUST keep guard_task alive!
    guard_sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Http),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        state
            .sysproxy
            .begin_shutdown_and_restore()
            .await
            .unwrap_err(),
        "sysproxy_restore_failed"
    );
    state.sysproxy.cancel_shutdown();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(
        !guard_task.is_finished(),
        "Guard loop must survive canceled quit"
    );

    // Repair, re-enable, then simulate external change + wake event -> Guard must still audit & pause!
    state.sysproxy.restore_or_repair(None).await.unwrap();
    state
        .sysproxy
        .enable(18100, bypass.clone(), None, true)
        .await
        .unwrap();
    guard_sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.http = ProtocolProxy {
            enabled: true,
            host: "10.9.9.9".into(),
            port: 8888,
            authenticated: false,
        };
    });
    // Wait out own-write window? SystemWake ignores ignore_events_until, and wait: audit_guard
    // checks core_ready from state.core.status(); here state.core has no real child, so test
    // that pushing SystemWake wakes the still-alive Guard task and pauses Guard (instead of doing nothing)!
    state
        .sysproxy
        .push_test_os_event(SysProxyOsEvent::SystemWake);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && !state.sysproxy.status().guard_paused {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(
        state.sysproxy.status().guard_paused,
        "Guard loop should still process wake events after a canceled quit"
    );
    state.shutdown_tx.send_replace(true);
    tokio::time::timeout(Duration::from_secs(2), guard_task)
        .await
        .expect("Guard loop must exit once shutdown_tx commits")
        .unwrap();

    // --- Finding #13: Bypass write failure surfaces error, keeps retryable pending state, and tracks landed bypass ---
    sim.mutate_state(|s| *s = base_os.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    let new_bypass = vec!["127.0.0.1".into(), "*.retry.example".into()];
    // Case A: Write fails without mutating OS -> retryable pending state!
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Bypass),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        mgr.apply_bypass_if_active(&new_bypass).await.unwrap_err(),
        "sysproxy_write_failed"
    );
    assert!(mgr.bypass_needs_apply(&new_bypass));
    // Retrying the exact same bypass list succeeds!
    mgr.apply_bypass_if_active(&new_bypass).await.unwrap();
    assert!(!mgr.bypass_needs_apply(&new_bypass));
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass,
        new_bypass
    );

    // Case B: Bypass write lands on OS, then readback fails -> dual target preserved so disable() still restores original!
    let third_bypass = vec!["127.0.0.1".into(), "*.uncertain.example".into()];
    sim.push_after_write_hook(Some(ProxyStep::Bypass), |ctx| {
        ctx.read_faults.push_back("sysproxy_read_failed".into());
    });
    assert_eq!(
        mgr.apply_bypass_if_active(&third_bypass).await.unwrap_err(),
        "sysproxy_read_failed"
    );
    assert!(mgr.bypass_needs_apply(&third_bypass));
    mgr.disable(None).await.unwrap();
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass,
        vec!["*.local", "169.254/16"]
    );
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn review_pass2_shutdown_readback_enumeration_token_refresh_and_bypass_migration_regressions()
{
    let dir = tempfile::tempdir().unwrap();
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];
    let base_os = SimulatedBackend::default_os_state();

    // --- Pass 2 #2: Sustained readback failures through HTTP write -> compensation -> shutdown ---
    // Shutdown MUST NOT trust stale pre-write `last_os` and allow core to stop while HTTP is unresolved.
    let sim = Arc::new(SimulatedBackend::with_state(base_os.clone(), None));
    let mgr = make_mgr(dir.path(), sim.clone());
    sim.push_after_write_hook(Some(ProxyStep::Http), |ctx| {
        // Fail every readback through: (1) enable readback, (2) compensation initial read,
        // (3) compensation trailing read, (4) shutdown restore initial read,
        // (5) shutdown restore trailing read, (6) shutdown final decision read!
        for _ in 0..6 {
            ctx.read_faults.push_back("sysproxy_read_failed".into());
        }
    });
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "sysproxy_restore_failed"
    );
    assert!(mgr.has_pending_recovery());
    // OS actually points to 18100, while cached `last_os` is still the stale pre-write snapshot!
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .http,
        ProtocolProxy::enabled_local(18100)
    );
    assert!(!mgr.status().os_http_enabled);
    assert_eq!(
        mgr.begin_shutdown_and_restore().await.unwrap_err(),
        "sysproxy_restore_failed"
    );
    // Confirm `last_os` was STILL never refreshed (meaning the shutdown decision read itself failed!).
    assert!(!mgr.status().os_http_enabled);
    mgr.cancel_shutdown();
    // Once reads recover, repair restores HTTP cleanly back to off.
    mgr.restore_or_repair(None).await.unwrap();
    assert!(
        !sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .http
            .enabled
    );
    assert!(!mgr.has_pending_recovery());

    // --- Pass 3 #2a: Ambiguous in-flight step + another step failing restore preserves confirmation ---
    sim.mutate_state(|s| *s = base_os.clone());
    // During enable: Bypass writes cleanly, then HTTP write leaves an unknown external proxy on OS
    // (neither original nor target) AND Bypass restore fails once -> RestoreFailed MUST keep
    // `ambiguous_steps = [Http]` so retrying restore surfaces `ambiguous_recovery` instead of dropping HTTP!
    sim.push_after_write_hook(Some(ProxyStep::Http), |ctx| {
        ctx.state
            .find_service_mut("sim-wifi-001")
            .unwrap()
            .snapshot
            .http = ProtocolProxy {
            enabled: true,
            host: "10.77.0.1".into(),
            port: 3128,
            authenticated: false,
        };
        ctx.faults.push_back(FaultInjection {
            step: Some(ProxyStep::Bypass),
            mutate_before_error: false,
            error: "sysproxy_write_failed".into(),
        });
    });
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "sysproxy_restore_failed"
    );
    let rec = &mgr.journal_snapshot().records[0];
    assert_eq!(rec.phase, RecordPhase::RestoreFailed);
    assert_eq!(rec.ambiguous_steps, vec![ProxyStep::Http]);
    assert_eq!(rec.pending_restore_steps, vec![ProxyStep::Bypass]);
    // Retrying restore succeeds on Bypass and MUST transition to NeedsConfirmation for Http!
    assert_eq!(
        mgr.restore_or_repair(None).await.unwrap_err(),
        "ambiguous_recovery"
    );
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass,
        vec!["*.local", "169.254/16"]
    );
    let rec2 = &mgr.journal_snapshot().records[0];
    assert_eq!(rec2.phase, RecordPhase::NeedsConfirmation);
    assert_eq!(rec2.ambiguous_steps, vec![ProxyStep::Http]);
    // Explicit user force-restore clears the ambiguous HTTP proxy cleanly.
    mgr.restore_or_repair(Some(true)).await.unwrap();
    assert!(
        !sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .http
            .enabled
    );
    assert!(!mgr.has_pending_recovery());

    // --- Pass 3 #2b: Crash in `Restoring` right after ambiguous step was persisted atomically ---
    let crash_dir = tempfile::tempdir().unwrap();
    let mut crash_os = base_os.clone();
    crash_os
        .find_service_mut("sim-wifi-001")
        .unwrap()
        .snapshot
        .bypass = bypass.clone();
    crash_os
        .find_service_mut("sim-wifi-001")
        .unwrap()
        .snapshot
        .http = ProtocolProxy {
        enabled: true,
        host: "10.88.0.1".into(),
        port: 3128,
        authenticated: false,
    };
    let crash_sim = Arc::new(SimulatedBackend::with_state(crash_os, None));
    let mut target_snap = base_os.services[0].snapshot.clone();
    target_snap.bypass = bypass.clone();
    target_snap.http = ProtocolProxy::enabled_local(18100);
    private_dir(&crash_dir.path().join("recovery")).unwrap();
    save(
        &crash_dir.path().join("recovery/sysproxy.json"),
        &SysProxyJournal {
            version: 1,
            records: vec![ServiceTakeoverRecord {
                takeover_id: unique_id(),
                service_id: "sim-wifi-001".into(),
                service_name: "Wi-Fi".into(),
                observed_primary_service_id: Some("sim-wifi-001".into()),
                original: base_os.services[0].snapshot.clone(),
                target: target_snap,
                previous_target: None,
                planned_steps: vec![ProxyStep::Bypass, ProxyStep::Http],
                written_steps: vec![ProxyStep::Bypass],
                in_flight_step: None,
                active_port: None,
                target_port: 18100,
                phase: RecordPhase::Restoring,
                pending_restore_steps: vec![ProxyStep::Http],
                ambiguous_steps: vec![ProxyStep::Http],
                external_modified_steps: vec![],
                updated_at: 1,
            }],
        },
    )
    .unwrap();
    let crash_mgr = make_mgr(crash_dir.path(), crash_sim.clone());
    let recovered_status = crash_mgr.recover_on_startup(false).await;
    assert_eq!(
        recovered_status.error.as_deref(),
        Some("ambiguous_recovery")
    );
    assert_eq!(
        crash_sim
            .state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass,
        vec!["*.local", "169.254/16"]
    );
    assert_eq!(
        crash_mgr.journal_snapshot().records[0].phase,
        RecordPhase::NeedsConfirmation
    );
    crash_mgr.restore_or_repair(Some(false)).await.unwrap();
    assert!(!crash_mgr.has_pending_recovery());

    // --- Pass 2 #5: Missing `all_service_ids` (NULL SCNetworkServiceCopyAll) preserves journal ---
    let loc_initial = complex_initial_os();
    let loc_sim = Arc::new(SimulatedBackend::with_state(loc_initial.clone(), None));
    let loc_mgr = make_mgr(dir.path(), loc_sim.clone());
    assert_eq!(
        loc_mgr
            .enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let tok = loc_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    loc_mgr
        .enable(18100, bypass.clone(), Some(tok), true)
        .await
        .unwrap();
    let saved_wifi = loc_sim
        .state()
        .find_service("svc-wifi-uuid")
        .unwrap()
        .clone();
    // Simulate failed global enumeration (`all_service_ids: None`) while Wi-Fi is absent from active services.
    loc_sim.mutate_state(|s| {
        s.services.retain(|svc| svc.service_id != "svc-wifi-uuid");
        s.all_service_ids = None;
        s.primary_service_id = Some("svc-eth-uuid".into());
    });
    assert_eq!(
        loc_mgr.disable(None).await.unwrap_err(),
        "sysproxy_restore_failed"
    );
    assert!(loc_mgr.has_pending_recovery());
    assert_eq!(loc_mgr.journal_snapshot().records.len(), 1);
    loc_sim.mutate_state(|s| {
        s.services.insert(0, saved_wifi);
        s.all_service_ids = loc_initial.all_service_ids.clone();
        s.primary_service_id = Some("svc-wifi-uuid".into());
    });
    loc_mgr.restore_or_repair(None).await.unwrap();
    assert_eq!(loc_sim.state(), loc_initial);

    // --- Pass 2 #6: Wi-Fi PAC token MUST NOT authorize Ethernet (without PAC) takeover ---
    let pac_sim = Arc::new(SimulatedBackend::with_state(complex_initial_os(), None));
    let pac_mgr = make_mgr(dir.path(), pac_sim.clone());
    assert_eq!(
        pac_mgr
            .enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let wifi_token = pac_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    // Primary switches from Wi-Fi (PAC) to USB Ethernet (NO PAC / NO AutoDiscovery).
    pac_sim.mutate_state(|s| {
        s.primary_service_id = Some("svc-eth-uuid".into());
        s.find_service_mut("svc-wifi-uuid").unwrap().is_primary = false;
        let eth = s.find_service_mut("svc-eth-uuid").unwrap();
        eth.is_primary = true;
        eth.has_active_ip = true;
        assert!(!eth.snapshot.pac.enabled && !eth.snapshot.auto_discovery);
    });
    let writes_before = pac_sim.write_count();
    assert_eq!(
        pac_mgr
            .enable(18100, bypass.clone(), Some(wifi_token), true)
            .await
            .unwrap_err(),
        "stale_confirmation"
    );
    assert_eq!(
        pac_sim.write_count(),
        writes_before,
        "stale PAC token must reject with zero OS writes on the new service"
    );
    assert!(
        !pac_sim
            .state()
            .find_service("svc-eth-uuid")
            .unwrap()
            .snapshot
            .http
            .enabled
    );

    // --- Pass 3 #6: Active Wi-Fi takeover -> stale PAC token MUST NOT restore Wi-Fi or take fast path ---
    let active_pac_dir = tempfile::tempdir().unwrap();
    let active_pac_sim = Arc::new(SimulatedBackend::with_state(base_os.clone(), None));
    let active_pac_mgr = make_mgr(active_pac_dir.path(), active_pac_sim.clone());
    active_pac_mgr
        .enable(18100, bypass.clone(), None, true)
        .await
        .unwrap();
    // External app enables PAC on owned Wi-Fi; user starts re-takeover and receives `wifi_re_token`.
    active_pac_sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.pac = PacConfig {
            enabled: true,
            url: "http://corp.local/re.pac".into(),
        };
    });
    assert_eq!(
        active_pac_mgr
            .enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let wifi_re_token = active_pac_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    // Case A: Primary switches to Ethernet (without PAC) before user confirms Wi-Fi token.
    active_pac_sim.mutate_state(|s| {
        s.primary_service_id = Some("sim-eth-002".into());
        s.find_service_mut("sim-wifi-001").unwrap().is_primary = false;
        let eth = s.find_service_mut("sim-eth-002").unwrap();
        eth.is_primary = true;
        eth.has_active_ip = true;
    });
    let writes_before = active_pac_sim.write_count();
    assert_eq!(
        active_pac_mgr
            .enable(18100, bypass.clone(), Some(wifi_re_token), true)
            .await
            .unwrap_err(),
        "stale_confirmation"
    );
    assert_eq!(
        active_pac_sim.write_count(),
        writes_before,
        "stale token MUST NOT restore already-owned Wi-Fi or write to Ethernet"
    );
    assert_eq!(
        active_pac_sim
            .state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .http,
        ProtocolProxy::enabled_local(18100)
    );
    assert!(active_pac_mgr.is_active_on_port(18100));

    // Case B: Primary returns to Wi-Fi, new token issued, then PAC disappears on Wi-Fi before confirm ->
    // same-service fast path MUST NOT accept the stale token!
    active_pac_sim.mutate_state(|s| {
        s.primary_service_id = Some("sim-wifi-001".into());
        s.find_service_mut("sim-wifi-001").unwrap().is_primary = true;
        s.find_service_mut("sim-eth-002").unwrap().is_primary = false;
    });
    assert_eq!(
        active_pac_mgr
            .enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let wifi_re_token2 = active_pac_mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    active_pac_sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.pac = PacConfig::default();
    });
    let writes_before_fast = active_pac_sim.write_count();
    assert_eq!(
        active_pac_mgr
            .enable(18100, bypass.clone(), Some(wifi_re_token2), true)
            .await
            .unwrap_err(),
        "stale_confirmation"
    );
    assert_eq!(active_pac_sim.write_count(), writes_before_fast);
    active_pac_mgr.disable(None).await.unwrap();

    // --- Pass 2 & 3 #11: `refresh_status()` preserves PAC prompt, while `cancel_pac_confirmation()` dismisses it ---
    sim.mutate_state(|s| *s = base_os.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.pac = PacConfig {
            enabled: true,
            url: "http://corp.local/external.pac".into(),
        };
    });
    assert_eq!(
        mgr.enable(18100, bypass.clone(), None, true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    // Settings UI immediately calls `refresh_status()` on error: token MUST survive!
    let refreshed = mgr.refresh_status().await;
    let conflict = refreshed
        .conflict
        .expect("pac_conflict must survive refresh_status()");
    assert_eq!(conflict.kind, "pac_conflict");
    let preserved_token = conflict
        .confirm_token
        .expect("confirm_token must survive refresh_status()");

    // Clicking Cancel explicitly invalidates the token, clears `pac_conflict`, and restores the
    // underlying `external_modified` conflict with ZERO OS writes!
    let writes_before_cancel = sim.write_count();
    let canceled = mgr.cancel_pac_confirmation().await;
    assert_eq!(sim.write_count(), writes_before_cancel);
    let underlying = canceled
        .conflict
        .expect("cancel must reveal underlying external_modified conflict");
    assert_eq!(underlying.kind, "external_modified");
    assert!(underlying.confirm_token.is_none());
    // Submitting the invalidated token MUST be rejected with a fresh `pac_conflict` token.
    assert_eq!(
        mgr.enable(18100, bypass.clone(), Some(preserved_token.clone()), true)
            .await
            .unwrap_err(),
        "pac_conflict"
    );
    let fresh_token = mgr
        .status()
        .conflict
        .as_ref()
        .and_then(|c| c.confirm_token.clone())
        .unwrap();
    assert_ne!(fresh_token, preserved_token);
    mgr.enable(18100, bypass.clone(), Some(fresh_token), true)
        .await
        .unwrap();
    assert!(
        !sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .pac
            .enabled
    );
    mgr.disable(None).await.unwrap();

    // --- Pass 2 #13: Uncertain bypass write reconciles before `migrate_port` without losing ownership ---
    sim.mutate_state(|s| *s = base_os.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    let failed_bypass = vec!["127.0.0.1".into(), "*.lost-readback.example".into()];
    // Simulate a bypass write that did not take effect on OS AND whose readback failed ->
    // OS still holds `bypass` (`previous_target`), while journal keeps `target = failed_bypass`,
    // `previous_target = bypass`, and `in_flight_step = Some(Bypass)`.
    let expected_old_bypass = bypass.clone();
    sim.push_after_write_hook(Some(ProxyStep::Bypass), move |ctx| {
        ctx.state
            .find_service_mut("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass = expected_old_bypass;
        // Fail both apply_bypass readback and the first migrate_port reconciliation readback.
        ctx.read_faults.push_back("sysproxy_read_failed".into());
        ctx.read_faults.push_back("sysproxy_read_failed".into());
    });
    assert_eq!(
        mgr.apply_bypass_if_active(&failed_bypass)
            .await
            .unwrap_err(),
        "sysproxy_read_failed"
    );
    // While readback still fails, migrate_port MUST refuse instead of overwriting `previous_target`.
    assert_eq!(
        mgr.migrate_port(18100, 18200).await.unwrap_err(),
        "sysproxy_pending_recovery"
    );
    let rec = &mgr.journal_snapshot().records[0];
    assert_eq!(rec.in_flight_step, Some(ProxyStep::Bypass));
    assert!(rec.previous_target.is_some());
    // Once readback recovers, migrate_port reconciles bypass back to `bypass` and migrates to 18200.
    mgr.migrate_port(18100, 18200).await.unwrap();
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .http,
        ProtocolProxy::enabled_local(18200)
    );
    // Subsequent disable STILL recognizes `bypass` as Pico-owned and restores pre-Pico original!
    mgr.disable(None).await.unwrap();
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass,
        vec!["*.local", "169.254/16"]
    );

    // --- Pass 3 #13b: Uncertain bypass write followed by FAILED re-takeover preserves bypass ownership ---
    sim.mutate_state(|s| *s = base_os.clone());
    mgr.enable(18100, bypass.clone(), None, true).await.unwrap();
    let expected_old_bypass2 = bypass.clone();
    sim.push_after_write_hook(Some(ProxyStep::Bypass), move |ctx| {
        ctx.state
            .find_service_mut("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass = expected_old_bypass2;
        ctx.read_faults.push_back("sysproxy_read_failed".into());
    });
    assert_eq!(
        mgr.apply_bypass_if_active(&failed_bypass)
            .await
            .unwrap_err(),
        "sysproxy_read_failed"
    );
    // Re-takeover with a third bypass list C fails BEFORE mutating OS bypass ->
    // `enable_inner` reconciled A before creating the replacement record, so compensation
    // recognizes OS's A as Pico-owned and restores pre-Pico `original.bypass`!
    let retakeover_bypass = vec!["127.0.0.1".into(), "*.retakeover.example".into()];
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Bypass),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        mgr.enable(18100, retakeover_bypass, None, true)
            .await
            .unwrap_err(),
        "sysproxy_write_failed"
    );
    assert_eq!(
        sim.state()
            .find_service("sim-wifi-001")
            .unwrap()
            .snapshot
            .bypass,
        vec!["*.local", "169.254/16"]
    );
    assert!(!mgr.has_pending_recovery());
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn idle_guard_loop_debounces_bursts_and_filters_own_write_echoes() {
    let dir = tempfile::tempdir().unwrap();
    let base_os = SimulatedBackend::default_os_state();
    let sim = Arc::new(SimulatedBackend::with_state(base_os, None));
    let bypass = vec!["127.0.0.1".into(), "localhost".into()];
    let mut cfg = AppSettings {
        source: Source::Managed,
        sysproxy_guard: false,
        sysproxy_guard_interval_sec: 30,
        ..Default::default()
    };
    cfg.sysproxy_bypass = bypass.clone();
    let state = AppState::new_with_sysproxy_backend(dir.path().to_owned(), cfg, sim.clone());
    state.sysproxy.sync_core_hint(true, true, Some(18100));
    let guard_task = tokio::spawn(state.sysproxy.clone().run_guard_loop(state.clone()));

    state
        .sysproxy
        .enable(18100, bypass, None, true)
        .await
        .unwrap();
    let reads_after_enable = sim.read_count();

    // Burst of echo events inside the 600ms own-write window must be coalesced and skipped.
    for _ in 0..4 {
        state
            .sysproxy
            .push_test_os_event(SysProxyOsEvent::NetworkOrProxyChanged);
    }
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(
        sim.read_count(),
        reads_after_enable,
        "own-write echo events should be ignored when Guard is off"
    );

    // Wait out the remaining own-write window, then push a burst of external changes.
    tokio::time::sleep(Duration::from_millis(350)).await;
    sim.mutate_state(|s| {
        s.find_service_mut("sim-wifi-001").unwrap().snapshot.http = ProtocolProxy {
            enabled: true,
            host: "10.8.8.8".into(),
            port: 9090,
            authenticated: false,
        };
    });
    for _ in 0..5 {
        state
            .sysproxy
            .push_test_os_event(SysProxyOsEvent::NetworkOrProxyChanged);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && sim.read_count() == reads_after_enable {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Give any duplicate refreshes a chance to fire if draining were broken.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        sim.read_count(),
        reads_after_enable + 1,
        "bursty NetworkOrProxyChanged events should coalesce into a single refresh_status read"
    );
    assert!(
        state.sysproxy.status().conflict.is_some(),
        "debounced passive refresh should still surface external modification"
    );

    // SystemWake must refresh immediately even inside the own-write window.
    state
        .sysproxy
        .enable(18100, vec!["127.0.0.1".into()], None, true)
        .await
        .unwrap();
    let reads_before_wake = sim.read_count();
    state
        .sysproxy
        .push_test_os_event(SysProxyOsEvent::SystemWake);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && sim.read_count() == reads_before_wake {
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert_eq!(
        sim.read_count(),
        reads_before_wake + 1,
        "SystemWake must not be suppressed by ignore_events_until"
    );

    state.shutdown_tx.send_replace(true);
    tokio::time::timeout(Duration::from_secs(2), guard_task)
        .await
        .expect("idle guard loop must exit on shutdown")
        .unwrap();
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "read-only macOS SystemConfiguration smoke test; run outside restricted sandbox"]
async fn macos_readonly_scpreferences_snapshot() {
    let backend = super::macos::MacOsBackend;
    assert!(backend.supported() && !backend.simulated());
    let state = backend.read_state().await.unwrap();
    assert!(!state.services.is_empty());
    let primary = state.select_target_service().expect("active macOS service");
    assert!(!primary.service_id.is_empty());
    assert!(!primary.name.is_empty());
    assert!(
        state
            .all_service_ids
            .as_ref()
            .is_some_and(|ids| ids.contains(&primary.service_id)),
        "SCNetworkServiceCopyAll should populate all_service_ids including primary service"
    );
    // Defense in depth: even calling write_step on MacOsBackend directly in test/isolated mode
    // MUST be rejected with zero real OS writes.
    let err = backend
        .write_step(
            &primary.service_id,
            &primary.name,
            ProxyStep::Http,
            &primary.snapshot,
        )
        .await
        .unwrap_err();
    assert_eq!(err, "isolated_write_blocked");
    assert_eq!(real_os_write_count(), 0);
}
