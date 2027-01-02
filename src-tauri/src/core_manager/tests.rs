use super::*;
use crate::config::{load_or_init_settings, settings_file_path};
use futures_util::StreamExt;
use std::{fs, net::Ipv4Addr, sync::atomic::AtomicUsize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
fn app(root: &Path) -> Arc<AppState> {
    let s = AppState::new(root.to_owned(), load_or_init_settings(root).0);
    *s.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    s
}
async fn activate(s: &AppState, text: &str) -> Result<Status> {
    let g = s.core.generation();
    let d = s.import(Some(text.into()), None, g).await?.draft.unwrap();
    s.activate(g, Some(d.id), false, None).await
}

#[test]
fn a1_migration_and_repair() {
    let dir = tempfile::tempdir().unwrap();
    let path = settings_file_path(dir.path());
    let new = app(dir.path());
    assert_eq!(new.core.status().source, Source::Unconfigured);
    assert!(new.core.target().is_err() && !new.core.ready());
    let legacy=br#"{"controllerUrl":"http://localhost","secret":"saved","themeId":"native","privacyMode":true,"language":"en","favoriteNodes":["example"]}"#;
    fs::write(&path, legacy).unwrap();
    let db = crate::db::default_db_path(dir.path());
    let conn = crate::db::open_writer_connection(&db).unwrap();
    conn.execute_batch("CREATE TABLE history_probe(x); INSERT INTO history_probe VALUES (42)")
        .unwrap();
    drop(conn);
    let old = app(dir.path());
    assert_eq!(old.core.target().unwrap().secret, "saved");
    assert!(old.settings.read().privacy_mode);
    assert_eq!(old.settings.read().favorite_nodes, ["example"]);
    assert_eq!(
        fs::read(dir.path().join("settings.v0.bak")).unwrap(),
        legacy
    );
    assert_eq!(
        crate::db::open_writer_connection(&db)
            .unwrap()
            .query_row("SELECT x FROM history_probe", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        42
    );
    for damaged in ["{", r#"{"controllerUrl":"","schemaVersion":99}"#] {
        fs::write(&path, damaged).unwrap();
        let (cfg, first) = load_or_init_settings(dir.path());
        assert!(!first);
        assert_eq!(cfg.source, Source::Repair);
        assert!(persist_settings(dir.path(), &cfg).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
    }
}

struct Listener {
    port: u16,
    hits: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}
async fn serve(exit: Option<&'static str>, body: Option<String>) -> Listener {
    let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let port = server.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let hits = count.clone();
    let task = tokio::spawn(async move {
        while let Ok((mut conn, _)) = server.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            let body = body.clone();
            tokio::spawn(async move {
                if exit.is_some() || body.is_some() {
                    let mut line = Vec::new();
                    while !line.ends_with(b"\r\n\r\n") && line.len() < 8192 {
                        let Ok(byte) = conn.read_u8().await else {
                            return;
                        };
                        line.push(byte);
                    }
                    if let Some(body) = body {
                        conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
                        return;
                    }
                    let text = String::from_utf8_lossy(&line);
                    let addr = text.split_whitespace().nth(1).unwrap();
                    let dest: std::net::SocketAddr = addr.parse().unwrap();
                    assert_eq!(dest.ip(), LOCAL);
                    let mut upstream = TcpStream::connect(dest).await.unwrap();
                    conn.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                        .await
                        .unwrap();
                    upstream.write_all(exit.unwrap().as_bytes()).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut conn, &mut upstream).await;
                } else {
                    let (mut read, mut write) = conn.split();
                    let _ = tokio::io::copy(&mut read, &mut write).await;
                }
            });
        }
    });
    Listener { port, hits, task }
}
async fn request(port: u16, target: u16, expected: &str) -> TcpStream {
    timeout(Duration::from_secs(3),async{
        let mut s=TcpStream::connect((LOCAL,port)).await.unwrap();
        s.write_all(format!("CONNECT 127.0.0.1:{target} HTTP/1.1\r\nHost: 127.0.0.1:{target}\r\n\r\n").as_bytes()).await.unwrap();
        let mut header=vec![];
        while !header.ends_with(b"\r\n\r\n"){
            let Ok(b)=s.read_u8().await else {assert_eq!(expected,"reject");return s};
            header.push(b);
        }
        let id=unique_id();
        let _=s.write_all(id.as_bytes()).await;
        if expected=="reject"{
            assert!(matches!(s.read_u8().await,Err(e) if matches!(e.kind(),std::io::ErrorKind::UnexpectedEof|std::io::ErrorKind::ConnectionReset)));
        }else{
            let mut data=vec![0;id.len()+expected.len()];
            s.read_exact(&mut data).await.unwrap();
            assert_eq!(data,format!("{expected}{id}").as_bytes());
        }
        s
    }).await.expect("timeout is not a rejection")
}

#[tokio::test]
async fn a2_a7_real_routes_modes_reload_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let a = serve(Some("A"), None).await;
    let b = serve(Some("B"), None).await;
    let direct = serve(None, None).await;
    let proxy = serve(None, None).await;
    let block = serve(None, None).await;
    let cfg = include_str!("../../../tests/phase1a.yaml")
        .replace("$A", &a.port.to_string())
        .replace("$B", &b.port.to_string())
        .replace("$DENY", &block.port.to_string())
        .replace("$PROXY", &proxy.port.to_string());
    let external = serve(None, Some(r#"{"version":"test"}"#.into())).await;
    persist_settings(
        root,
        &AppSettings {
            source: Source::External,
            controller_url: format!("http://127.0.0.1:{}", external.port),
            ..Default::default()
        },
    )
    .unwrap();
    let s = app(root);
    let before = s.core.generation();
    let local_file = root.join("input.yaml");
    fs::write(&local_file, &cfg).unwrap();
    let result = activate(&s, &read_profile(&local_file).unwrap())
        .await
        .unwrap();
    fs::remove_file(local_file).unwrap();
    let port = result.port.unwrap();
    let target = s.core.target().unwrap();
    assert!(target.ipc.is_some() && s.expect_core(before).is_err() && s.core.external().is_err());
    let mut ws = target.connections().await.unwrap();
    assert!(ws.next().await.unwrap().unwrap().is_text());
    request(port, direct.port, "").await;
    let mut long = request(port, proxy.port, "A").await;
    let snapshot = target.client.local_json("connections").await.unwrap();
    assert!(
        snapshot["connections"].as_array().unwrap().iter().any(|c| {
            c["chains"] == serde_json::json!(["alpha", "route"]) && c["rule"] == "DstPort"
        }),
        "policy did not match the observed proxy"
    );
    request(port, block.port, "reject").await;
    assert_eq!(block.hits.load(Ordering::SeqCst), 0);
    s.select_checked(&target, "route", "beta").await.unwrap();
    request(port, proxy.port, "B").await;
    s.set_mode_checked(&target, "direct").await.unwrap();
    request(port, proxy.port, "").await;
    s.select_checked(&target, "GLOBAL", "route").await.unwrap();
    s.set_mode_checked(&target, "global").await.unwrap();
    request(port, direct.port, "B").await;
    s.set_mode_checked(&target, "rule").await.unwrap();
    request(port, block.port, "reject").await;
    assert_eq!(block.hits.load(Ordering::SeqCst), 0);
    let sub = serve(None, Some(format!("\u{feff}{cfg}\n# remote\n"))).await;
    let draft = s
        .import(
            None,
            Some(format!("http://127.0.0.1:{}/profile", sub.port)),
            s.core.generation(),
        )
        .await
        .unwrap()
        .draft
        .unwrap();
    assert_eq!(draft.source, "remote");
    let second = s
        .activate(s.core.generation(), Some(draft.id), false, None)
        .await
        .unwrap();
    assert_eq!(result.instance, second.instance);
    assert_eq!(s.ws_session_epoch.load(Ordering::Acquire), 1);
    assert_ne!(result.revision, second.revision);
    long.write_all(b"long").await.unwrap();
    let mut echo = [0; 4];
    long.read_exact(&mut echo).await.unwrap();
    assert_eq!(&echo, b"long");
    assert!(timeout(Duration::from_secs(3), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .is_text());
    drop(ws);
    let mut ws = target.connections().await.unwrap();
    assert!(ws.next().await.unwrap().unwrap().is_text());
    s.paused.store(true, Ordering::Release);
    s.core.offline(true);
    s.select_checked(&target, "route", "beta").await.unwrap();
    s.select_checked(&target, "GLOBAL", "route").await.unwrap();
    s.set_mode_checked(&target, "global").await.unwrap();
    request(port, proxy.port, "B").await;
    s.core.stop().await;
    assert!(!target.ipc.unwrap().exists());
    let reopened = app(root);
    reopened
        .activate(reopened.core.generation(), None, false, None)
        .await
        .unwrap();
    request(port, direct.port, "B").await;
    let e = reopened.core.target().unwrap();
    reopened.set_mode_checked(&e, "rule").await.unwrap();
    request(port, proxy.port, "B").await;
    request(port, direct.port, "").await;
    request(port, block.port, "reject").await;
    assert_eq!(block.hits.load(Ordering::SeqCst), 0);
    assert_eq!(a.hits.load(Ordering::SeqCst), 1);
    assert_eq!(b.hits.load(Ordering::SeqCst), 5);
    reopened
        .leave_core(reopened.core.generation(), true)
        .await
        .unwrap();
    assert!(reopened.core.target().unwrap().ipc.is_none());
    assert!(TcpStream::connect((LOCAL, port)).await.is_err());
}

const DIRECT: &str = "rules: ['MATCH,DIRECT']\n";
fn active(root: &Path) -> Version {
    Index::load(root).unwrap().active.unwrap()
}

#[tokio::test]
async fn a3_reload_success_is_not_proof_of_port_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let home = root.join("mihomo");
    let s = app(root);
    let echo = serve(None, None).await;
    let status = activate(&s, DIRECT).await.unwrap();
    let old = active(root);
    let e = s.core.target().unwrap();
    for tcp in [true, false] {
        let port = verify::available(0).unwrap();
        let occupied_tcp = tcp.then(|| std::net::TcpListener::bind((LOCAL, port)).unwrap());
        let occupied_udp = (!tcp).then(|| std::net::UdpSocket::bind((LOCAL, port)).unwrap());
        assert_eq!(
            verify::available(port).unwrap_err(),
            if tcp { "tcp_conflict" } else { "udp_conflict" }
        );
        // Bypass the early bind check to reproduce a race between -t and PUT.
        let (v, bytes) = profile::render(root, &old.draft, port, true).unwrap();
        let bundle = s.core.bundle.read().clone();
        process::preflight(root, &bundle, &v, &bytes, &s.core.log)
            .await
            .unwrap();
        private_dir(&home.join("revisions").join(&v.id)).unwrap();
        let path = runtime(&home, &v.id);
        atomic(&path, &bytes).unwrap();
        e.client.reload(&path).await.unwrap();
        assert_eq!(
            e.client.fetch_version(&e.url, "").await.unwrap(),
            status.version
        );
        let mut slot = s.core.running.lock().await;
        assert_eq!(
            verify::running(slot.as_ref().unwrap(), &v, &bytes, None)
                .await
                .unwrap_err(),
            "port_owner"
        );
        s.run_checked(&mut slot, &old, &s.version_bytes(&old).unwrap())
            .await
            .unwrap();
        drop(slot);
        assert_eq!(active(root).id, old.id);
        request(old.port, echo.port, "").await;
        if let Some(sock) = occupied_tcp {
            let _client = TcpStream::connect((LOCAL, port)).await.unwrap();
            sock.set_nonblocking(true).unwrap();
            let listener = TcpListener::from_std(sock).unwrap();
            timeout(Duration::from_secs(2), listener.accept())
                .await
                .unwrap()
                .unwrap();
        }
        if let Some(sock) = occupied_udp {
            assert_eq!(sock.local_addr().unwrap().port(), port);
            assert_eq!(sock.send_to(b"ok", (LOCAL, port)).unwrap(), 2);
        }
    }
    s.core.stop().await;
}

#[tokio::test]
async fn a4_required_sources_and_offline_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let echo = serve(None, None).await;
    for (bad,reason) in [
        ("proxies: []","no_rules"),
        ("proxy-groups: [{name: route, type: select, proxies: []}]\nrules: ['MATCH,route']", "empty_group"),
        ("proxy-providers: {pool: {type: inline, payload: []}}\nrules: ['MATCH,DIRECT']", "empty_provider"),
        ("rule-providers: {set: {type: inline, behavior: domain, payload: []}}\nrules: ['RULE-SET,set,REJECT']", "empty_provider"),
        ("rules: ['RULE-SET,not-defined,REJECT']", "preflight"),
        ("tun: {enable: true}\nrules: ['MATCH,DIRECT']", "host_access"),
    ] {
        assert_eq!(activate(&s,bad).await.err().as_deref(),Some(reason));
        assert!(!s.core.ready());
    }
    let proxies = serve(
        None,
        Some(format!(
            "proxies: [{{name: upstream, type: http, server: 127.0.0.1, port: {}}}]",
            echo.port
        )),
    )
    .await;
    let rules = serve(None, Some("payload:\n  - '+.invalid'\n".into())).await;
    let config = format!(
        "proxy-providers:
  pool: {{type: http, url: 'http://127.0.0.1:{}/p', path: '../../unsafe', interval: 3600}}
rule-providers:
  set: {{type: http, url: 'http://127.0.0.1:{}/r', behavior: domain, interval: 3600}}
proxy-groups: [{{name: route, type: select, use: [pool]}}]
rules: ['IP-CIDR,127.0.0.0/8,DIRECT,no-resolve','RULE-SET,set,REJECT','MATCH,route']",
        proxies.port, rules.port
    );
    activate(&s, &config).await.unwrap();
    let old = active(root);
    assert_eq!(old.caches.len(), 2);
    assert!(!root.join("unsafe").exists());
    request(old.port, echo.port, "").await;
    proxies.task.abort();
    rules.task.abort();
    let _ = tokio::join!(proxies.task, rules.task);
    assert_eq!(
        activate(&s, &config.replace("/p'", "/other'"))
            .await
            .err()
            .as_deref(),
        Some("provider")
    );
    s.core.stop().await;
    let reopened = app(root);
    reopened
        .activate(reopened.core.generation(), None, false, None)
        .await
        .unwrap();
    request(old.port, echo.port, "").await;
    reopened.core.stop().await;
    for cache in &old.caches {
        let path = root.join("mihomo/revisions").join(&old.id).join(&cache.key);
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let missing = app(root);
        assert_eq!(
            missing
                .activate(missing.core.generation(), None, false, None)
                .await
                .err()
                .as_deref(),
            Some("missing_file")
        );
        assert!(!missing.core.ready());
        atomic(&path, &original).unwrap();
    }
}

#[tokio::test]
async fn a5_interrupted_commit_and_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let echo = serve(None, None).await;
    activate(&s, DIRECT).await.unwrap();
    let old = active(root);
    let g = s.core.generation();
    assert!(s.import(Some("rules: [".into()), None, g).await.is_err());
    let draft = s
        .import(Some(format!("{DIRECT}# missing")), None, g)
        .await
        .unwrap()
        .draft
        .unwrap();
    fs::remove_file(root.join("profiles").join(&draft.id).join("original.yaml")).unwrap();
    assert_eq!(
        s.activate(g, Some(draft.id), false, None)
            .await
            .err()
            .as_deref(),
        Some("missing_file")
    );
    let home = root.join("mihomo");
    let geo = home.join("geosite.dat");
    let candidate = "rules: ['GEOSITE,google,DIRECT','MATCH,REJECT']";
    let draft = s
        .import(Some(candidate.into()), None, s.core.generation())
        .await
        .unwrap()
        .draft
        .unwrap();
    let (v, bytes) = profile::render(root, &draft, old.port, true).unwrap();
    let bundle = s.core.bundle.read().clone();
    process::preflight(root, &bundle, &v, &bytes, &s.core.log)
        .await
        .unwrap();
    assert!(!geo.exists());
    assert!(fs::read_dir(root.join("staging")).unwrap().next().is_none());
    let change = format!("{DIRECT}# edited");
    for fault in ["reload_unknown", "storage"] {
        *s.core.fault.lock() = Some(fault);
        assert_eq!(activate(&s, &change).await.err().as_deref(), Some(fault));
        assert_eq!(active(root).id, old.id);
        request(old.port, echo.port, "").await;
    }
    s.core.stop().await;
    let pending = root.join("recovery/pending");
    let index = Index::load(root).unwrap();
    let record = serde_json::json!({"old":old.id,"new":unique_id(),"serial":index.serial});
    save(&pending, &record).unwrap();
    let restart = app(root);
    restart
        .activate(restart.core.generation(), None, false, None)
        .await
        .unwrap();
    assert!(!pending.exists());
    assert_eq!(active(root).id, old.id);
    request(old.port, echo.port, "").await;
    activate(&restart, &change).await.unwrap();
    let next = Index::load(root).unwrap();
    let new_id = next.active.unwrap().id;
    assert_ne!(old.id, new_id);
    restart.core.stop().await;
    save(
        &pending,
        &serde_json::json!({"old":old.id,"new":new_id,"serial":index.serial}),
    )
    .unwrap();
    let final_state = app(root);
    final_state
        .activate(final_state.core.generation(), None, false, None)
        .await
        .unwrap();
    assert_eq!(active(root).id, new_id);
    assert_eq!(Index::load(root).unwrap().serial, next.serial);
    assert!(!pending.exists());
    request(old.port, echo.port, "").await;
    final_state.core.stop().await;
}

#[tokio::test]
async fn a6_locks_pid_and_private_instances() {
    let dir = tempfile::tempdir().unwrap();
    let production = dir.path().join("reserved");
    let sibling = dir.path().join("release-fixture");
    let long = dir.path().join("长路径".repeat(16));
    let (root, _lock) = lock_root(&production, Some(sibling.clone())).unwrap();
    assert_eq!(
        lock_root(&production, Some(sibling.clone())).unwrap_err(),
        "instance_busy"
    );
    assert!(lock_root(&root, Some(sibling.clone())).is_err());
    #[cfg(unix)]
    {
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        assert!(lock_root(&root, Some(alias.clone())).is_err());
        assert!(lock_root(&root, Some(alias.join("child"))).is_err());
        assert!(!root.join("child").exists());
    }
    let (dev, _dev_lock) = lock_root(&root, Some(long)).unwrap();
    init_dirs(&dev).unwrap();
    let record = dev.join("recovery/child.json");
    save(
        &record,
        &serde_json::json!({"pid":std::process::id(),"id":unique_id()}),
    )
    .unwrap();
    let s = app(&dev);
    assert_eq!(activate(&s, DIRECT).await.err().as_deref(), Some("owner"));
    assert!(record.exists());
    fs::remove_file(record).unwrap();
    let other = app(&root);
    let one = activate(&other, DIRECT).await.unwrap();
    let two = activate(&s, DIRECT).await.unwrap();
    assert_ne!(one.instance, two.instance);
    assert_ne!(one.port, two.port);
    assert_ne!(s.db_path, other.db_path);
    let ipc = s.core.target().unwrap().ipc.unwrap();
    assert_ne!(other.core.target().unwrap().ipc.as_ref(), Some(&ipc));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert!(ipc.as_os_str().len() < if cfg!(target_os = "macos") { 104 } else { 108 });
        let dir = ipc.parent().unwrap();
        check(dir, true).unwrap();
        assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
        assert!(!ipc.starts_with(&dev));
        if std::env::var_os("PICO_CI_CHECK_OTHER_UID").is_some() {
            // Hosted Unix CI runners only. Never prompt or change any ACLs.
            let status = std::process::Command::new("/usr/bin/sudo")
                .current_dir("/")
                .args([
                    "-n",
                    "-u",
                    "nobody",
                    "/usr/bin/python3",
                    "-ISc",
                    r#"
import os, socket, sys
assert os.geteuid() != 0
with socket.socket(socket.AF_UNIX) as client:
    client.settimeout(2)
    try:
        client.connect(sys.argv[1])
    except PermissionError:
        sys.exit(0)
sys.exit('unexpected access to the control socket')
"#,
                ])
                .arg(&ipc)
                .status()
                .unwrap();
            assert!(status.success());
        }
        assert_eq!(
            settings_file_path(&dev).metadata().unwrap().mode() & 0o777,
            0o600
        );
        if dir.metadata().unwrap().uid() != 0 {
            assert_eq!(check(Path::new("/"), true).unwrap_err(), "permissions");
        }
    }
    #[cfg(windows)]
    {
        let probe_ipc = process::private_ipc(&dev.join("mihomo")).unwrap();
        let sddl = probe_ipc.sddl();
        assert!(sddl.starts_with("D:P(A;;GRGW;;;S-"));
        assert!(!sddl.contains(";;;WD") && !sddl.contains(";;;BU"));
    }
    s.core.stop().await;
    request(one.port.unwrap(), serve(None, None).await.port, "").await;
    other.core.stop().await;
}

async fn until(label: &str, ready: impl Fn() -> bool) {
    timeout(Duration::from_secs(8), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(35)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timeout: {label}"));
}

async fn transfer(conn: &mut TcpStream, count: usize) {
    let bytes = vec![b'a'; count];
    timeout(Duration::from_secs(3), async {
        conn.write_all(&bytes).await.unwrap();
        let mut received = vec![0; count];
        conn.read_exact(&mut received).await.unwrap();
        assert_eq!(bytes, received);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a7_collector_survives_reload_pause_window_loss_and_ws_reconnect() {
    use crate::db::coverage::CoverageState;
    let dir = tempfile::tempdir().unwrap();
    let s = app(dir.path());
    let status = activate(&s, DIRECT).await.unwrap();
    let echo = serve(None, None).await;
    // Keep a single connection open before the first frame (baseline only).
    let mut conn = request(status.port.unwrap(), echo.port, "").await;
    let tick = || s.runtime.read().latest_tick.clone();
    let epoch = || s.ws_session_epoch.load(Ordering::Acquire);
    let totals = || {
        let t = tick();
        (t.today_direct_up, t.today_direct_down)
    };
    crate::collector::engine::spawn_collector_loop(s.clone());
    until("baseline", || tick().connected && tick().active_conns == 1).await;
    assert_eq!(totals(), (0, 0));
    transfer(&mut conn, 103).await;
    until("first delta", || totals().0 >= 103).await;
    assert_eq!(totals(), (103, 103));
    let session = epoch();
    *s.switch_check.write() = Some(crate::state::build_proxy_switch_check(
        1,
        "route".into(),
        None,
        "alpha".into(),
        chrono::Utc::now().timestamp(),
        session,
        vec![],
    ));
    let second = activate(&s, &format!("{DIRECT}# new version"))
        .await
        .unwrap();
    assert_eq!(status.instance, second.instance);
    assert_eq!(session, epoch());
    assert!(s.expect_core(status.generation).is_err() && s.switch_check.read().is_none());
    s.wave_subs
        .write()
        .insert(1, tauri::ipc::Channel::new(|_| Ok(())));
    crate::macos::window::detach_main_window(&s);
    assert!(s.wave_subs.read().is_empty());
    transfer(&mut conn, 57).await;
    until("hot reload delta", || totals().0 >= 160).await;
    assert_eq!(totals(), (160, 160));
    s.paused.store(true, Ordering::Release);
    let coverage = || s.live_coverage.read().open.as_ref().map(|v| v.state);
    until("pause gap", || coverage() == Some(CoverageState::Paused)).await;
    transfer(&mut conn, 79).await;
    s.paused.store(false, Ordering::Release);
    until("resume", || coverage() == Some(CoverageState::Active)).await;
    assert_eq!(totals(), (160, 160));
    let before = tick().ts;
    let endpoint = s.core.target().unwrap();
    s.core.endpoint.send_replace(Some(endpoint.clone()));
    until("new WS baseline", || {
        epoch() > session && tick().connected && tick().ts > before && tick().active_conns == 1
    })
    .await;
    transfer(&mut conn, 137).await;
    until("reconnect delta", || totals().0 >= 297).await;
    assert_eq!(totals(), (297, 297));
    assert_eq!(s.core.status().instance, status.instance);
    s.shutdown_tx.send_replace(true);
    until("flush", || *s.flush_done_tx.borrow()).await;
    s.core.stop().await;
}

#[tokio::test]
async fn a7_corrupt_database_does_not_disable_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    let s = app(dir.path());
    fs::create_dir_all(s.db_path.parent().unwrap()).unwrap();
    fs::write(&s.db_path, [0x5a; 4096]).unwrap();
    crate::collector::engine::spawn_collector_loop(s.clone());
    until("storage offline", || s.core.status().statistics_offline).await;
    let status = activate(&s, DIRECT).await.unwrap();
    let e = s.core.target().unwrap();
    s.set_mode_checked(&e, "direct").await.unwrap();
    request(status.port.unwrap(), serve(None, None).await.port, "").await;
    assert!(s.core.status().statistics_offline);
    s.core.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a5_supervisor_recovers_only_its_own_child() {
    let dir = tempfile::tempdir().unwrap();
    let s = app(dir.path());
    let supervisor = tokio::spawn(s.clone().supervise());
    tokio::task::yield_now().await;
    let first = activate(&s, DIRECT).await.unwrap();
    {
        let slot = s.core.running.lock().await;
        let child = slot.as_ref().unwrap();
        assert_eq!(Some(&child.id), first.instance.as_ref());
        assert!(child.alive());
        // SAFETY: only the unreaped child of this single-threaded test.
        // No PID is read from disk. The waiter cannot run until we yield.
        assert_eq!(unsafe { libc::kill(child.pid as i32, libc::SIGKILL) }, 0);
    }
    until("managed restart", || {
        let status = s.core.status();
        status.instance.is_some() && status.instance != first.instance && !status.busy
    })
    .await;
    let status = s.core.status();
    assert_eq!(first.port, status.port);
    assert_eq!(first.revision, status.revision);
    assert!(s.expect_core(first.generation).is_err());
    request(status.port.unwrap(), serve(None, None).await.port, "").await;
    s.leave_core(status.generation, false).await.unwrap();
    assert!(s.core.target().is_err() && !s.core.ready());
    supervisor.abort();
}

#[test]
fn a4_restricted_fields_and_yaml_fidelity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_dirs(root).unwrap();
    let profile = br#"base: &http
  type: http
  server: example.invalid
proxies:
  - <<: *http
    name: 'n: #1'
    port: 443
    reality-opts: { short-id: '000123' }
allow-lan: true
external-controller: localhost
external-controller-unix: forbidden
secret: placeholder
dns: { enable: false, listen: localhost }
profile: { store-selected: true, store-fake-ip: true }
rules: ['DOMAIN,example.invalid,n: #1','MATCH,DIRECT']"#;
    let draft = profile::preview(profile, "local", true).unwrap();
    assert!(draft.issue.is_none());
    assert_eq!(
        draft
            .overrides
            .iter()
            .filter(|s| s.as_str() == "external-*")
            .count(),
        1
    );
    assert!(!serde_json::to_string(&draft)
        .unwrap()
        .contains("placeholder"));
    profile::store(root, &draft, profile).unwrap();
    let (_, runtime) = profile::render(root, &draft, verify::available(0).unwrap(), true).unwrap();
    let cfg: serde_yaml::Value = serde_yaml::from_slice(&runtime).unwrap();
    assert_eq!(cfg["proxies"][0]["type"], "http");
    assert_eq!(cfg["proxies"][0]["reality-opts"]["short-id"], "000123");
    assert_eq!(cfg["rules"][0], "DOMAIN,example.invalid,n: #1");
    assert_eq!(cfg["profile"]["store-selected"], false);
    assert_eq!(cfg["profile"]["store-fake-ip"], true);
    assert_eq!(cfg["allow-lan"], false);
    assert!(cfg["external-controller"].is_null() && cfg["external-controller-unix"].is_null());
    assert!(cfg["secret"].is_null() && cfg["dns"]["listen"].is_null());
    assert_eq!(
        fs::read(root.join("profiles").join(&draft.id).join("original.yaml")).unwrap(),
        profile
    );
    for body in [
        "proxies: [{type: ss, plugin-opts: {certificate: '/tmp/example'}}]",
        "proxy-providers: {pool: {type: file, path: '../outside'}}",
        "ntp: {write-to-system: true}",
        "listeners: [{type: http}]",
    ] {
        assert!(
            profile::preview(format!("{body}\n{DIRECT}").as_bytes(), "local", true)
                .unwrap()
                .issue
                .is_some()
        );
    }
    for body in [
        "<html>invalid</html>",
        "rules: []\nrules: []",
        "!!invalid []",
    ] {
        assert!(profile::preview(body.as_bytes(), "remote", true).is_err());
    }
}

#[test]
fn p0_instance_lock_releases_for_restart() {
    let dir = tempfile::tempdir().unwrap();
    let production = dir.path().join("reserved");
    let target = dir.path().join("pico-data");
    let (root, lock) = lock_root(&production, Some(target.clone())).unwrap();
    let managed = InstanceLock::new(lock);
    assert_eq!(
        lock_root(&production, Some(target.clone())).unwrap_err(),
        "instance_busy"
    );
    managed.release();
    let (reacquired, _lock2) = lock_root(&production, Some(target)).unwrap();
    assert_eq!(reacquired, root);
}

#[tokio::test]
async fn p0_port_conflict_suggests_candidate_and_rebinds_offline() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let echo = serve(None, None).await;
    let proxy_a = serve(Some("A"), None).await;
    let proxy_b = serve(Some("B"), None).await;
    let providers = serve(
        None,
        Some(format!(
            "proxies:\n  - {{name: alpha, type: http, server: 127.0.0.1, port: {}}}\n  - {{name: beta, type: http, server: 127.0.0.1, port: {}}}\n",
            proxy_a.port, proxy_b.port
        )),
    )
    .await;
    let rules = serve(None, Some("payload:\n  - '+.invalid'\n".into())).await;
    let config = format!(
        "proxy-providers:
  pool: {{type: http, url: 'http://127.0.0.1:{}/p', interval: 3600}}
rule-providers:
  set: {{type: http, url: 'http://127.0.0.1:{}/r', behavior: domain, interval: 3600}}
proxy-groups: [{{name: route, type: select, use: [pool]}}]
rules:
  - DOMAIN,example.invalid,route
  - RULE-SET,set,REJECT
  - DST-PORT,{},route
  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
  - MATCH,REJECT",
        providers.port, rules.port, echo.port
    );
    let first = activate(&s, &config).await.unwrap();
    let old_port = first.port.unwrap();
    let e = s.core.target().unwrap();
    s.select_checked(&e, "route", "beta").await.unwrap();
    request(old_port, echo.port, "B").await;
    // Take provider servers offline and stop core to simulate reboot with a port collision.
    providers.task.abort();
    rules.task.abort();
    let _ = tokio::join!(providers.task, rules.task);
    s.core.stop().await;

    let blocker = std::net::TcpListener::bind((LOCAL, old_port)).unwrap();
    let reopened = app(root);
    assert_eq!(
        reopened
            .activate(reopened.core.generation(), None, false, None)
            .await
            .err()
            .as_deref(),
        Some("tcp_conflict")
    );
    let status = reopened.core.status();
    assert!(status.diagnostics[0].ends_with(" port_conflict"));
    let suggested = status.candidate_port.expect("must suggest free port");
    assert_ne!(suggested, old_port);
    // Reject privileged port.
    assert_eq!(
        reopened
            .activate(reopened.core.generation(), None, true, Some(80))
            .await
            .err()
            .as_deref(),
        Some("invalid_port")
    );
    // Rebind offline using the candidate port; preserves verified snapshots & node selection.
    let rebound = reopened
        .activate(reopened.core.generation(), None, true, Some(suggested))
        .await
        .unwrap();
    assert_eq!(rebound.port, Some(suggested));
    assert!(rebound.diagnostics[0].ends_with(" mixed_ready"));
    assert!(rebound.diagnostics[1].ends_with(" ipc"));
    assert!(rebound.diagnostics.iter().any(|d| d.ends_with(" error")));
    assert!(rebound.candidate_port.is_none());
    request(suggested, echo.port, "B").await;
    // Verify changing port while running rolls back cleanly if target port is occupied.
    let busy_port = verify::available(0).unwrap();
    let _busy = std::net::TcpListener::bind((LOCAL, busy_port)).unwrap();
    assert_eq!(
        reopened
            .activate(reopened.core.generation(), None, true, Some(busy_port))
            .await
            .err()
            .as_deref(),
        Some("tcp_conflict")
    );
    assert_eq!(reopened.core.status().port, Some(suggested));
    request(suggested, echo.port, "B").await;
    drop(blocker);
    reopened.core.stop().await;
}

#[tokio::test]
async fn p0_hot_reload_handles_real_rules_without_loopback_restriction() {
    // Verify hot reload against real Mihomo with leading DOMAIN + domain RULE-SET + GEOIP,LAN,
    // and switching to a profile without any loopback direct rule.
    let dir = tempfile::tempdir().unwrap();
    let s = app(dir.path());
    let first = activate(&s, DIRECT).await.unwrap();
    let echo = serve(None, None).await;
    let proxy = serve(Some("P"), None).await;
    let next_cfg = format!(
        "proxies:
  - {{name: p1, type: http, server: 127.0.0.1, port: {}}}
proxy-groups:
  - {{name: route, type: select, proxies: [p1]}}
rule-providers:
  ads: {{type: inline, behavior: domain, payload: ['+.ads.invalid']}}
rules:
  - DOMAIN,example.invalid,route
  - DOMAIN-SUFFIX,test.invalid,route
  - RULE-SET,ads,REJECT
  - IP-CIDR,192.168.0.0/16,DIRECT,no-resolve
  - GEOIP,LAN,DIRECT,no-resolve
  - MATCH,route",
        proxy.port
    );
    let second = activate(&s, &next_cfg).await.unwrap();
    assert_eq!(first.instance, second.instance);
    let runtime_yaml = s.read_active_runtime_yaml().unwrap();
    assert_eq!(runtime_yaml.port, second.port.unwrap());
    assert!(runtime_yaml.yaml.contains("bind-address: 127.0.0.1"));
    assert!(runtime_yaml.yaml.contains("GEOIP,LAN,DIRECT,no-resolve"));
    request(second.port.unwrap(), echo.port, "").await;
    // Profiles without loopback direct rules can now hot-reload without being blocked.
    let third = activate(&s, "rules: ['MATCH,REJECT']").await.unwrap();
    assert_eq!(second.instance, third.instance);
    s.core.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn p0_supervisor_falls_back_to_previous_and_stops_on_non_retryable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let supervisor = tokio::spawn(s.clone().supervise());
    tokio::task::yield_now().await;
    let v1 = activate(&s, DIRECT).await.unwrap();
    let v1_id = v1.revision.clone().unwrap();
    let v2 = activate(&s, &format!("{DIRECT}# v2")).await.unwrap();
    let v2_id = v2.revision.clone().unwrap();
    assert_ne!(v1_id, v2_id);
    assert_eq!(
        Index::load(root).unwrap().previous.as_ref().map(|v| &v.id),
        Some(&v1_id)
    );

    // Inject persistent retryable failure on v2, then kill child: after 3 retries
    // the supervisor must fall back once to previous (v1) and restore forwarding.
    *s.core.fault_for_version.lock() = Some((v2_id.clone(), "launch"));
    {
        let slot = s.core.running.lock().await;
        let child = slot.as_ref().unwrap();
        // SAFETY: unreaped child owned by this test.
        assert_eq!(unsafe { libc::kill(child.pid as i32, libc::SIGKILL) }, 0);
    }
    until("fallback to previous", || {
        let status = s.core.status();
        status.instance.is_some() && status.revision.as_deref() == Some(&v1_id) && !status.busy
    })
    .await;
    assert!(Index::load(root).unwrap().previous.is_none());
    request(
        s.core.status().port.unwrap(),
        serve(None, None).await.port,
        "",
    )
    .await;

    // Non-retryable error must stop retrying immediately and surface error.
    *s.core.fault_for_version.lock() = Some((v1_id.clone(), "binary"));
    {
        let slot = s.core.running.lock().await;
        let child = slot.as_ref().unwrap();
        // SAFETY: unreaped child owned by this test.
        assert_eq!(unsafe { libc::kill(child.pid as i32, libc::SIGKILL) }, 0);
    }
    until("non-retryable stop", || {
        let status = s.core.status();
        status.instance.is_none() && status.error.as_deref() == Some("binary") && !status.busy
    })
    .await;
    s.core.fault_for_version.lock().take();
    supervisor.abort();
}

#[tokio::test]
async fn p0_owner_conflict_verification_and_clear() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let first = activate(&s, DIRECT).await.unwrap();
    let record = root.join("recovery/child.json");
    assert!(record.exists());
    // While our real child is genuinely running, clear_owner_record must refuse.
    assert_eq!(
        process::clear_owner_record(root).await.err().as_deref(),
        Some("owner")
    );
    assert!(record.exists());
    s.core.stop().await;
    assert!(!record.exists());

    // Simulate PID reuse after crash: live PID is this test binary, not pico-mihomo,
    // and recorded IPC socket is dead.
    let stale_ipc_dir = root.join("mihomo/pc-stale");
    private_dir(&stale_ipc_dir).unwrap();
    let stale_sock = stale_ipc_dir.join("m.sock");
    fs::write(&stale_sock, b"").unwrap();
    save(
        &record,
        &serde_json::json!({
            "pid": std::process::id(),
            "id": unique_id(),
            "exe": process::binary().unwrap(),
            "ipc": stale_sock,
        }),
    )
    .unwrap();
    assert_eq!(
        s.activate(s.core.generation(), None, false, None)
            .await
            .err()
            .as_deref(),
        Some("owner")
    );
    assert!(s.core.status().owner_conflict);
    assert!(record.exists());

    // Explicit user repair clears the stale PID-reused record and orphaned pc- dir.
    let cleared = s.clear_owner_conflict(s.core.generation()).await.unwrap();
    assert!(!cleared.owner_conflict && cleared.error.is_none());
    assert!(!record.exists());
    #[cfg(unix)]
    assert!(!stale_ipc_dir.exists());

    // Core can now start cleanly on its saved version.
    let restarted = s
        .activate(s.core.generation(), None, false, None)
        .await
        .unwrap();
    assert_eq!(restarted.port, first.port);
    s.core.stop().await;
}

async fn socks5_request(port: u16, target: u16, expected: &str) -> TcpStream {
    timeout(Duration::from_secs(3), async {
        let mut s = TcpStream::connect((LOCAL, port)).await.unwrap();
        s.write_all(&[5, 1, 0]).await.unwrap();
        let mut greeting = [0u8; 2];
        s.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 0]);
        let [hi, lo] = target.to_be_bytes();
        s.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, hi, lo])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        if s.read_exact(&mut reply).await.is_err() || reply[1] != 0 {
            assert_eq!(expected, "reject");
            return s;
        }
        let id = unique_id();
        let _ = s.write_all(id.as_bytes()).await;
        if expected == "reject" {
            assert!(matches!(
                s.read_u8().await,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
                    )
            ));
        } else {
            let mut data = vec![0; id.len() + expected.len()];
            s.read_exact(&mut data).await.unwrap();
            assert_eq!(data, format!("{expected}{id}").as_bytes());
        }
        s
    })
    .await
    .expect("timeout is not a rejection")
}

#[test]
fn p1_a1_downgrade_modify_and_reupgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = settings_file_path(dir.path());
    let first_v0 = br#"{"controllerUrl":"http://127.0.0.1:9090","secret":"s1","language":"en","privacyMode":true,"favoriteNodes":["NodeA"]}"#;
    fs::write(&path, first_v0).unwrap();
    let (migrated, first_run) = load_or_init_settings(dir.path());
    assert!(!first_run && migrated.source == Source::External && migrated.schema_version == 1);
    assert_eq!(
        fs::read(dir.path().join("settings.v0.bak")).unwrap(),
        first_v0
    );

    // Simulate user downgrading to v0 and changing preferences in the older app.
    let edited_v0 = br#"{"controllerUrl":"http://127.0.0.1:9090","secret":"s1","language":"zh","privacyMode":false,"favoriteNodes":["NodeB"]}"#;
    fs::write(&path, edited_v0).unwrap();
    let (reupgraded, first_run) = load_or_init_settings(dir.path());
    assert!(!first_run);
    assert_eq!(reupgraded.source, Source::External);
    assert_eq!(reupgraded.schema_version, 1);
    assert_eq!(reupgraded.language, "zh");
    assert!(!reupgraded.privacy_mode);
    assert_eq!(reupgraded.favorite_nodes, ["NodeB"]);
    // Original v0 backup stays untouched; latest pre-reupgrade snapshot is also preserved.
    assert_eq!(
        fs::read(dir.path().join("settings.v0.bak")).unwrap(),
        first_v0
    );
    assert_eq!(
        fs::read(dir.path().join("settings.v0.reupgrade.bak")).unwrap(),
        edited_v0
    );
}

#[tokio::test]
async fn p1_a2_socks5_routes_url_guards_and_cjk_groups() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let proxy_a = serve(Some("A"), None).await;
    let proxy_b = serve(Some("B"), None).await;
    let direct = serve(None, None).await;
    let proxied = serve(None, None).await;
    let blocked = serve(None, None).await;

    let group_name = "香港 分组/01 | 测试";
    let node_a = "节点 #1 %20";
    let node_b = "日本-节点/02";
    let cfg = format!(
        "mode: rule
proxies:
  - {{ name: '{node_a}', type: http, server: 127.0.0.1, port: {} }}
  - {{ name: '{node_b}', type: http, server: 127.0.0.1, port: {} }}
proxy-groups:
  - {{ name: '{group_name}', type: select, proxies: ['{node_a}', '{node_b}'] }}
rules:
  - DST-PORT,{},REJECT
  - 'DST-PORT,{},{group_name}'
  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
  - MATCH,REJECT
",
        proxy_a.port, proxy_b.port, blocked.port, proxied.port
    );
    let status = activate(&s, &cfg).await.unwrap();
    let port = status.port.unwrap();
    // Verify real SOCKS5 direct, proxy A, and reject.
    socks5_request(port, direct.port, "").await;
    socks5_request(port, proxied.port, "A").await;
    socks5_request(port, blocked.port, "reject").await;
    assert_eq!(blocked.hits.load(Ordering::SeqCst), 0);

    // Select CJK/special node name, verify SOCKS5 routes to B, then reopen and verify persistence.
    let target = s.core.target().unwrap();
    s.select_checked(&target, group_name, node_b).await.unwrap();
    socks5_request(port, proxied.port, "B").await;
    s.core.stop().await;

    let reopened = app(root);
    reopened
        .activate(reopened.core.generation(), None, false, None)
        .await
        .unwrap();
    socks5_request(port, proxied.port, "B").await;
    socks5_request(port, direct.port, "").await;
    socks5_request(port, blocked.port, "reject").await;
    assert_eq!(blocked.hits.load(Ordering::SeqCst), 0);

    // Real HTTP URL download boundary checks.
    let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let http_port = server.local_addr().unwrap().port();
    let mock_http = tokio::spawn(async move {
        while let Ok((mut conn, _)) = server.accept().await {
            tokio::spawn(async move {
                let mut req = Vec::new();
                while !req.ends_with(b"\r\n\r\n") && req.len() < 4096 {
                    let Ok(b) = conn.read_u8().await else {
                        return;
                    };
                    req.push(b);
                }
                let line = String::from_utf8_lossy(&req);
                let path = line.split_whitespace().nth(1).unwrap_or("/");
                let resp = match path {
                    "/cross-origin" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{http_port}/ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/loop1" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{http_port}/loop2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/loop2" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{http_port}/loop3\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/loop3" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{http_port}/loop4\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/loop4" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{http_port}/ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/huge" => {
                        let too_big = profile::LIMIT + 1;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {too_big}\r\nConnection: close\r\n\r\n"
                        )
                    }
                    "/html" => {
                        let body = "<html><body>Sign in</body></html>";
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    _ => "HTTP/1.1 200 OK\r\nContent-Length: 24\r\nConnection: close\r\n\r\nrules: ['MATCH,DIRECT']\n".into(),
                };
                let _ = conn.write_all(resp.as_bytes()).await;
            });
        }
    });

    let g = reopened.core.generation();
    assert_eq!(
        reopened
            .import(
                None,
                Some(format!("http://user:pass@127.0.0.1:{http_port}/ok")),
                g
            )
            .await
            .err()
            .as_deref(),
        Some("invalid_url")
    );
    assert_eq!(
        reopened
            .import(
                None,
                Some(format!("http://127.0.0.1:{http_port}/cross-origin")),
                g
            )
            .await
            .err()
            .as_deref(),
        Some("download")
    );
    assert_eq!(
        reopened
            .import(None, Some(format!("http://127.0.0.1:{http_port}/loop1")), g)
            .await
            .err()
            .as_deref(),
        Some("download")
    );
    assert_eq!(
        reopened
            .import(None, Some(format!("http://127.0.0.1:{http_port}/huge")), g)
            .await
            .err()
            .as_deref(),
        Some("download")
    );
    assert_eq!(
        reopened
            .import(None, Some(format!("http://127.0.0.1:{http_port}/html")), g)
            .await
            .err()
            .as_deref(),
        Some("yaml")
    );
    mock_http.abort();
    reopened.core.stop().await;
}

#[tokio::test]
async fn p1_a4_text_rules_geo_empty_fallback_and_provider_group_check() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let echo = serve(None, None).await;
    let text_rules = serve(None, Some("+.blocked.invalid\n".into())).await;
    let geo_rules = serve(
        None,
        Some("payload:\n  - 'GEOIP,CN,no-resolve'\n  - 'IP-ASN,13335,no-resolve'\n".into()),
    )
    .await;
    let cfg = format!(
        "rule-providers:
  txt: {{ type: http, url: 'http://127.0.0.1:{}/t', behavior: domain, format: text, interval: 3600 }}
  geo_classic: {{ type: http, url: 'http://127.0.0.1:{}/g', behavior: classical, interval: 3600 }}
proxies:
  - {{ name: sample_proxy, type: http, server: 127.0.0.1, port: {} }}
proxy-groups:
  - {{ name: optional_empty, type: select, include-all: true, filter: '^never-matches$', empty-fallback: REJECT }}
rules:
  - RULE-SET,txt,REJECT
  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
  - RULE-SET,geo_classic,DIRECT
  - MATCH,DIRECT
",
        text_rules.port, geo_rules.port, echo.port
    );
    let status = activate(&s, &cfg).await.unwrap();
    // Geo files referenced inside the classical rule-provider must have been extracted offline.
    assert!(root.join("mihomo/Country.mmdb").is_file());
    assert!(root.join("mihomo/ASN.mmdb").is_file());
    request(status.port.unwrap(), echo.port, "").await;
    let target = s.core.target().unwrap();
    s.check_providers(&target).await.unwrap();
    text_rules.task.abort();
    geo_rules.task.abort();
    s.core.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn p1_a5_rollback_failed_readonly_commit_and_supervisor_cancel() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let echo = serve(None, None).await;
    let first = activate(&s, DIRECT).await.unwrap();
    let old = active(root);

    // 1. Corrupt active runtime.yaml while running and inject reload failure -> rollback_failed.
    let old_runtime = runtime(&root.join("mihomo"), &old.id);
    let original_bytes = fs::read(&old_runtime).unwrap();
    fs::write(&old_runtime, b"corrupted").unwrap();
    *s.core.fault.lock() = Some("reload_unknown");
    assert_eq!(
        activate(&s, &format!("{DIRECT}# v2"))
            .await
            .err()
            .as_deref(),
        Some("rollback_failed")
    );
    assert!(!s.core.ready());
    assert!(root.join("recovery/pending").exists());
    // Restore old runtime.yaml and recover cleanly.
    fs::write(&old_runtime, &original_bytes).unwrap();
    let recovered = s
        .activate(s.core.generation(), None, false, None)
        .await
        .unwrap();
    assert_eq!(recovered.port, first.port);
    assert!(!root.join("recovery/pending").exists());
    request(recovered.port.unwrap(), echo.port, "").await;

    // 2. Unwritable root dir during index commit fails cleanly while old version keeps forwarding.
    fs::set_permissions(root, fs::Permissions::from_mode(0o500)).unwrap();
    let import_res = s
        .import(
            Some(format!("{DIRECT}# readonly-test")),
            None,
            s.core.generation(),
        )
        .await;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(import_res.err().as_deref(), Some("storage"));
    request(recovered.port.unwrap(), echo.port, "").await;

    // 3. Supervisor backoff cancels immediately when user explicitly stops core.
    let supervisor = tokio::spawn(s.clone().supervise());
    tokio::task::yield_now().await;
    *s.core.fault_for_version.lock() = Some((old.id.clone(), "launch"));
    {
        let slot = s.core.running.lock().await;
        let child = slot.as_ref().unwrap();
        // SAFETY: unreaped child owned by this test.
        assert_eq!(unsafe { libc::kill(child.pid as i32, libc::SIGKILL) }, 0);
    }
    until("child exit observed", || s.core.status().instance.is_none()).await;
    s.leave_core(s.core.generation(), false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(s.core.status().source, Source::Unconfigured);
    assert!(!s.core.ready());
    s.core.fault_for_version.lock().take();
    supervisor.abort();
}

#[tokio::test]
async fn p1_a6_debug_isolation_cross_process_lock_and_file_modes() {
    let dir = tempfile::tempdir().unwrap();
    let production = dir.path().join("reserved");
    if cfg!(debug_assertions) {
        assert_eq!(
            lock_root(&production, None).unwrap_err(),
            "use_make_dev_isolated"
        );
    }
    let data = dir.path().join("isolated");
    let (root, lock) = lock_root(&production, Some(data.clone())).unwrap();
    let managed = InstanceLock::new(lock);
    assert!(root.join("pico.lock").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Real second OS process must see pico.lock as busy while held, and succeed after release.
        let probe = |expect_locked: bool| {
            let status = std::process::Command::new("/usr/bin/python3")
                .args([
                    "-c",
                    r#"
import fcntl, sys
fd = open(sys.argv[1], 'r+')
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    sys.exit(0)
except BlockingIOError:
    sys.exit(11)
"#,
                ])
                .arg(root.join("pico.lock"))
                .status()
                .unwrap();
            if expect_locked {
                assert_eq!(status.code(), Some(11));
            } else {
                assert!(status.success());
            }
        };
        probe(true);
        let s = app(&root);
        let _ = activate(&s, DIRECT).await.unwrap();
        let v = active(&root);
        for file in [
            settings_file_path(&root),
            root.join("profiles.yaml"),
            root.join("profiles")
                .join(&v.draft.id)
                .join("original.yaml"),
            runtime(&root.join("mihomo"), &v.id),
            root.join("recovery/child.json"),
            root.join("pico.lock"),
        ] {
            assert_eq!(
                file.metadata().unwrap().mode() & 0o077,
                0,
                "file should not be group/world accessible: {}",
                file.display()
            );
        }
        for private in [&root, &root.join("mihomo"), &root.join("recovery")] {
            assert_eq!(private.metadata().unwrap().mode() & 0o777, 0o700);
        }
        s.core.stop().await;
        managed.release();
        probe(false);
    }
    #[cfg(not(unix))]
    managed.release();
}

#[tokio::test]
async fn p1_a7_runtime_db_offline_and_stale_generation_guards() {
    let dir = tempfile::tempdir().unwrap();
    let s = app(dir.path());
    let status = activate(&s, DIRECT).await.unwrap();
    let echo = serve(None, None).await;
    let mut conn = request(status.port.unwrap(), echo.port, "").await;
    crate::collector::engine::spawn_collector_loop(s.clone());
    until("collector connected", || {
        s.runtime.read().latest_tick.connected && s.runtime.read().latest_tick.active_conns == 1
    })
    .await;

    // Trigger a runtime SQLite write failure by dropping stats_minute on the test DB,
    // then send traffic and force a flush.
    {
        let c = rusqlite::Connection::open(&s.db_path).unwrap();
        c.execute_batch("DROP TABLE stats_minute;").unwrap();
    }
    transfer(&mut conn, 128).await;
    until("pending bucket", || {
        s.accumulator_has_pending.load(Ordering::Acquire)
    })
    .await;
    s.trigger_flush_async();
    until("runtime statistics offline", || {
        s.core.status().statistics_offline
    })
    .await;

    // Proxy forwarding and mode control must stay operational while storage is offline.
    let target = s.core.target().unwrap();
    s.set_mode_checked(&target, "direct").await.unwrap();
    request(status.port.unwrap(), echo.port, "").await;

    // Verify stale generation & switch_check rejection after a hot reload.
    let old_gen = s.core.generation();
    let old_epoch = s.ws_session_epoch.load(Ordering::Acquire);
    let check = crate::state::build_proxy_switch_check(
        9,
        "route".into(),
        Some("alpha".into()),
        "beta".into(),
        chrono::Utc::now().timestamp(),
        old_epoch,
        vec![],
    );
    *s.switch_check.write() = Some(check);
    let _ = activate(&s, &format!("{DIRECT}# reload")).await.unwrap();
    assert!(s.expect_core(old_gen).is_err());
    assert!(s.switch_check.read().is_none());

    s.shutdown_tx.send_replace(true);
    until("collector shutdown", || *s.flush_done_tx.borrow()).await;
    s.core.stop().await;
}

#[tokio::test]
async fn p1_verified_orphan_reclaim_vs_reused_pid_safety() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let first_app = app(root);
    let first = activate(&first_app, DIRECT).await.unwrap();
    let echo = serve(None, None).await;

    // Simulate a reopened Pico instance while the previous pico-mihomo child is still live.
    let second_app = app(root);
    assert_eq!(
        second_app
            .activate(second_app.core.generation(), None, false, None)
            .await
            .err()
            .as_deref(),
        Some("owner")
    );
    let status = second_app.core.status();
    assert!(status.owner_conflict && status.owner_orphan);
    // Non-killing stale clear must still refuse a genuinely running orphan.
    assert_eq!(
        second_app
            .clear_owner_conflict(second_app.core.generation())
            .await
            .err()
            .as_deref(),
        Some("owner")
    );

    // Explicit verified orphan reclaim stops the old child and restarts the saved profile.
    let reclaimed = second_app
        .reclaim_owner_conflict(second_app.core.generation())
        .await
        .unwrap();
    assert!(!reclaimed.owner_conflict && !reclaimed.owner_orphan);
    assert_eq!(reclaimed.port, first.port);
    assert_ne!(reclaimed.instance, first.instance);
    request(reclaimed.port.unwrap(), echo.port, "").await;
    first_app.core.stop().await;
    second_app.core.stop().await;

    // Reused PID (this test binary) must NEVER be classified as a verified orphan or signalled.
    let record = root.join("recovery/child.json");
    save(
        &record,
        &serde_json::json!({
            "pid": std::process::id(),
            "id": unique_id(),
            "home": root.join("mihomo"),
            "exe": process::binary().unwrap(),
            "digest": env!("PICO_CORE_HASH"),
            "ipc": root.join("mihomo/pc-fake/m.sock"),
        }),
    )
    .unwrap();
    assert!(!process::is_verified_orphan(root).await);
    assert_eq!(
        process::stop_verified_orphan(root).await.err().as_deref(),
        Some("owner")
    );
    assert!(record.exists());
    fs::remove_file(record).unwrap();
}

#[tokio::test]
async fn b3_b4_real_core_takeover_port_migration_crash_and_offline_stats() {
    use crate::sysproxy_mgr::backend::{
        real_os_write_count, FaultInjection, ProtocolProxy, ProxyStep, SimulatedBackend,
    };
    use crate::sysproxy_mgr::SysProxyDisplayState;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut initial_os = SimulatedBackend::default_os_state();
    // Set an explicit pre-Pico HTTP proxy + disabled-but-configured HTTPS proxy + blank disabled SOCKS
    // so we prove all three restore shapes after port migration, crash, and leave.
    initial_os.services[0].snapshot.http = ProtocolProxy {
        enabled: true,
        host: "10.20.0.1".into(),
        port: 8888,
        authenticated: false,
    };
    initial_os.services[0].snapshot.https = ProtocolProxy {
        enabled: false,
        host: "10.20.0.2".into(),
        port: 8443,
        authenticated: false,
    };
    let assert_restored = |actual: &crate::sysproxy_mgr::backend::OsNetworkState| {
        let wifi = &actual.services[0].snapshot;
        let orig = &initial_os.services[0].snapshot;
        for step in ProxyStep::ALL_TAKEOVER_ORDER {
            assert!(
                wifi.step_matches_restored(step, orig),
                "step {step:?} not restored: actual={wifi:?}, orig={orig:?}"
            );
        }
        assert_eq!(actual.services[1], initial_os.services[1]);
    };
    let sim = Arc::new(SimulatedBackend::with_state(
        initial_os.clone(),
        Some(root.join("recovery/sim_os_proxy.json")),
    ));
    let s = AppState::new_with_sysproxy_backend(
        root.to_owned(),
        load_or_init_settings(root).0,
        sim.clone(),
    );
    *s.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");

    // 1. Cannot enable system proxy before a verified managed core is running.
    assert_eq!(
        s.set_system_proxy_checked(s.core.generation(), true, None)
            .await
            .unwrap_err(),
        "core_not_ready"
    );
    assert_eq!(sim.write_count(), 0);

    // 2. Activate real Mihomo v1.19.36 on port p1 and enable system proxy.
    let echo = serve(None, None).await;
    let first = activate(&s, DIRECT).await.unwrap();
    let p1 = first.port.unwrap();
    let sp_on = s
        .set_system_proxy_checked(s.core.generation(), true, None)
        .await
        .unwrap();
    assert_eq!(sp_on.state, SysProxyDisplayState::Active);
    assert_eq!(sp_on.active_port, Some(p1));
    assert_eq!(
        sim.state().services[0].snapshot.http,
        ProtocolProxy::enabled_local(p1)
    );
    request(p1, echo.port, "").await;

    // 3. B4: Port migration when new listener port is busy fails BEFORE touching OS; old port stays working!
    let busy_tcp = std::net::TcpListener::bind((LOCAL, 0)).unwrap();
    let busy_port = busy_tcp.local_addr().unwrap().port();
    assert_eq!(
        s.activate(s.core.generation(), None, true, Some(busy_port))
            .await
            .err()
            .as_deref(),
        Some("tcp_conflict")
    );
    assert_eq!(s.core.status().port, Some(p1));
    assert_eq!(
        sim.state().services[0].snapshot.http,
        ProtocolProxy::enabled_local(p1)
    );
    request(p1, echo.port, "").await;
    drop(busy_tcp);

    // 4. B4: Port migration when OS proxy write fails rolls back BOTH Mihomo and OS to p1!
    let p2 = verify::available(0).unwrap();
    assert_ne!(p1, p2);
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Socks),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        s.activate(s.core.generation(), None, true, Some(p2))
            .await
            .err()
            .as_deref(),
        Some("sysproxy_migrate_failed")
    );
    assert_eq!(s.core.status().port, Some(p1));
    assert_eq!(Index::load(root).unwrap().active.unwrap().port, p1);
    assert_eq!(
        sim.state().services[0].snapshot.http,
        ProtocolProxy::enabled_local(p1)
    );
    assert_eq!(
        sim.state().services[0].snapshot.socks,
        ProtocolProxy::enabled_local(p1)
    );
    request(p1, echo.port, "").await;

    // 5. B4: Port migration succeeds even while statistics are offline, AND final disable restores true original!
    s.core.offline(true);
    let migrated = s
        .activate(s.core.generation(), None, true, Some(p2))
        .await
        .unwrap();
    assert_eq!(migrated.port, Some(p2));
    assert_eq!(
        sim.state().services[0].snapshot.http,
        ProtocolProxy::enabled_local(p2)
    );
    assert_eq!(
        sim.state().services[0].snapshot.socks,
        ProtocolProxy::enabled_local(p2)
    );
    request(p2, echo.port, "").await;

    // Turn off while statistics are STILL offline -> restores original 10.20.0.1:8888 (NOT p1)!
    let sp_off = s
        .set_system_proxy_checked(s.core.generation(), false, None)
        .await
        .unwrap();
    assert_eq!(sp_off.state, SysProxyDisplayState::Off);
    assert_restored(&sim.state());

    // 6. B3: Unexpected core kill while system proxy is active restores OS immediately via supervisor!
    let sp_on2 = s
        .set_system_proxy_checked(s.core.generation(), true, None)
        .await
        .unwrap();
    assert_eq!(sp_on2.state, SysProxyDisplayState::Active);
    let sup = tokio::spawn(s.clone().supervise());
    tokio::time::sleep(Duration::from_millis(80)).await;
    let pid = s.core.running.lock().await.as_ref().unwrap().pid;
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE},
        };
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        assert!(!handle.is_null());
        TerminateProcess(handle, 1);
        CloseHandle(handle);
    }
    // Supervisor immediately restores OS proxy to pre-takeover state so apps don't hit a dead port.
    until("sysproxy restored after core kill", || {
        let cur = sim.state();
        let wifi = &cur.services[0].snapshot;
        let orig = &initial_os.services[0].snapshot;
        ProxyStep::ALL_TAKEOVER_ORDER
            .iter()
            .all(|&st| wifi.step_matches_restored(st, orig))
            && s.sysproxy.status().state == SysProxyDisplayState::Off
    })
    .await;
    // Wait for supervisor to finish restarting core cleanly on p2.
    until("core recovered by supervisor", || s.core.ready()).await;

    // 7. B3: Leaving managed core restores system proxy BEFORE stopping core; failure blocks stop!
    s.set_system_proxy_checked(s.core.generation(), true, None)
        .await
        .unwrap();
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Http),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        s.leave_core(s.core.generation(), false)
            .await
            .err()
            .as_deref(),
        Some("sysproxy_restore_failed")
    );
    // Core must STILL be running because restore failed while OS still pointed to Pico!
    assert!(s.core.ready());
    request(p2, echo.port, "").await;

    // Retry leave_core now succeeds: OS restored first, then core stopped & port closed!
    s.leave_core(s.core.generation(), false).await.unwrap();
    assert!(!s.core.ready());
    assert_restored(&sim.state());
    assert!(TcpStream::connect((LOCAL, p2)).await.is_err());

    s.shutdown_tx.send_replace(true);
    let _ = sup.await;
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn b1_b3_auto_enable_preference_and_bypass_without_core_reload() {
    use crate::sysproxy_mgr::backend::{real_os_write_count, SimulatedBackend};
    use crate::sysproxy_mgr::SysProxyDisplayState;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let initial_os = SimulatedBackend::default_os_state();
    let sim = Arc::new(SimulatedBackend::with_state(
        initial_os.clone(),
        Some(root.join("recovery/sim_os_proxy.json")),
    ));

    // 1. Activate a real managed core and enable system proxy once (with default auto_enable = false).
    let s1 = AppState::new_with_sysproxy_backend(
        root.to_owned(),
        load_or_init_settings(root).0,
        sim.clone(),
    );
    *s1.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let first = activate(&s1, DIRECT).await.unwrap();
    let instance_before = first.instance.clone();
    s1.set_system_proxy_checked(s1.core.generation(), true, None)
        .await
        .unwrap();

    // Updating bypass domains must update OS in-place WITHOUT restarting or changing core instance.
    let updated = s1
        .sysproxy
        .apply_bypass_if_active(&["127.0.0.1".into(), "*.internal.example".into()])
        .await
        .unwrap();
    assert_eq!(
        updated.bypass,
        vec!["127.0.0.1".to_string(), "*.internal.example".to_string()]
    );
    assert_eq!(
        sim.state().services[0].snapshot.bypass,
        vec!["127.0.0.1", "*.internal.example"]
    );
    assert_eq!(s1.core.status().instance, instance_before);

    // Reset default bypass via AppState command helper also keeps the exact same core instance.
    let reset = s1
        .reset_sysproxy_bypass_checked(s1.core.generation())
        .await
        .unwrap();
    assert_eq!(reset.bypass, crate::config::default_sysproxy_bypass());
    assert_eq!(s1.core.status().instance, instance_before);

    // Simulate clean exit (restore system proxy + stop core).
    s1.sysproxy.begin_shutdown_and_restore().await.unwrap();
    s1.core.stop().await;

    // 2. Reopen with default `sysproxy_auto_enable = false`: core starts, system proxy MUST stay Off!
    let sim2 = Arc::new(SimulatedBackend::for_isolated_dir(root));
    let s2 = AppState::new_with_sysproxy_backend(
        root.to_owned(),
        load_or_init_settings(root).0,
        sim2.clone(),
    );
    *s2.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let sup2 = tokio::spawn(s2.clone().supervise());
    until("s2 core started", || s2.core.ready()).await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(s2.sysproxy.status().state, SysProxyDisplayState::Off);
    assert!(!s2.sysproxy.status().desired);
    s2.shutdown_tx.send_replace(true);
    s2.sysproxy.begin_shutdown_and_restore().await.unwrap();
    s2.core.stop().await;
    let _ = sup2.await;

    // 3. Opt in to `sysproxy_auto_enable = true`, reopen: core starts & auto-enables cleanly!
    {
        let (mut cfg, _) = load_or_init_settings(root);
        cfg.sysproxy_auto_enable = true;
        persist_settings(root, &cfg).unwrap();
    }
    let sim3 = Arc::new(SimulatedBackend::for_isolated_dir(root));
    let s3 = AppState::new_with_sysproxy_backend(
        root.to_owned(),
        load_or_init_settings(root).0,
        sim3.clone(),
    );
    *s3.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let sup3 = tokio::spawn(s3.clone().supervise());
    until("s3 auto-enabled sysproxy", || {
        s3.core.ready() && s3.sysproxy.status().state == SysProxyDisplayState::Active
    })
    .await;
    assert!(s3.sysproxy.status().os_matches_pico);
    s3.shutdown_tx.send_replace(true);
    s3.sysproxy.begin_shutdown_and_restore().await.unwrap();
    s3.core.stop().await;
    let _ = sup3.await;
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn find_process_mode_always_overrides_strict_and_resolves_real_process() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let strict_yaml = "mode: rule\nfind-process-mode: strict\nrules:\n  - MATCH,DIRECT\n";

    // 1. Default preference ("always") overrides strict YAML so real app processes resolve.
    let s = app(root);
    let g = s.core.generation();
    let draft = s
        .import(Some(strict_yaml.into()), None, g)
        .await
        .unwrap()
        .draft
        .unwrap();
    let auto_off = crate::collector::app_resolver::should_disable_managed_find_process();
    let expected_default = if auto_off { "off" } else { "always" };
    assert_eq!(draft.process_mode, expected_default);
    assert!(draft.overrides.iter().any(|k| k == "find-process-mode"));

    let active = s.activate(g, Some(draft.id), false, None).await.unwrap();
    let port = active.port.unwrap();
    let instance_before = active.instance.clone();
    let target = s.core.target().unwrap();
    let cfg = target
        .client
        .fetch_configs(&target.url, &target.secret)
        .await
        .unwrap();
    assert_eq!(cfg.find_process_mode.to_ascii_lowercase(), expected_default);

    // Hold a real local CONNECT tunnel and verify attribution resolves either from Mihomo
    // directly or via Pico's unprivileged macOS libproc loopback fallback (macOS 27+).
    let echo = serve(None, None).await;
    let conn = request(port, echo.port, "").await;
    let source = conn.local_addr().unwrap();
    let inbound = conn.peer_addr().unwrap();
    let conns = target.client.local_json("connections").await.unwrap();
    let meta = conns["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["metadata"])
        .find(|m| {
            m["sourcePort"].as_str().and_then(|v| v.parse::<u16>().ok()) == Some(source.port())
        })
        .expect("the held CONNECT tunnel is visible");
    assert_eq!(meta["sourceIP"], source.ip().to_string());
    assert_eq!(meta["inboundPort"], inbound.port().to_string());
    if meta["process"].as_str().unwrap_or("").is_empty() {
        // The shared test process concurrently opens and closes many FDs.
        // libproc snapshots are not atomic. Keep this exact connection alive
        // and require a positive match, even if the first scan raced a close.
        until("resolve the held CONNECT socket through libproc", || {
            crate::collector::app_resolver::LocalSocketTable::snapshot()
                .lookup(
                    false,
                    &source.ip().to_string(),
                    source.port(),
                    Some(&inbound.ip().to_string()),
                    inbound.port(),
                )
                .is_some_and(|(name, path)| !name.is_empty() || !path.is_empty())
        })
        .await;
    }
    assert_eq!(conn.peer_addr().unwrap(), inbound);

    // 2. Switching to "profile" hot-reloads the same instance back to YAML's `strict`
    // (or stays `off` on unprivileged macOS 27+ where Mihomo's sysctl lookup is broken).
    s.settings.write().core_find_process_mode = "profile".into();
    let reloaded = s
        .activate(s.core.generation(), None, false, None)
        .await
        .unwrap();
    assert_eq!(reloaded.port, Some(port));
    assert_eq!(reloaded.instance, instance_before);
    let cfg_strict = target
        .client
        .fetch_configs(&target.url, &target.secret)
        .await
        .unwrap();
    assert_eq!(
        cfg_strict.find_process_mode.to_ascii_lowercase(),
        if auto_off { "off" } else { "strict" }
    );

    // 3. Switching back to "always" auto-rerenders and restores `always` (or `off` on macOS 27+).
    s.settings.write().core_find_process_mode = "always".into();
    let restored = s
        .activate(s.core.generation(), None, false, None)
        .await
        .unwrap();
    assert_eq!(restored.port, Some(port));
    let cfg_always = target
        .client
        .fetch_configs(&target.url, &target.secret)
        .await
        .unwrap();
    assert_eq!(
        cfg_always.find_process_mode.to_ascii_lowercase(),
        expected_default
    );

    s.core.stop().await;
}

#[tokio::test]
async fn review_p1_port_change_blocked_by_restore_failed_and_auto_enable_without_loopback_rule() {
    use crate::sysproxy_mgr::backend::{
        real_os_write_count, FaultInjection, ProxyStep, SimulatedBackend,
    };
    use crate::sysproxy_mgr::SysProxyDisplayState;

    // --- Finding #4: Port change MUST be rejected while a RestoreFailed record references the old port ---
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let echo = serve(None, None).await;
    let sim = Arc::new(SimulatedBackend::with_state(
        SimulatedBackend::default_os_state(),
        Some(root.join("recovery/sim_os_proxy.json")),
    ));
    let s = AppState::new_with_sysproxy_backend(
        root.to_owned(),
        load_or_init_settings(root).0,
        sim.clone(),
    );
    *s.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let first = activate(&s, DIRECT).await.unwrap();
    let p1 = first.port.unwrap();
    s.set_system_proxy_checked(s.core.generation(), true, None)
        .await
        .unwrap();

    // Fail HTTP restore so a RestoreFailed record remains pointing at p1.
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Http),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    assert_eq!(
        s.set_system_proxy_checked(s.core.generation(), false, None)
            .await
            .unwrap_err(),
        "sysproxy_restore_failed"
    );
    assert!(s.sysproxy.has_pending_recovery());

    // Changing port MUST be rejected without stopping the old listener on p1!
    let p2 = verify::available(0).unwrap();
    assert_eq!(
        s.activate(s.core.generation(), None, true, Some(p2))
            .await
            .err()
            .as_deref(),
        Some("sysproxy_pending_recovery")
    );
    assert_eq!(s.core.status().port, Some(p1));
    request(p1, echo.port, "").await;

    // Once restored, port change succeeds cleanly.
    s.restore_system_proxy_checked(None).await.unwrap();
    let migrated = s
        .activate(s.core.generation(), None, true, Some(p2))
        .await
        .unwrap();
    assert_eq!(migrated.port, Some(p2));
    s.core.stop().await;

    // --- Startup auto-enable activates even when profile has no loopback direct rule ---
    let dir2 = tempfile::tempdir().unwrap();
    let root2 = dir2.path();
    let sim2 = Arc::new(SimulatedBackend::with_state(
        SimulatedBackend::default_os_state(),
        Some(root2.join("recovery/sim_os_proxy.json")),
    ));
    let s2 = AppState::new_with_sysproxy_backend(
        root2.to_owned(),
        load_or_init_settings(root2).0,
        sim2.clone(),
    );
    *s2.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    activate(&s2, "rules: ['MATCH,REJECT']").await.unwrap();
    s2.core.stop().await;

    {
        let (mut cfg, _) = load_or_init_settings(root2);
        cfg.sysproxy_auto_enable = true;
        persist_settings(root2, &cfg).unwrap();
    }
    let sim3 = Arc::new(SimulatedBackend::for_isolated_dir(root2));
    let s3 = AppState::new_with_sysproxy_backend(
        root2.to_owned(),
        load_or_init_settings(root2).0,
        sim3.clone(),
    );
    *s3.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let sup = tokio::spawn(s3.clone().supervise());
    until("auto-enabled sysproxy", || {
        s3.core.ready() && s3.sysproxy.status().state == SysProxyDisplayState::Active
    })
    .await;
    assert!(s3.sysproxy.status().os_matches_pico);
    assert!(s3.sysproxy.status().last_notice.is_none());
    s3.shutdown_tx.send_replace(true);
    s3.sysproxy.begin_shutdown_and_restore().await.unwrap();
    s3.core.stop().await;
    let _ = sup.await;
    assert_eq!(real_os_write_count(), 0);
}

#[tokio::test]
async fn review_p1_provider_refresh_promotes_cache_for_offline_restart() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let body = Arc::new(parking_lot::RwLock::new(
        "proxies:\n  - { name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }\n".to_string(),
    ));

    let listener = tokio::net::TcpListener::bind((LOCAL, 0)).await.unwrap();
    let srv_port = listener.local_addr().unwrap().port();
    let srv_body = body.clone();
    let srv_task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let payload = srv_body.read().clone();
            tokio::spawn(async move {
                let mut req = [0u8; 2048];
                let _ = stream.read(&mut req).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let yaml = format!(
        "proxy-providers:\n  sub:\n    type: http\n    url: http://127.0.0.1:{srv_port}/sub.yaml\nproxy-groups:\n  - name: Auto\n    type: select\n    use: [sub]\nrules:\n  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve\n  - MATCH,Auto\n"
    );

    let s = app(root);
    activate(&s, &yaml).await.unwrap();
    let old_hash = active(root).caches[0].hash.clone();

    // Upstream provider adds NodeB; refresh via Mihomo and run `check_providers()`.
    *body.write() = "proxies:\n  - { name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }\n  - { name: NodeB, type: socks5, server: 127.0.0.1, port: 2 }\n".to_string();
    let target = s.core.target().unwrap();
    target
        .client
        .update_proxy_provider(&target.url, &target.secret, "sub")
        .await
        .unwrap();
    s.check_providers(&target).await.unwrap();

    // Hash MUST be promoted (not reverted!) and previous snapshot preserved on disk.
    let updated_active = active(root);
    assert_ne!(updated_active.caches[0].hash, old_hash);
    assert!(root
        .join("mihomo/revisions")
        .join(&updated_active.id)
        .join(&updated_active.caches[0].key)
        .exists());

    // Select newly added NodeB, then kill upstream server and restart completely offline.
    s.select_checked(&target, "Auto", "NodeB").await.unwrap();
    srv_task.abort();
    let _ = srv_task.await;
    s.core.stop().await;

    let offline = app(root);
    offline
        .activate(offline.core.generation(), None, false, None)
        .await
        .expect("offline restart with newly refreshed & selected provider node must succeed");
    let offline_target = offline.core.target().unwrap();
    let proxies = offline_target
        .client
        .fetch_proxies(&offline_target.url, &offline_target.secret)
        .await
        .unwrap();
    assert_eq!(
        proxies.proxies.get("Auto").and_then(|g| g.now.as_deref()),
        Some("NodeB")
    );
    offline.core.stop().await;
}

#[tokio::test]
async fn review_p2_manifest_and_geo_asset_upgrade_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let echo = serve(None, None).await;
    let geo_yaml = "rules:\n  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve\n  - GEOSITE,google,DIRECT\n  - MATCH,DIRECT\n";

    let s = app(root);
    activate(&s, geo_yaml).await.unwrap();
    let before = active(root);
    let geo_dst = root.join("mihomo/geosite.dat");
    assert!(geo_dst.exists());
    s.core.stop().await;

    // Simulate a Pico release update: stored active version has an older manifest hash
    // AND `mihomo/geosite.dat` contains a stale previous release's bytes.
    let mut index = Index::load(root).unwrap();
    index.active.as_mut().unwrap().manifest = "previous-release-manifest".into();
    index.commit(root).unwrap();
    atomic(&geo_dst, b"stale-previous-geo-release").unwrap();

    // Startup activation MUST upgrade transactionally instead of failing with `binary` or `geo`.
    let upgraded = app(root);
    let st = upgraded
        .activate(upgraded.core.generation(), None, false, None)
        .await
        .expect("release upgrade should re-render and upgrade geo cleanly");
    assert_eq!(st.port, Some(before.port));
    let after = active(root);
    assert_eq!(after.manifest, env!("PICO_MANIFEST_HASH"));
    assert_ne!(after.id, before.id);
    request(before.port, echo.port, "").await;
    upgraded.core.stop().await;

    // Re-importing identical YAML over an obsolete manifest also upgrades cleanly.
    let mut idx2 = Index::load(root).unwrap();
    idx2.active.as_mut().unwrap().manifest = "previous-release-manifest-2".into();
    idx2.commit(root).unwrap();
    let reimport = app(root);
    activate(&reimport, geo_yaml)
        .await
        .expect("re-importing identical YAML over obsolete manifest should upgrade cleanly");
    assert_eq!(active(root).manifest, env!("PICO_MANIFEST_HASH"));
    reimport.core.stop().await;

    // Tampering with retained `original.yaml` MUST still be rejected during upgrade!
    let mut idx3 = Index::load(root).unwrap();
    idx3.active.as_mut().unwrap().manifest = "previous-release-manifest-3".into();
    idx3.commit(root).unwrap();
    let orig_path = root
        .join("profiles")
        .join(&after.draft.id)
        .join("original.yaml");
    atomic(&orig_path, b"rules: ['MATCH,REJECT']\n").unwrap();
    let tampered = app(root);
    assert_eq!(
        tampered
            .activate(tampered.core.generation(), None, false, None)
            .await
            .err()
            .as_deref(),
        Some("modified_file")
    );
}

#[tokio::test]
async fn review_pass2_index_rollback_and_provider_verified_rollback_bg_refresh_pruning() {
    use crate::sysproxy_mgr::backend::{
        real_os_write_count, FaultInjection, ProxyStep, SimulatedBackend,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // --- Pass 2 #3: Index rollback failure keeps `recovery/pending` (`rollbackPending: true`) ---
    // and reconciles `profiles.yaml` back to `old` on next startup instead of booting failed `new`.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let echo = serve(None, None).await;
    let sim = Arc::new(SimulatedBackend::with_state(
        SimulatedBackend::default_os_state(),
        Some(root.join("recovery/sim_os_proxy.json")),
    ));
    let s = AppState::new_with_sysproxy_backend(
        root.to_owned(),
        load_or_init_settings(root).0,
        sim.clone(),
    );
    *s.core.bundle.write() = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let first = activate(&s, DIRECT).await.unwrap();
    let p1 = first.port.unwrap();
    let old_ver = active(root);
    s.set_system_proxy_checked(s.core.generation(), true, None)
        .await
        .unwrap();

    // Fail OS port migration on Socks AND fail BOTH `undo.commit(root)` AND follow-up
    // `save(recovery/pending, rollbackPending: true)` via `storage_rollback_sustained`!
    let p2 = verify::available(0).unwrap();
    assert_ne!(p1, p2);
    sim.push_fault(FaultInjection {
        step: Some(ProxyStep::Socks),
        mutate_before_error: false,
        error: "sysproxy_write_failed".into(),
    });
    *s.core.fault.lock() = Some("storage_rollback_sustained");
    assert_eq!(
        s.activate(s.core.generation(), None, true, Some(p2))
            .await
            .err()
            .as_deref(),
        Some("rollback_failed")
    );
    // Running core recovered onto `p1`, while `profiles.yaml` still holds failed `new`,
    // and the original pre-commit `recovery/pending` remains WITHOUT `rollbackPending: true`!
    assert_eq!(s.core.status().port, Some(p1));
    request(p1, echo.port, "").await;
    let pending_path = root.join("recovery/pending");
    assert!(pending_path.exists());
    let pending_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&pending_path).unwrap()).unwrap();
    assert_eq!(pending_json["rollbackPending"].as_bool(), None);
    assert_eq!(pending_json["migrateSysproxy"].as_bool(), Some(true));
    assert_eq!(pending_json["old"].as_str(), Some(old_ver.id.as_str()));
    assert_ne!(active(root).id, old_ver.id);

    // Clean stop + reopen: startup activation MUST still roll back `profiles.yaml` to `old_ver`
    // solely from the original pre-commit `recovery/pending` record!
    s.set_system_proxy_checked(s.core.generation(), false, None)
        .await
        .unwrap();
    s.core.stop().await;

    let reopened = app(root);
    let recovered = reopened
        .activate(reopened.core.generation(), None, false, None)
        .await
        .expect("reopen should reconcile sustained-failure migration back to old version");
    assert_eq!(recovered.port, Some(p1));
    assert_eq!(active(root).id, old_ver.id);
    assert!(!pending_path.exists());
    request(p1, echo.port, "").await;
    reopened.core.stop().await;

    // Pass 3 #3b: Source-transition with NO running child (`old == None`) while `index.active`
    // already holds `old_ver`: `save_source` + `undo.commit` + marker save ALL fail ->
    // original pre-commit `recovery/pending` preserves `old: old_ver.id` (NEVER null!) +
    // `needsSource: true`, and reopen reconciles `profiles.yaml` back to `old_ver`!
    {
        let (mut cfg, _) = load_or_init_settings(root);
        cfg.source = Source::External;
        persist_settings(root, &cfg).unwrap();
    }
    let cold_app = app(root);
    let new_draft = cold_app
        .import(
            Some(format!("{DIRECT}# cold-source-fail")),
            None,
            cold_app.core.generation(),
        )
        .await
        .unwrap()
        .draft
        .unwrap();
    let p3 = verify::available(0).unwrap();
    *cold_app.core.fault.lock() = Some("save_source_rollback_sustained");
    assert_eq!(
        cold_app
            .activate(
                cold_app.core.generation(),
                Some(new_draft.id.clone()),
                false,
                Some(p3)
            )
            .await
            .err()
            .as_deref(),
        Some("rollback_failed")
    );
    let cold_new_id = active(root).id;
    assert_ne!(cold_new_id, old_ver.id);
    assert!(pending_path.exists());
    let cold_pending: serde_json::Value =
        serde_json::from_slice(&fs::read(&pending_path).unwrap()).unwrap();
    assert_eq!(cold_pending["old"].as_str(), Some(old_ver.id.as_str()));
    assert_eq!(cold_pending["new"].as_str(), Some(cold_new_id.as_str()));
    assert_eq!(cold_pending["needsSource"].as_bool(), Some(true));
    assert_eq!(cold_pending["rollbackPending"].as_bool(), None);

    // Also verify an inconsistent recovery record (null old ID when `index.previous` is Some)
    // is rejected AND retained (NEVER silently deleted)!
    let saved_cold_pending = fs::read(&pending_path).unwrap();
    save(
        &pending_path,
        &serde_json::json!({
            "old": null,
            "new": cold_new_id,
            "needsSource": true,
            "rollbackPending": true,
        }),
    )
    .unwrap();
    let check_inconsistent = app(root);
    assert_eq!(
        check_inconsistent
            .activate(check_inconsistent.core.generation(), None, false, None)
            .await
            .err()
            .as_deref(),
        Some("rollback_failed")
    );
    assert!(pending_path.exists());

    // Restore the real cold-transition pending record and verify reopen reconciles back to `old_ver`!
    fs::write(&pending_path, &saved_cold_pending).unwrap();
    let check_cold = app(root);
    let cold_recovered = check_cold
        .activate(check_cold.core.generation(), None, false, None)
        .await
        .expect("cold source transition rollback should restore old_ver");
    assert_eq!(cold_recovered.port, Some(p1));
    assert_eq!(active(root).id, old_ver.id);
    assert!(!pending_path.exists());
    check_cold.core.stop().await;
    assert_eq!(real_os_write_count(), 0);

    // --- Pass 2 #8 + snapshot pruning: verified rollback preserves mode/selections, ---
    // background refresh reconciles before `select_checked`, and obsolete snapshots are pruned.
    let dir2 = tempfile::tempdir().unwrap();
    let root2 = dir2.path();
    let body = Arc::new(parking_lot::RwLock::new(
        "proxies:\n  - { name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }\n  - { name: NodeB, type: socks5, server: 127.0.0.1, port: 2 }\n"
            .to_string(),
    ));
    let listener = tokio::net::TcpListener::bind((LOCAL, 0)).await.unwrap();
    let srv_port = listener.local_addr().unwrap().port();
    let srv_body = body.clone();
    let srv_task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let payload = srv_body.read().clone();
            tokio::spawn(async move {
                let mut req = [0u8; 2048];
                let _ = stream.read(&mut req).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let yaml = format!(
        "proxy-providers:\n  sub:\n    type: http\n    url: http://127.0.0.1:{srv_port}/sub.yaml\nproxy-groups:\n  - name: Auto\n    type: select\n    use: [sub]\nrules:\n  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve\n  - MATCH,Auto\n"
    );
    let s2 = app(root2);
    activate(&s2, &yaml).await.unwrap();
    let target = s2.core.target().unwrap();
    // Set non-default routing mode (`global`) and explicit selector (`Auto = NodeB`).
    s2.set_mode_checked(&target, "global").await.unwrap();
    s2.select_checked(&target, "Auto", "NodeB").await.unwrap();

    // (a) Refresh removes previously selected `NodeB` -> `check_providers` MUST reject with
    // `missing_member` AND verified rollback MUST restore BOTH `mode = global` AND `Auto = NodeB`!
    *body.write() =
        "proxies:\n  - { name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }\n  - { name: NodeC, type: socks5, server: 127.0.0.1, port: 3 }\n"
            .to_string();
    target
        .client
        .update_proxy_provider(&target.url, &target.secret, "sub")
        .await
        .unwrap();
    assert_eq!(
        s2.check_providers(&target).await.err().as_deref(),
        Some("missing_member")
    );
    let cfg_after_rb = target
        .client
        .fetch_configs(&target.url, &target.secret)
        .await
        .unwrap();
    assert!(cfg_after_rb.mode.eq_ignore_ascii_case("global"));
    let proxies_after_rb = target
        .client
        .fetch_proxies(&target.url, &target.secret)
        .await
        .unwrap();
    assert_eq!(
        proxies_after_rb
            .proxies
            .get("Auto")
            .and_then(|g| g.now.as_deref()),
        Some("NodeB")
    );

    // (b) Simulate scheduled/background Mihomo refresh adding `NodeC` WITHOUT calling `check_providers`,
    // THEN re-import & activate the identical profile (`restart = false`) BEFORE selecting `NodeC` ->
    // live no-op activation MUST NOT overwrite the refreshed runtime cache, so `select_checked`
    // promotes the refreshed snapshot and an immediate offline restart succeeds with `Auto = NodeC`!
    *body.write() = "proxies:\n  - { name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }\n  - { name: NodeB, type: socks5, server: 127.0.0.1, port: 2 }\n  - { name: NodeC, type: socks5, server: 127.0.0.1, port: 3 }\n".to_string();
    target
        .client
        .update_proxy_provider(&target.url, &target.secret, "sub")
        .await
        .unwrap();
    let noop_draft = s2
        .import(Some(yaml.clone()), None, s2.core.generation())
        .await
        .unwrap()
        .draft
        .unwrap();
    s2.activate(s2.core.generation(), Some(noop_draft.id), false, None)
        .await
        .unwrap();
    s2.select_checked(&target, "Auto", "NodeC").await.unwrap();

    // Verify immediate offline restart after identical-profile activation + selection succeeds!
    s2.core.stop().await;
    let offline_check = app(root2);
    offline_check
        .activate(offline_check.core.generation(), None, false, None)
        .await
        .expect("offline restart after identical-profile activation + bg refresh selection must succeed");
    let oc_target = offline_check.core.target().unwrap();
    let oc_proxies = oc_target
        .client
        .fetch_proxies(&oc_target.url, &oc_target.secret)
        .await
        .unwrap();
    assert_eq!(
        oc_proxies
            .proxies
            .get("Auto")
            .and_then(|g| g.now.as_deref()),
        Some("NodeC")
    );

    // (b2) Absent HTTP runtime cache file MUST reject selection instead of silently skipping!
    let cur_before_del = active(root2);
    let runtime_cache_path = root2
        .join("mihomo/providers")
        .join(&cur_before_del.id)
        .join(&cur_before_del.caches[0].key);
    let saved_runtime_bytes = fs::read(&runtime_cache_path).unwrap();
    fs::remove_file(&runtime_cache_path).unwrap();
    assert_eq!(
        offline_check
            .select_checked(&oc_target, "Auto", "NodeA")
            .await
            .err()
            .as_deref(),
        Some("missing_file")
    );
    fs::write(&runtime_cache_path, &saved_runtime_bytes).unwrap();
    let target = oc_target;

    // (c) Perform 3 additional valid refreshes and assert obsolete hash-addressed snapshots are pruned!
    for port_n in [4u16, 5, 6] {
        *body.write() = format!(
            "proxies:\n  - {{ name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }}\n  - {{ name: NodeB, type: socks5, server: 127.0.0.1, port: 2 }}\n  - {{ name: NodeC, type: socks5, server: 127.0.0.1, port: {port_n} }}\n"
        );
        target
            .client
            .update_proxy_provider(&target.url, &target.secret, "sub")
            .await
            .unwrap();
        offline_check.check_providers(&target).await.unwrap();
    }
    let cur_ver = active(root2);
    let rev_dir = root2.join("mihomo/revisions").join(&cur_ver.id);
    let cache_key = &cur_ver.caches[0].key;
    let snapshot_files: Vec<String> = fs::read_dir(&rev_dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name == cache_key || name.starts_with(&format!("{cache_key}.")))
        .collect();
    assert!(
        snapshot_files.len() <= 2,
        "expected at most 2 retained snapshots (current + previous), found {snapshot_files:?}"
    );
    assert!(cur_ver.caches[0].prev_hash.is_some());

    // (d) Provider rollback disk failure MUST stop and unpublish the rejected core (never leave it running)!
    // Corrupt the verified snapshot on disk so `version_bytes(active)` fails inside
    // `rollback_provider_refresh_verified` when a rejected refresh triggers rollback.
    let active_snap = rev_dir.join(format!(
        "{}.{}",
        cache_key,
        &cur_ver.caches[0].hash[..cur_ver.caches[0].hash.len().min(16)]
    ));
    let backup_snap_bytes = fs::read(&active_snap).unwrap();
    fs::write(&active_snap, b"corrupted-snapshot").unwrap();
    *body.write() =
        "proxies:\n  - { name: NodeA, type: socks5, server: 127.0.0.1, port: 1 }\n".to_string();
    target
        .client
        .update_proxy_provider(&target.url, &target.secret, "sub")
        .await
        .unwrap();
    assert_eq!(
        offline_check
            .check_providers(&target)
            .await
            .err()
            .as_deref(),
        Some("rollback_failed")
    );
    assert!(
        !offline_check.core.ready(),
        "rejected provider config must NOT remain running when disk rollback fails"
    );
    assert!(offline_check.core.target().is_err());
    // Restore the snapshot so we can finish verifying offline restart cleanly.
    fs::write(&active_snap, &backup_snap_bytes).unwrap();

    // Stop upstream server & verify offline restart boots cleanly with `mode = global` & `Auto = NodeC`!
    srv_task.abort();
    let _ = srv_task.await;
    offline_check.core.stop().await;

    let offline = app(root2);
    offline
        .activate(offline.core.generation(), None, false, None)
        .await
        .expect("offline restart after bg refresh + select_checked + pruning must succeed");
    let off_target = offline.core.target().unwrap();
    let off_cfg = off_target
        .client
        .fetch_configs(&off_target.url, &off_target.secret)
        .await
        .unwrap();
    assert!(off_cfg.mode.eq_ignore_ascii_case("global"));
    let off_proxies = off_target
        .client
        .fetch_proxies(&off_target.url, &off_target.secret)
        .await
        .unwrap();
    assert_eq!(
        off_proxies
            .proxies
            .get("Auto")
            .and_then(|g| g.now.as_deref()),
        Some("NodeC")
    );
    offline.core.stop().await;
}

fn rewrite_geosite_same_bytes(home: &Path) -> Result<()> {
    let path = home.join("geosite.dat");
    let bytes = fs::read(&path).map_err(|_| "geo")?;
    atomic(&path, &bytes)
}

fn corrupt_geosite(home: &Path) -> Result<()> {
    atomic(&home.join("geosite.dat"), b"broken-geo")
}

fn corrupt_geosite_then_fail(home: &Path) -> Result<()> {
    atomic(&home.join("geosite.dat"), b"broken-geo")?;
    Err("geo_update".into())
}

#[tokio::test]
async fn geo_update_keeps_rules_and_restores_partial_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let echo = serve(None, None).await;
    let geo_yaml = "rules:\n  - IP-CIDR,127.0.0.1/32,DIRECT,no-resolve\n  - GEOSITE,google,DIRECT\n  - MATCH,DIRECT\n";
    let s = app(root);
    activate(&s, geo_yaml).await.unwrap();
    let port = s.core.status().port.unwrap();
    let geo_path = root.join("mihomo/geosite.dat");
    let before = fs::read(&geo_path).unwrap();
    request(port, echo.port, "").await;

    *s.core.geo_hook.lock() = Some(rewrite_geosite_same_bytes);
    let updated = s.update_geo(s.core.generation()).await.unwrap();
    assert!(updated.can_update);
    assert_eq!(fs::read(&geo_path).unwrap(), before);
    request(port, echo.port, "").await;

    *s.core.geo_hook.lock() = Some(corrupt_geosite);
    let err = s.update_geo(s.core.generation()).await.unwrap_err();
    assert_eq!(err, "geo_invalid");
    assert_eq!(fs::read(&geo_path).unwrap(), before);
    assert!(s.core.ready());
    request(port, echo.port, "").await;

    *s.core.geo_hook.lock() = Some(corrupt_geosite_then_fail);
    let err = s.update_geo(s.core.generation()).await.unwrap_err();
    assert_eq!(err, "geo_update");
    assert_eq!(fs::read(&geo_path).unwrap(), before);
    assert!(s.core.ready());
    request(port, echo.port, "").await;
    s.core.stop().await;
}

#[test]
fn updated_geo_files_are_not_replaced_by_bundled_pins() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("mihomo");
    fs::create_dir_all(&home).unwrap();
    let custom = vec![7u8; 2048];
    atomic(&home.join("geosite.dat"), &custom).unwrap();
    crate::core_manager::geo::record_file(&home, "geosite.dat", "update").unwrap();
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/geo");
    let version = Version {
        draft: Draft {
            id: "0".repeat(64),
            source: "local".into(),
            nodes: 0,
            groups: 0,
            rules: 1,
            providers: 0,
            overrides: vec![],
            process_mode: "always".into(),
            issue: None,
        },
        id: "1".repeat(64),
        yaml_hash: "2".repeat(64),
        manifest: env!("PICO_MANIFEST_HASH").into(),
        port: 17890,
        mode: "rule".into(),
        selected: Default::default(),
        caches: vec![],
    };
    process::geo(
        &home,
        &bundle,
        &version,
        b"rules:\n- GEOSITE,google,DIRECT\n",
    )
    .unwrap();
    assert_eq!(fs::read(home.join("geosite.dat")).unwrap(), custom);
}

#[tokio::test]
async fn saved_profiles_switch_only_after_confirmation_and_rollback_both_indexes() {
    use crate::profiles::{self, Catalog, Change, ProfileOptions};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let yaml="mode: rule\nproxies: []\nproxy-groups: [{name: route, type: select, proxies: [DIRECT, REJECT]}]\nrules: ['IP-CIDR,127.0.0.0/8,DIRECT,no-resolve','MATCH,route']\n";
    let source = serve(None, Some(yaml.into())).await;
    let url = format!("http://127.0.0.1:{}/source", source.port);
    let gen = s.core.generation();
    let uid = profiles::create_remote(&s, &url, Default::default(), false, gen)
        .await
        .unwrap();
    let copy = profiles::create_remote(&s, &url, Default::default(), true, gen)
        .await
        .unwrap();
    let other =
        profiles::create_remote(&s, &format!("{url}?third"), Default::default(), false, gen)
            .await
            .unwrap();
    profiles::import_local_bytes(root, "local", yaml.as_bytes()).unwrap();
    assert_eq!(Catalog::load(root).unwrap().items.len(), 4);
    assert!(s.core.target().is_err());
    let first = profiles::preview_saved(root, &uid, true, gen)
        .await
        .unwrap();
    profiles::confirm(&s, &uid, &first.preview_token, &first.revision, gen)
        .await
        .unwrap();
    assert_eq!(
        profiles::delete_profile(root, &uid).unwrap_err(),
        "profile_active"
    );
    let gen = s.core.generation();
    let old = Index::load(root).unwrap().active.unwrap();
    s.select_checked(&s.core.target().unwrap(), "route", "REJECT")
        .await
        .unwrap();
    profiles::save_selection(root, &uid, "route", "REJECT").unwrap();
    profiles::refresh(&s, &other, gen, false).await.unwrap();
    assert_eq!(s.core.generation(), gen);
    let before = Catalog::load(root).unwrap().get(&uid).unwrap().clone();
    let replacement = serve(None, Some(yaml.replace("MATCH,route", "MATCH,DIRECT"))).await;
    let new_url = format!("http://127.0.0.1:{}/other", replacement.port);
    let change = || Change::Replace {
        url: new_url.clone(),
        options: ProfileOptions::default(),
    };
    let preview = profiles::preview_change(&s, &uid, &before.version(), change(), gen)
        .await
        .unwrap();
    assert_eq!(
        Catalog::load(root).unwrap().get(&uid).unwrap().url,
        before.url
    );
    *s.core.fault.lock() = Some("storage");
    assert!(
        profiles::confirm(&s, &uid, &preview.preview_token, &preview.revision, gen)
            .await
            .is_err()
    );
    assert_eq!(Index::load(root).unwrap().active.unwrap().id, old.id);
    let restored = Catalog::load(root).unwrap();
    assert_eq!(restored.current.as_ref(), Some(&uid));
    assert_eq!(restored.get(&uid).unwrap().url, before.url);
    assert_eq!(restored.get(&uid).unwrap().selected, before.selected);
    let gen = s.core.generation();
    let preview = profiles::preview_change(&s, &uid, &before.version(), change(), gen)
        .await
        .unwrap();
    profiles::confirm(&s, &uid, &preview.preview_token, &preview.revision, gen)
        .await
        .unwrap();
    let replaced = Catalog::load(root).unwrap();
    assert_eq!(replaced.get(&uid).unwrap().url.as_ref(), Some(&new_url));
    assert!(replaced.get(&uid).unwrap().selected.is_empty());
    let target = s.core.target().unwrap();
    let raw = target.client.fetch_proxies(&target.url, "").await.unwrap();
    assert_eq!(verify::member(&raw, "route", "DIRECT").unwrap(), "DIRECT");
    assert_eq!(replaced.get(&copy).unwrap().url, before.url);
    s.core.stop().await;
    source.task.abort();
    replacement.task.abort();
}

async fn subscription_server(
    original: &str,
) -> (String, watch::Sender<String>, tokio::task::JoinHandle<()>) {
    let (source, body) = watch::channel(original.to_owned());
    let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let url = format!("http://{}/source", server.local_addr().unwrap());
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = server.accept().await {
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf).await.unwrap();
            let data = body.borrow().clone();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nProfile-Update-Interval: 1\r\nConnection: close\r\n\r\n{data}", data.len());
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (url, source, task)
}

#[tokio::test]
async fn subscription_refresh_keeps_live_selectors_and_validates_members_before_commit() {
    use crate::profiles::{self, Catalog};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let original = r#"mode: rule
proxy-groups:
- {name: saved, type: select, proxies: [DIRECT, REJECT]}
- {name: live, type: select, proxies: [DIRECT, REJECT]}
- {name: removed, type: select, proxies: [DIRECT, REJECT]}
rules: ['IP-CIDR,127.0.0.0/8,DIRECT,no-resolve','MATCH,saved']
"#;
    let (url, source, task) = subscription_server(original).await;
    let gen = s.core.generation();
    let uid = profiles::create_remote(&s, &url, Default::default(), false, gen)
        .await
        .unwrap();
    let first = profiles::preview_saved(root, &uid, true, gen)
        .await
        .unwrap();
    profiles::confirm(&s, &uid, &first.preview_token, &first.revision, gen)
        .await
        .unwrap();
    let target = s.core.target().unwrap();
    for group in ["saved", "removed"] {
        s.select_checked(&target, group, "REJECT").await.unwrap();
        profiles::save_selection(root, &uid, group, "REJECT").unwrap();
    }
    // The controller's current choice can be newer than either on-disk index.
    verify::set_member(&target, "live", "REJECT").await.unwrap();
    let changed = original.replace("MATCH,saved", "MATCH,live");
    source.send_replace(changed.clone());
    profiles::refresh(&s, &uid, s.core.generation(), false)
        .await
        .unwrap();
    let raw = target.client.fetch_proxies(&target.url, "").await.unwrap();
    for group in ["saved", "live", "removed"] {
        assert_eq!(
            verify::member(&raw, group, "REJECT").unwrap(),
            "REJECT",
            "{group}"
        );
    }
    let active = Index::load(root).unwrap().active.unwrap();
    assert_eq!(active.selected["live"], "REJECT");
    assert_eq!(
        Catalog::load(root).unwrap().get(&uid).unwrap().selected,
        active.selected
    );

    source.send_replace(changed.replace(
        "removed, type: select, proxies: [DIRECT, REJECT]",
        "removed, type: select, proxies: [DIRECT]",
    ));
    let mut catalog = Catalog::load(root).unwrap();
    catalog.get_mut(&uid).unwrap().next_attempt_at = Some(0);
    catalog.commit(root).unwrap();
    assert_eq!(
        profiles::refresh(&s, &uid, s.core.generation(), true)
            .await
            .unwrap_err(),
        "selection_partial"
    );
    let active = Index::load(root).unwrap().active.unwrap();
    assert!(!active.selected.contains_key("removed"));
    assert_eq!(active.selected["live"], "REJECT");
    assert_eq!(active.selected["saved"], "REJECT");

    // Even a copy of this exact subscription owns independent group choices.
    let copy = profiles::create_remote(&s, &url, Default::default(), true, s.core.generation())
        .await
        .unwrap();
    for (id, expected) in [(&copy, "DIRECT"), (&uid, "REJECT")] {
        let gen = s.core.generation();
        let preview = profiles::preview_saved(root, id, true, gen).await.unwrap();
        profiles::confirm(&s, id, &preview.preview_token, &preview.revision, gen)
            .await
            .unwrap();
        let raw = target.client.fetch_proxies(&target.url, "").await.unwrap();
        assert_eq!(verify::member(&raw, "live", expected).unwrap(), expected);
    }

    task.abort();
    s.core.stop().await;
    let reopened = app(root);
    reopened
        .activate(reopened.core.generation(), None, false, None)
        .await
        .unwrap();
    let target = reopened.core.target().unwrap();
    let raw = target.client.fetch_proxies(&target.url, "").await.unwrap();
    assert_eq!(verify::member(&raw, "live", "REJECT").unwrap(), "REJECT");
    assert_eq!(verify::member(&raw, "removed", "DIRECT").unwrap(), "DIRECT");
    reopened.core.stop().await;
}

#[tokio::test]
async fn subscription_refresh_applies_latest_download_only_after_matching_editor_closes() {
    use crate::profiles::{self, Catalog};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = app(root);
    let original = "mode: rule\nrules: ['MATCH,DIRECT']\n";
    let (url, source, task) = subscription_server(original).await;
    let gen = s.core.generation();
    let uid = profiles::create_remote(&s, &url, Default::default(), false, gen)
        .await
        .unwrap();
    let other = profiles::create_remote(&s, &url, Default::default(), true, gen)
        .await
        .unwrap();
    let first = profiles::preview_saved(root, &uid, true, gen)
        .await
        .unwrap();
    profiles::confirm(&s, &uid, &first.preview_token, &first.revision, gen)
        .await
        .unwrap();
    let active_id = || Index::load(root).unwrap().active.unwrap().draft.id;
    let initial = active_id();
    let version =
        |site: &str| format!("mode: rule\nrules: ['DOMAIN,{site}.test,REJECT','MATCH,DIRECT']\n");
    source.send_replace(version("one"));
    profiles::refresh(&s, &other, s.core.generation(), false)
        .await
        .unwrap();
    assert_eq!(active_id(), initial);
    let mut catalog = Catalog::load(root).unwrap();
    assert!(!catalog.get(&other).unwrap().runtime_outdated);
    // Simulate an old pendingReview marker left behind by a prior release.
    let current = catalog.get_mut(&uid).unwrap();
    current.runtime_outdated = true;
    current.next_attempt_at = Some(0);
    catalog.commit(root).unwrap();
    profiles::refresh(&s, &uid, s.core.generation(), true)
        .await
        .unwrap();
    let running = active_id();
    assert_ne!(running, initial);
    let snapshot = Catalog::load(root).unwrap();
    assert!(!snapshot.get(&uid).unwrap().runtime_outdated);
    assert!(snapshot.materialized.unwrap().applied_at.is_some());
    profiles::refresh(&s, &uid, s.core.generation(), false)
        .await
        .unwrap();
    assert_eq!(active_id(), running);
    profiles::set_editing(&s, &uid, "old", true).await.unwrap();
    source.send_replace(version("two"));
    profiles::refresh(&s, &uid, s.core.generation(), false)
        .await
        .unwrap();
    profiles::set_editing(&s, &uid, "new", true).await.unwrap();
    profiles::set_editing(&s, &uid, "old", false).await.unwrap();
    let latest = version("three");
    source.send_replace(latest.clone());
    profiles::refresh(&s, &uid, s.core.generation(), false)
        .await
        .unwrap();
    let list = Catalog::load(root).unwrap().summaries(root);
    let item = list.items.iter().find(|p| p.uid == uid).unwrap();
    assert!(item.deferred && !item.conflict);
    assert_eq!(active_id(), running);
    task.abort();
    // The server is gone. Closing the editor must use the stored bytes.
    profiles::set_editing(&s, &uid, "new", false).await.unwrap();
    let catalog = Catalog::load(root).unwrap();
    let item = catalog.get(&uid).unwrap();
    assert_eq!(item.revision, digest::digest(latest.as_bytes()));
    assert!(item.versions.incoming.is_none());
    assert!(item.next_attempt_at.unwrap() > profiles::now_ts());
    assert_ne!(active_id(), running);
    assert_eq!(active_id(), catalog.materialized.unwrap().draft_id);
    s.core.stop().await;
}

#[tokio::test]
async fn private_log_stream_observes_real_mixed_traffic_without_changing_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let state = app(dir.path());
    let status = activate(&state, DIRECT).await.unwrap();
    let echo = serve(None, None).await;
    use crate::mihomo::logs::Action;
    assert!(state.core.target().unwrap().ipc.is_some());
    let logs = &state.logs;
    let batch = logs
        .control(logs.open_view().cursor, Action::Start, &state.core.endpoint)
        .unwrap();
    let connected = timeout(Duration::from_secs(5), async {
        let mut current = batch;
        loop {
            current = logs.next(current.cursor).await.unwrap();
            if serde_json::to_value(&current).unwrap()["status"] == "live" {
                break current;
            }
        }
    })
    .await
    .unwrap();
    let mut traffic = request(status.port.unwrap(), echo.port, "").await;
    let expected = format!("127.0.0.1:{}", echo.port);
    let update = timeout(Duration::from_secs(3), logs.next(connected.cursor))
        .await
        .unwrap()
        .unwrap();
    let json = serde_json::to_value(&update).unwrap();
    assert!(
        json["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["payload"]
                .as_str()
                .is_some_and(|p| p.contains(&expected))
                && row["kind"] == "TCP"),
        "{json}"
    );
    // WebView destruction may skip every frontend cleanup callback. Neither an
    // outstanding read nor a late enable from that view may revive its capture.
    crate::macos::window::detach_main_window(&state);
    let rebuilt = logs.open_view();
    let snapshot = serde_json::to_value(&rebuilt).unwrap();
    assert_eq!(snapshot["status"], "off");
    assert_eq!(snapshot["entries"], serde_json::json!([]));
    assert!(logs.next(update.cursor).await.is_none());
    assert!(logs
        .control(update.cursor, Action::Start, &state.core.endpoint)
        .is_none());
    transfer(&mut traffic, 1).await;
    assert_eq!(status.diagnostics, state.core.status().diagnostics);
    state.core.stop().await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn service_revalidates_even_a_rehashed_user_revision() {
    let dir = tempfile::tempdir().unwrap();
    let state = app(dir.path());
    activate(&state, DIRECT).await.unwrap();
    let mut v = active(dir.path());
    let mut check = |extra: &str| {
        let bytes = format!("{DIRECT}\n{extra}\n");
        v.yaml_hash = digest::digest(bytes.as_bytes());
        profile::service_config(&v, bytes.as_bytes())
    };
    let doc = check("external-controller: '0.0.0.0:9090'\nallow-lan: true\nmixed-port: 1").unwrap();
    assert_eq!(doc["allow-lan"], false);
    assert_eq!(doc["bind-address"], "127.0.0.1");
    assert!(doc["external-controller"].is_null());
    assert_ne!(doc["mixed-port"], 1);
    for input in [
        "tun: {enable: true}",
        "dns: {listen: '0.0.0.0:53'}",
        "ntp: {write-to-system: true}",
        "proxy-providers: {p: {type: file, path: /tmp/input}}",
    ] {
        assert!(check(input).is_err(), "{input}");
    }
    state.core.stop().await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn tun_session_simulated_with_real_listener_and_rollback() {
    use super::tun::Action::*;
    let dir = tempfile::tempdir().unwrap();
    let state = app(dir.path());
    let run = |action| state.tun_action(action, state.core.generation());
    assert!(state.core.status().service.simulated);
    assert_eq!(
        state
            .manage_service(service::Action::Install, state.core.generation())
            .await
            .unwrap()
            .service
            .state,
        "ready"
    );
    assert_eq!(
        run(Enable).await.unwrap().tun.error.as_deref(),
        Some("core")
    );
    let activated = activate(&state, DIRECT).await.unwrap();
    let yaml = state.read_active_runtime_yaml().unwrap().yaml;
    let status = run(Enable).await.unwrap();
    assert!(status.tun.active, "{:?}", status.tun.error);
    assert_eq!(status.port, activated.port);
    assert_eq!(state.read_active_runtime_yaml().unwrap().yaml, yaml);
    assert!(run(Check).await.unwrap().tun.active);
    let status = activate(&state, "rules: ['MATCH,REJECT']\n").await.unwrap();
    assert!(status.tun.active);
    assert!(!run(Disable).await.unwrap().tun.active);
    assert!(state.core.ready());
    *state.core.fault.lock() = Some("tun_commit");
    let failed = run(Enable).await.unwrap();
    assert_eq!(failed.tun.error.as_deref(), Some("tun_commit"));
    assert!(!failed.tun.active && failed.instance.is_some());
    assert!(run(Enable).await.unwrap().tun.active);
    let status = state
        .manage_service(service::Action::Uninstall, state.core.generation())
        .await
        .unwrap();
    assert!(!status.tun.active && status.instance.is_none());
    assert_eq!(status.service.state, "missing");
    assert!(status.source == Source::Unconfigured);
    assert_eq!(
        activate(&state, DIRECT).await.err().as_deref(),
        Some("service_missing")
    );
    assert!(!state.core.ready());
    assert_eq!(
        run(Enable).await.unwrap().tun.error.as_deref(),
        Some("missing")
    );
    state.core.stop().await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn tun_simulation_answers_udp_dns_and_drops_on_crash() {
    use super::tun::Action::*;
    let dir = tempfile::tempdir().unwrap();
    let state = app(dir.path());
    let supervisor = tokio::spawn(state.clone().supervise());
    tokio::task::yield_now().await;
    activate(
        &state,
        "hosts: {test.invalid: 192.0.2.42}\nrules: ['MATCH,REJECT']\n",
    )
    .await
    .unwrap();
    let run = |action| state.tun_action(action, state.core.generation());
    state
        .manage_service(service::Action::Install, state.core.generation())
        .await
        .unwrap();
    let status = run(Enable).await.unwrap();
    assert!(status.tun.active);

    // Synthetic Darwin utun frame. DNS must be answered by Mihomo's local
    // hosts table even though the rule rejects all forwarded traffic.
    let socket = {
        let slot = state.core.running.lock().await;
        let tun = slot.as_ref().unwrap().tun.as_ref().unwrap();
        tun.simulated_socket()
    };
    let query =
        b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04test\x07invalid\x00\x00\x01\x00\x01";
    let mut packet = vec![0u8; 32];
    packet[3] = libc::AF_INET as u8;
    packet[4] = 0x45;
    packet[6..8].copy_from_slice(&((28 + query.len()) as u16).to_be_bytes());
    packet[12..14].copy_from_slice(&[64, 17]);
    packet[16..24].copy_from_slice(&[198, 18, 0, 1, 192, 0, 2, 53]);
    let sum = packet[4..24]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u32::from(u16::from_be_bytes([b[0], b[1]])))
        .sum::<u32>();
    packet[14..16].copy_from_slice(&(!((sum + (sum >> 16)) as u16)).to_be_bytes());
    packet[24..28].copy_from_slice(&[0xc0, 0x01, 0, 53]);
    packet[28..30].copy_from_slice(&((8 + query.len()) as u16).to_be_bytes());
    packet.extend_from_slice(query);
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket.send(&packet).unwrap();
    let mut reply = [0u8; 1504];
    let n = socket.recv(&mut reply).unwrap();
    assert!(n > 44 && reply[..n].ends_with(&[192, 0, 2, 42]));
    assert_eq!(&reply[32..34], &query[..2]);
    {
        let slot = state.core.running.lock().await;
        let pid = slot.as_ref().unwrap().pid;
        // SAFETY: the unreaped child is ours, on the single-threaded test runtime.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    }
    until("TUN recovered in Mixed-only mode", || {
        let current = state.core.status();
        current.instance.is_some() && current.instance != status.instance && !current.busy
    })
    .await;
    let recovered = state.core.status();
    assert!(!recovered.tun.active && recovered.tun.error.is_some());
    assert_eq!(status.port, recovered.port);
    state.core.stop().await;
    supervisor.abort();
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn tun_permission_version_and_system_proxy_are_independent() {
    use super::tun::Action::*;
    let dir = tempfile::tempdir().unwrap();
    let state = app(dir.path());
    let run = |action| state.tun_action(action, state.core.generation());
    let first = activate(&state, DIRECT).await.unwrap();
    let port = first.port.unwrap();
    state
        .set_system_proxy_checked(first.generation, true, None)
        .await
        .unwrap();
    for service in [
        "incompatible",
        "unavailable",
        "unsupported",
        "invalidBundle",
    ] {
        state.core.update(|s| s.service.state = service);
        let refused = run(Enable).await.unwrap();
        assert_eq!(refused.tun.error.as_deref(), Some(service));
        assert!(!refused.tun.active);
        assert_eq!(refused.instance, first.instance);
        assert!(state.sysproxy.is_active_on_port(port));
    }
    let repaired = state
        .manage_service(service::Action::Repair, state.core.generation())
        .await
        .unwrap();
    assert_eq!(repaired.service.state, "ready");
    assert!(repaired.instance.is_none() && !state.sysproxy.is_active_on_port(port));
    assert!(!repaired.tun.active);
    let resumed = state
        .activate(repaired.generation, None, true, None)
        .await
        .unwrap();
    assert_eq!(resumed.port, Some(port));
    state
        .set_system_proxy_checked(resumed.generation, true, None)
        .await
        .unwrap();
    let live = run(Enable).await.unwrap();
    assert!(live.tun.active && state.sysproxy.is_active_on_port(port));
    request(port, serve(None, None).await.port, "").await;
    let restarted = state
        .activate(live.generation, None, true, None)
        .await
        .unwrap();
    assert!(!restarted.tun.active);
    assert!(state.sysproxy.is_active_on_port(port));
    assert!(run(Enable).await.unwrap().tun.active);
    // Simulate a lost listener while Mixed and the child are still alive.
    let base = runtime(&dir.path().join("mihomo"), &active(dir.path()).id);
    state
        .core
        .target()
        .unwrap()
        .client
        .reload(&base)
        .await
        .unwrap();
    state.poll_tun().await;
    let fallback = state.core.status();
    assert!(!fallback.tun.active && fallback.instance.is_some());
    assert_eq!(fallback.tun.error.as_deref(), Some("listener"));
    assert!(state.sysproxy.is_active_on_port(port));
    request(port, serve(None, None).await.port, "").await;
    assert!(run(Enable).await.unwrap().tun.active);
    state.sysproxy.begin_shutdown_and_restore().await.unwrap();
    state.release_tun_for_exit().await.unwrap();
    assert!(!state.core.status().tun.active);
    state.core.stop().await;
    assert!(!app(dir.path()).core.status().tun.active);
}
