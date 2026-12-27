use super::*;
use samples::*;
use settings::MonitorSettings;

#[test]
fn old_visual_preferences_keep_enabled_metrics_and_order() {
    let cfg: MonitorSettings = serde_json::from_value(json!({
        "style":"iconValue","cpuMode":"bar","enabled":["cpu","disk"],"order":["disk","cpu"]
    }))
    .unwrap();
    assert_eq!(cfg.enabled, ["cpu", "disk"]);
    assert_eq!(cfg.order[..2], ["disk", "cpu"]);
    assert!(
        cfg.show_icon
            && MonitorSettings::default().show_icon
            && MonitorSettings::legacy().show_icon
    );
    let saved = serde_json::to_value(cfg).unwrap();
    assert!(saved.get("style").is_none() && saved.get("cpuMode").is_none());
}

#[test]
fn hidden_menu_bar_icon_survives_saving_and_reloading() {
    let raw = json!({"version":1,"enabled":["cpu"],"showIcon":false});
    let cfg: MonitorSettings = serde_json::from_value(raw).unwrap();
    assert!(!cfg.show_icon);
    let saved = serde_json::to_value(&cfg).unwrap();
    assert_eq!(saved["showIcon"], false);
    assert_eq!(
        serde_json::from_value::<MonitorSettings>(saved).unwrap(),
        cfg
    );
}

#[test]
fn ticks_and_vm() {
    let mut cpu = Cpu::default();
    let mut run = |rows| cpu.read(rows, true, Value::default);
    assert_eq!(run(vec![[0; 4]]), Err("warming"));
    let row = [20, 15, 60, 5];
    let v = run(vec![row]).unwrap();
    for (key, n) in [
        ("busyPct", 40.),
        ("userPct", 25.),
        ("systemPct", 15.),
        ("idlePct", 60.),
    ] {
        assert_eq!(v[key], n);
    }
    assert!(run(vec![row]).is_err());
    assert!(run(vec![[1; 4]]).is_err());
    assert!(run(vec![[2; 4]; 2]).is_err());
    assert_eq!(
        run(vec![[4, 2, 2, 2], [2, 2, 10, 2]]).unwrap()["busyPct"],
        20.
    );
    for page in [4096, 16384] {
        let m = vm([page * 200, page, 100, 10, 20, 5, 50]).unwrap();
        assert_eq!(m["usedBytes"], 115 * page);
        assert_eq!(m["cacheEstimateBytes"], 60 * page);
    }
    assert!(vm([1; 7]).is_err());
    assert_ne!(reading(Ok(json!(0)), 1), reading(Err("denied"), 1));
}
#[test]
fn network_delta_and_rebuild() {
    let mut rates = Rates::default();
    let t = Instant::now();
    let counter = |kind: &str, n| Counter {
        key: kind.into(),
        kind: kind.into(),
        index: 0,
        rx: n,
        tx: 0,
        status: "up".into(),
    };
    let n = 1 << 60;
    let first = rates
        .read(vec![counter("wifi", n), counter("virtual", 0)], t)
        .unwrap();
    assert!(network(&first, None).is_none());
    let next = rates
        .read(
            vec![counter("wifi", n + 15), counter("virtual", 150)],
            t + Duration::from_millis(1500),
        )
        .unwrap();
    assert_eq!(network(&next, None), Some((10, 0)));
    assert_eq!(network(&next, Some("virtual")), Some((100, 0)));
    assert!(network(&next, Some("missing")).is_none());
    for (s, row) in [
        (2, counter("wifi", 0)),
        (3, counter("virtual", 155)),
        (4, counter("wifi", 3)),
    ] {
        assert_eq!(
            network(
                &rates.read(vec![row], t + Duration::from_secs(s)).unwrap(),
                None
            ),
            None
        );
    }
}
#[test]
fn process_identity_and_privacy() {
    let t = Instant::now();
    let mut ranks = Processes::default();
    let mut get = |s, start, private| {
        ranks
            .read(
                vec![Proc {
                    pid: 42,
                    start,
                    cpu: s * 1500000000,
                    bytes: 123,
                    ..Proc::default()
                }],
                t + Duration::from_secs(s),
                private,
                |_, _| {
                    Some(ProcessInfo {
                        name: "com.apple.WebKit.Networking".into(),
                        display_name: Some("Visible Networking".into()),
                        user: Some("owner".into()),
                        threads: Some(2),
                    })
                },
            )
            .unwrap()
    };
    assert!(get(0, 1, false)["rows"][0]["cpu"].is_null());
    let row = &get(2, 1, false)["rows"][0];
    assert_eq!(row["cpu"], 150.);
    assert_eq!(row["pid"], 42);
    assert_eq!(row["user"], "owner");
    assert_eq!(row["name"], "Visible Networking");
    assert_eq!(row["executable"], "com.apple.WebKit.Networking");
    assert_eq!(row["threads"], 2);
    assert!(get(4, 2, true)["rows"][0]["cpu"].is_null());
    let frame = get(6, 2, true);
    assert_eq!(frame["rows"][0]["name"], "#01");
    for k in ["user", "pid", "executable"] {
        assert!(frame["rows"][0].get(k).is_none());
    }
    assert!(!frame.to_string().contains("Visible"));
}
#[test]
fn volume_percentage_uses_system_volume_only() {
    let v = volume(json!({"total":400,"available":70})).unwrap();
    assert_eq!(v["used"], 330);
    assert_eq!(v["usedPct"], 82.5);
    assert!(volume(json!({"total":1,"available":2})).is_err());
    assert!(volume(json!({"total":0,"available":0})).is_err());
}

#[test]
fn disconnected_interfaces_leave_the_sum_and_need_a_new_baseline() {
    let mut rates = Rates::default();
    let now = Instant::now();
    let mut sample = |status: &str, sec| {
        let c = Counter {
            key: "wifi".into(),
            kind: "wifi".into(),
            index: 1,
            status: status.into(),
            rx: 10 * sec,
            tx: sec,
        };
        rates.read(vec![c], now + Duration::from_secs(sec)).unwrap()
    };
    assert_eq!(sample("disabled", 1), json!([]));
    assert_eq!(network(&sample("up", 2), None), None);
    assert_eq!(network(&sample("up", 3), None), Some((10, 1)));
    assert_eq!(sample("down", 4), json!([]));
    assert_eq!(network(&sample("up", 5), None), None);
}
#[test]
fn privacy_change_rejects_late_process_result() {
    let mut slot = Slot::default();
    let now = Instant::now();
    slot.configure(Some(Source::Processes.request(false)), false, now);
    let generation = slot.generation;
    slot.running = Some(now);
    slot.configure(Some(Source::Processes.request(true)), false, now);
    assert!(slot
        .finish(
            Completion {
                idx: 0,
                generation,
                result: Ok(json!(99)),
                sampler: Sampler::default(),
                at: 0
            },
            now
        )
        .is_none());
    assert_eq!(slot.due, Some(now));
}
#[test]
fn trend_history_is_bounded_and_incremental() {
    let mut h = history::History::default();
    for i in 0..400 {
        h.record(Source::Cpu, &reading(Ok(json!({"busyPct":32})), i * 1000));
    }
    let first = h.take(true);
    assert_eq!(first["cpu"].as_array().unwrap().len(), 300);
    assert_eq!(first["cpu"][0], json!([100000, 32, null]));
    h.record(
        Source::Interfaces,
        &reading(
            Ok(json!([
                {"physical":true,"key":"wifi","down":8,"up":2},
                {"physical":false,"key":"tun","down":6,"up":1}
            ])),
            400000,
        ),
    );
    let delta = h.take(false);
    assert_eq!(delta["cpu"], json!([]));
    assert_eq!(delta["network"][0][1][""], json!([8, 2]));
    assert_eq!(delta["network"][0][1]["tun"], json!([6., 1.]));
    assert_eq!(h.take(true)["cpu"], first["cpu"]);
}
#[test]
fn config_migration() {
    use crate::config::{load_or_init_settings, settings_file_path};
    let dir = tempfile::tempdir().unwrap();
    let read = |obj: Value| {
        std::fs::write(settings_file_path(dir.path()), obj.to_string()).unwrap();
        let (app, first) = load_or_init_settings(dir.path());
        assert!(!first);
        assert_eq!(app.controller_url, "local");
        app.monitor
    };
    assert_eq!(
        read(json!({"controllerUrl":"local","showTraySpeed":true})),
        MonitorSettings::legacy()
    );
    for legacy in [json!(false), json!("invalid"), Value::Null] {
        assert_eq!(
            read(json!({"controllerUrl":"local","showTraySpeed":legacy})),
            MonitorSettings::default()
        );
    }
    for v in [
        Value::Null,
        json!(false),
        json!({"enabled":[]}),
        json!({"version":2,"enabled":["network"]}),
    ] {
        assert!(
            read(json!({"controllerUrl":"local","showTraySpeed":true,"monitor":v}))
                .enabled
                .is_empty()
        );
    }
    let v = json!({"version":8,"future":123});
    assert_eq!(
        serde_json::to_value(read(json!({"controllerUrl":"local","monitor":v}))).unwrap(),
        v
    );
    let m = read(
        json!({"controllerUrl":"local","monitor":{"order":["cpu","cpu",3],"enabled":["x","memory","memory"],"intervalSec":4}}),
    );
    assert_eq!(m.order, ["cpu", "network", "memory", "temperature", "disk"]);
    assert_eq!(m.enabled, ["memory"]);
    assert_eq!(m.interval_sec, 2);
}
#[cfg(target_os = "macos")]
#[test]
#[ignore = "developer hardware smoke test, run outside restricted test sandboxes"]
fn native_sources() {
    for source in SOURCES {
        let mut s = Sampler::default();
        let mode = match source {
            Source::Sensors => 19,
            Source::Ssd => 4,
            Source::BatteryTemp => 8,
            Source::Processes => 0,
            _ => 1,
        };
        let mut result = s.sample(source, mode, 0);
        if matches!(source, Source::Cpu | Source::Interfaces | Source::Io) {
            std::thread::sleep(Duration::from_millis(500));
            result = s.sample(source, mode, 0);
        }
        if matches!(
            source,
            Source::Cpu | Source::Memory | Source::Processes | Source::Interfaces
        ) {
            assert!(result.is_ok(), "{source:?}")
        }
        if source == Source::Interfaces {
            let rows = result.unwrap();
            eprintln!("physical present: {}", network(&rows, None).is_some());
        } else if source == Source::Processes {
            let value = result.unwrap();
            let rows = value["rows"].as_array().unwrap();
            let with_threads = rows.iter().filter(|r| r["threads"].is_number()).count();
            let with_user = rows.iter().filter(|r| r["user"].is_string()).count();
            eprintln!(
                "Readable processes: {}, with threads: {with_threads}, with owner: {with_user}",
                rows.len()
            );
            let helpers = rows
                .iter()
                .filter(|r| {
                    r["name"]
                        .as_str()
                        .is_some_and(|s| s.to_lowercase().contains("pico"))
                        && r["executable"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("com.apple."))
                })
                .count();
            eprintln!("Apple helpers matched by Pico display name: {helpers}");
            assert!(rows
                .iter()
                .any(|r| r["pid"] == std::process::id() && r["name"].is_string()));
        } else {
            eprintln!("{source:?} {result:?}");
        }
    }
}

#[test]
fn subscriptions_are_visible_idempotent_and_owned() {
    let monitor = Monitor::default();
    let subscribe = |id| monitor.subscribe(id, Channel::new(|_| Ok(())));
    for id in 1..=20 {
        assert!(subscribe(id).is_err());
        monitor.visibility(true);
        assert!(subscribe(id).is_ok());
        monitor.unsubscribe(id - 1);
        assert_eq!(monitor.view.lock().sub.as_ref().unwrap().id, id);
        monitor.visibility(false);
        monitor.unsubscribe(id);
        assert!(monitor.view.lock().sub.is_none());
    }
}

#[test]
fn process_control_is_scoped_to_the_visible_subscription() {
    let monitor = Monitor::default();
    let start = ProcessControl {
        revision: 1,
        active: true,
    };
    let pause = ProcessControl {
        revision: 2,
        active: false,
    };
    let active = || {
        monitor
            .view
            .lock()
            .sub
            .as_ref()
            .is_some_and(|p| p.processes.active)
    };
    monitor.visibility(true);
    monitor.subscribe(1, Channel::new(|_| Ok(()))).unwrap();
    assert!(!active());
    monitor.set_processes(1, start).unwrap();
    assert!(active());
    monitor.set_processes(1, pause).unwrap();
    monitor.set_processes(1, start).unwrap();
    assert!(!active());
    monitor
        .set_processes(
            1,
            ProcessControl {
                revision: 3,
                active: true,
            },
        )
        .unwrap();
    monitor.subscribe(2, Channel::new(|_| Ok(()))).unwrap();
    assert_eq!(monitor.set_processes(1, start), Err("stale".into()));
    assert!(!monitor.has_subscription(1));
    assert!(monitor.has_subscription(2));
    assert!(!active());
    monitor.set_processes(2, start).unwrap();
    monitor.unsubscribe(2);
    assert_eq!(monitor.set_processes(2, start), Err("stale".into()));
    assert!(!monitor.has_subscription(2));
    assert!(!active());
}

#[test]
fn process_grace_token_cancels_a_stale_background_pause() {
    let monitor = Monitor::default();
    let first = monitor.arm_process_grace();
    assert!(monitor.process_grace_is(first));
    monitor.cancel_process_grace();
    assert!(!monitor.process_grace_is(first));
    let second = monitor.arm_process_grace();
    assert!(monitor.process_grace_is(second));
    assert!(!monitor.process_grace_is(first));
}

#[test]
fn background_hide_and_grace_expiration_notify_closed_and_respect_cancellation() {
    let monitor = Monitor::default();
    let (tx1, mut rx1) = mpsc::unbounded_channel();
    monitor.foreground();
    monitor
        .subscribe(
            1,
            Channel::new(move |msg| {
                if let tauri::ipc::InvokeResponseBody::Json(text) = msg {
                    let _ = tx1.send(serde_json::from_str::<Value>(&text).unwrap());
                }
                Ok(())
            }),
        )
        .unwrap();
    monitor
        .set_processes(
            1,
            ProcessControl {
                revision: 1,
                active: true,
            },
        )
        .unwrap();

    // Foreground invalidates a pending grace token atomically so a late background task cannot hide it.
    let stale_token = monitor.arm_process_grace();
    monitor.foreground();
    assert!(!monitor.expire_process_grace(stale_token, true));
    assert!(monitor.has_subscription(1));
    assert!(monitor.processes_active());
    assert!(rx1.try_recv().is_err());

    // Unfocused (not hidden) grace expiration pauses processes without dropping the subscription.
    let blur_token = monitor.arm_process_grace();
    assert!(monitor.expire_process_grace(blur_token, false));
    assert!(monitor.has_subscription(1));
    assert!(!monitor.processes_active());
    assert!(rx1.try_recv().is_err());

    // Hidden grace expiration drops the subscription and sends a terminal closed frame.
    monitor
        .set_processes(
            1,
            ProcessControl {
                revision: 2,
                active: true,
            },
        )
        .unwrap();
    let hide_token = monitor.arm_process_grace();
    assert!(monitor.expire_process_grace(hide_token, true));
    assert!(!monitor.has_subscription(1));
    assert_eq!(
        monitor.set_processes(
            1,
            ProcessControl {
                revision: 3,
                active: true,
            }
        ),
        Err("stale".into())
    );
    assert_eq!(rx1.try_recv().unwrap(), json!({"epoch": 1, "closed": true}));

    // Immediate hide_background also notifies the frontend channel so no stale sub lingers.
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    monitor.foreground();
    monitor
        .subscribe(
            2,
            Channel::new(move |msg| {
                if let tauri::ipc::InvokeResponseBody::Json(text) = msg {
                    let _ = tx2.send(serde_json::from_str::<Value>(&text).unwrap());
                }
                Ok(())
            }),
        )
        .unwrap();
    monitor.hide_background();
    assert!(!monitor.has_subscription(2));
    assert_eq!(rx2.try_recv().unwrap(), json!({"epoch": 2, "closed": true}));
}

#[test]
fn paused_processes_have_no_timer_and_discard_in_flight_results() {
    let now = Instant::now();
    let mut slot = Slot::default();
    let req = Some(Source::Processes.request(false));
    slot.configure(req, false, now);
    let generation = slot.generation;
    slot.running = Some(now);
    slot.configure(None, false, now);
    assert!(slot.due.is_none() && slot.request.is_none() && slot.sampler.is_none());
    assert!(!slot.configure(None, true, now));
    slot.configure(req, false, now);
    assert!(slot
        .finish(
            Completion {
                idx: 0,
                generation,
                result: Ok(json!("old")),
                sampler: Sampler::default(),
                at: 0
            },
            now
        )
        .is_none());
    assert!(slot.sampler.is_none() && slot.running.is_none());
    assert_eq!(slot.due, Some(now));
}

#[test]
fn background_sources_follow_trends_and_menu_temperature() {
    use Source::*;
    for (preference, expected) in [
        ("cpuMax", Sensors),
        ("gpuMax", Sensors),
        ("battery", BatteryTemp),
        ("ssd", Ssd),
    ] {
        let temperature = Source::temperature(preference);
        let active: Vec<_> = SOURCES
            .into_iter()
            .filter(|src| src.needed_in_background(temperature))
            .collect();
        assert_eq!(active, [Cpu, Memory, Interfaces, expected, Volume]);
    }
}

#[test]
fn timer_matrix_and_slow_samples() {
    let now = Instant::now();
    assert_eq!(
        SOURCES.map(|s| s.request(false).period),
        [1, 1, 5, 1, 3, 5, 300, 30, 300, 5, 30]
    );
    let mut slot = Slot::default();
    let req = Source::Cpu.request(false);
    assert_eq!(req.mode, 1);
    slot.configure(Some(req), false, now);
    slot.last = Some((now, 1));
    assert!(!slot.configure(Some(Source::Cpu.request(true)), false, now));
    assert!(slot.last.is_some());
    slot.running = Some(now);
    let c = Completion {
        idx: 1,
        generation: slot.generation,
        result: Ok(json!(7)),
        sampler: Sampler::default(),
        at: 1,
    };
    let stale = slot.finish(c, now + Duration::from_secs(6)).unwrap();
    assert_eq!(stale["state"], "stale");
    assert!(stale.get("value").is_none());
    assert!(slot.sampler.is_none());
}

#[test]
fn all_processes_including_idle_and_private_names() {
    let rows: Vec<Proc> = (1..=20)
        .map(|pid| Proc {
            pid,
            start: 1,
            bytes: pid * 10,
            cpu: 0,
            ..Default::default()
        })
        .collect();
    let mut ranks = Processes::default();
    let now = Instant::now();
    let mut calls = 0;
    let first = ranks
        .read(rows.clone(), now, false, |_, _| {
            calls += 1;
            Some(ProcessInfo {
                name: "same".into(),
                ..Default::default()
            })
        })
        .unwrap();
    assert_eq!(calls, 20);
    assert_eq!(first["rows"][19]["memory"], 200);
    let next = ranks
        .read(rows, now + Duration::from_secs(3), true, |_, _| panic!())
        .unwrap();
    assert_eq!(next["rows"].as_array().unwrap().len(), 20);
    assert_eq!(next["rows"][0]["cpu"], 0.);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn live_channel_stops_on_hide_even_when_mihomo_is_paused() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::new(dir.path().to_owned(), crate::config::AppSettings::default());
    state.paused.store(true, Ordering::SeqCst);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let job = tokio::spawn(run(None, state.clone()));
    let monitor = &state.monitor;
    monitor.visibility(true);
    monitor
        .subscribe(
            1,
            Channel::new(move |msg| {
                if let tauri::ipc::InvokeResponseBody::Json(text) = msg {
                    let _ = tx.send(serde_json::from_str::<Value>(&text).unwrap());
                }
                Ok(())
            }),
        )
        .unwrap();
    let next = |rx: &mut mpsc::UnboundedReceiver<Value>| rx.try_recv().ok();
    let frame = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let value = rx.recv().await.unwrap();
            if value["samples"]["cpu"]["state"] == "ok" {
                break value;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(frame["epoch"], 1);
    assert!(frame.get("mihomoPaused").is_none());
    assert!(state.wave_subs.read().is_empty());
    assert_eq!(frame["processControl"]["active"], false);
    assert!(frame["samples"].get("processes").is_none());
    monitor
        .set_processes(
            1,
            ProcessControl {
                revision: 1,
                active: true,
            },
        )
        .unwrap();
    let running = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let frame = rx.recv().await.unwrap();
            if frame["samples"].get("processes").is_some() {
                break frame;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(running["processControl"]["active"], true);
    monitor.pause_processes();
    let idle = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(idle["processControl"]["active"], false);
    assert!(idle["samples"].get("processes").is_none());
    monitor
        .set_processes(
            1,
            ProcessControl {
                revision: 2,
                active: true,
            },
        )
        .unwrap();
    monitor.visibility(false);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(next(&mut rx).is_none());
    let (tx, mut reopened) = mpsc::unbounded_channel();
    monitor.visibility(true);
    monitor
        .subscribe(
            2,
            Channel::new(move |msg| {
                if let tauri::ipc::InvokeResponseBody::Json(text) = msg {
                    let _ = tx.send(serde_json::from_str::<Value>(&text).unwrap());
                }
                Ok(())
            }),
        )
        .unwrap();
    let resumed = tokio::time::timeout(Duration::from_millis(900), reopened.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed["epoch"], 2);
    assert_eq!(resumed["samples"]["cpu"]["state"], "ok");
    assert!(resumed["history"]["full"].as_bool().unwrap());
    assert!(resumed["history"]["cpu"].as_array().unwrap().len() >= 3);
    assert!(resumed["samples"].get("processes").is_none());
    assert_eq!(resumed["processControl"]["active"], false);
    state.shutdown_tx.send(true).unwrap();
    job.await.unwrap();
}
