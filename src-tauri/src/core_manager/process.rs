use super::{digest, storage::*, Result};
use crate::mihomo::transport::Endpoint;
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    sync::oneshot,
};

pub type Diagnostics = Arc<Mutex<VecDeque<String>>>;
pub(super) fn record(log: &Diagnostics, code: &'static str) {
    let mut log = log.lock();
    if log.len() >= 12 {
        log.pop_front();
    }
    log.push_back(format!("{} {code}", chrono::Utc::now().timestamp()));
}
// Never retain a raw line. Child output can contain arbitrary credentials.
fn drain(
    mut pipe: impl AsyncRead + Unpin + Send + 'static,
    startup: std::sync::Weak<Diagnostics>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0; 4096];
        let mut line = Vec::with_capacity(1024);
        while let Ok(n) = pipe.read(&mut buf).await {
            if n == 0 {
                break;
            }
            // Keep draining both pipes for the child lifetime. Only classify output
            // during preflight / startup so runtime warnings cannot evict diagnostics.
            let Some(log) = startup.upgrade() else {
                continue;
            };
            for &b in &buf[..n] {
                if b == b'\n' {
                    let s = String::from_utf8_lossy(&line);
                    for (needle, code) in [
                        ("Mixed(http+socks) server error", "port_conflict"),
                        ("level=fatal", "fatal"),
                        ("level=error", "error"),
                        ("level=warning", "warning"),
                    ] {
                        if s.contains(needle) {
                            record(&log, code);
                            break;
                        }
                    }
                    line.clear()
                } else if line.len() < 1024 {
                    line.push(b)
                }
            }
        }
    })
}

pub struct Ipc {
    pub path: PathBuf,
    #[cfg(unix)]
    _dir: tempfile::TempDir,
    #[cfg(windows)]
    sddl: String,
}
#[cfg(all(test, windows))]
impl Ipc {
    pub fn sddl(&self) -> &str {
        &self.sddl
    }
}
#[cfg(unix)]
pub fn private_ipc(home: &Path) -> Result<Ipc> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let max = if cfg!(target_os = "macos") { 104 } else { 108 };
    for base in [
        home.to_path_buf(),
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
    ] {
        let Ok(base) = base.canonicalize() else {
            continue;
        };
        let Ok(dir) = tempfile::Builder::new()
            .prefix("pc-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(base)
        else {
            continue;
        };
        let path = dir.path().join("m.sock");
        if path.as_os_str().len() >= max {
            continue;
        }
        check(dir.path(), true)?;
        if dir.path().canonicalize().ok().as_deref() != Some(dir.path())
            || dir.path().metadata().map_err(|_| "permissions")?.mode() & 0o777 != 0o700
        {
            return Err("permissions".into());
        }
        return Ok(Ipc { path, _dir: dir });
    }
    Err("private_ipc".into())
}

#[cfg(windows)]
pub fn private_ipc(home: &Path) -> Result<Ipc> {
    let sid = current_sid()?;
    let key = digest::digest(format!("{sid}:{}:{}", home.display(), unique_id()).as_bytes());
    Ok(Ipc {
        path: PathBuf::from(format!(r"\\.\pipe\pico-{key}")),
        sddl: format!("D:P(A;;GRGW;;;{sid})"),
    })
}

pub fn binary() -> Result<PathBuf> {
    #[cfg(not(test))]
    let path = std::env::current_exe()
        .map_err(|_| "binary")?
        .with_file_name(format!("pico-mihomo{}", std::env::consts::EXE_SUFFIX));
    #[cfg(test)]
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(env!("PICO_TEST_BINARY"));
    if path.is_symlink()
        || digest::executable(&path).map_err(|_| "binary")? != env!("PICO_CORE_HASH")
    {
        return Err("binary".into());
    }
    Ok(path)
}

pub fn geo(home: &Path, bundle: &Path, v: &Version, yaml: &[u8]) -> Result<()> {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../core-assets.json")).map_err(|_| "geo")?;
    let mut content = String::from_utf8_lossy(yaml).to_ascii_lowercase();
    let geodata_mode = content.contains("geodata-mode: true");
    // Also inspect cached rule-provider payloads so offline Geo assets referenced
    // inside classical rule-providers are released before preflight and startup.
    for cache in &v.caches {
        if cache.kind != "rule-providers" || cache.hash.is_empty() {
            continue;
        }
        let path = home.join("providers").join(&v.id).join(&cache.key);
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(text) = std::str::from_utf8(&bytes) {
                content.push('\n');
                content.push_str(&text.to_ascii_lowercase());
            }
        }
    }
    for (file, asset) in manifest["geo"].as_object().unwrap() {
        let required = match file.as_str() {
            "geosite.dat" => content.contains("geosite"),
            "ASN.mmdb" => content.contains("ip-asn") || content.contains("ipasn"),
            "geoip.dat" => content.contains("geoip") && geodata_mode,
            _ => content.contains("geoip") && !geodata_mode,
        };
        if !required {
            continue;
        }
        let hash = asset["sha256"].as_str().unwrap();
        let dst = home.join(file);
        if dst.is_symlink() {
            return Err("geo".into());
        }
        if dst.exists() {
            if crate::core_manager::geo::keep_updated(home, file, &dst)? {
                continue;
            }
            if checked_bytes(&dst, hash).is_ok() {
                let _ = crate::core_manager::geo::record_file(home, file, "bundle");
                continue;
            }
            // Existing Geo file does not match the current pinned digest (e.g. after a Pico
            // release upgraded bundled Geo assets). Verify the existing path is a private
            // regular file, then replace it atomically from the newly verified bundled asset.
            check(&dst, false).map_err(|_| "geo")?;
        }
        let path = bundle.join(file);
        if path.is_symlink() {
            return Err("geo".into());
        }
        let bytes = std::fs::read(path).map_err(|_| "geo")?;
        if digest::digest(&bytes) != hash {
            return Err("geo".into());
        }
        atomic(&dst, &bytes)?;
        crate::core_manager::geo::record_file(home, file, "bundle")?;
    }
    Ok(())
}

fn command(
    exe: &Path,
    home: &Path,
    version: &Version,
    ipc: Option<&Ipc>,
    log: &Arc<Diagnostics>,
    #[cfg(target_os = "macos")] tun_fd: Option<i32>,
) -> Result<(Child, [tokio::task::JoinHandle<()>; 2])> {
    let file = runtime(home, &version.id);
    if !home.is_absolute() || !exe.is_absolute() {
        return Err("unsafe_path".into());
    }
    for dir in [
        home.to_owned(),
        home.join("revisions"),
        home.join("revisions").join(&version.id),
    ] {
        check(&dir, true)?
    }
    checked_bytes(&file, &version.yaml_hash)?;
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .current_dir(home)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in [
        "PATH",
        "SystemRoot",
        "WINDIR",
        "SYSTEMDRIVE",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "TMPDIR",
        "LANG",
        "TZ",
    ] {
        if let Some(val) = std::env::var_os(k) {
            cmd.env(k, val);
        }
    }
    #[cfg(unix)]
    // SAFETY: umask is async-signal-safe. Only the forked child is affected.
    unsafe {
        cmd.pre_exec(|| {
            libc::umask(0o077);
            Ok(())
        });
    }
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    #[cfg(target_os = "macos")]
    let file = if let Some(fd) = tun_fd {
        cmd.stdin(Stdio::piped());
        // SAFETY: only the forked child inherits the validated packet socket.
        // fcntl is async-signal-safe and the parent keeps FD_CLOEXEC.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        PathBuf::from("-")
    } else {
        file
    };
    cmd.arg("-d").arg(home).arg("-f").arg(file);
    if let Some(ipc) = ipc {
        #[cfg(windows)]
        cmd.env("LISTEN_NAMEDPIPE_SDDL", &ipc.sddl)
            .arg("-ext-ctl-pipe");
        #[cfg(unix)]
        cmd.arg("-ext-ctl-unix");
        cmd.arg(&ipc.path);
    } else {
        cmd.arg("-t");
    }
    let mut child = cmd.spawn().map_err(|_| "launch")?;
    let drains = [
        drain(child.stdout.take().unwrap(), Arc::downgrade(log)),
        drain(child.stderr.take().unwrap(), Arc::downgrade(log)),
    ];
    Ok((child, drains))
}

pub async fn preflight(
    root: &Path,
    bundle: &Path,
    v: &Version,
    bytes: &[u8],
    log: &Diagnostics,
) -> Result<()> {
    let temp = tempfile::Builder::new()
        .prefix("check-")
        .tempdir_in(root.join("staging"))
        .map_err(|_| "storage")?;
    let home = temp.path();
    private_dir(home)?;
    for dir in [
        home.join("revisions"),
        home.join("revisions").join(&v.id),
        home.join("providers"),
        home.join("providers").join(&v.id),
    ] {
        private_dir(&dir)?
    }
    atomic(&runtime(home, &v.id), bytes)?;
    for c in &v.caches {
        if c.hash.is_empty() {
            continue;
        }
        let path = PathBuf::from("providers").join(&v.id).join(&c.key);
        atomic(
            &home.join(&path),
            &checked_bytes(&root.join("mihomo").join(path), &c.hash)?,
        )?;
    }
    geo(home, bundle, v, bytes)?;
    let startup = Arc::new(log.clone());
    let (mut child, [stdout_drain, stderr_drain]) = command(
        &binary()?,
        home,
        v,
        None,
        &startup,
        #[cfg(target_os = "macos")]
        None,
    )?;
    let outcome = match tokio::time::timeout(Duration::from_secs(10), child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(_) => Err("preflight".into()),
        Err(_) => {
            let _ = child.kill().await;
            Err("preflight_timeout".into())
        }
    };
    // Allow pipe drain tasks to classify buffered preflight output before dropping `startup`.
    let _ = tokio::time::timeout(Duration::from_millis(200), async {
        let _ = tokio::join!(stdout_drain, stderr_drain);
    })
    .await;
    outcome
}

pub struct Running {
    #[cfg(target_os = "macos")]
    pub tun: Option<super::tun::Config>,
    pub endpoint: Endpoint,
    pub pid: u32,
    pub id: String,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<bool>,
}
impl Running {
    pub fn alive(&self) -> bool {
        !self.task.is_finished()
    }
    pub async fn stop(self) {
        let _ = self.stop_checked().await;
    }
    pub async fn stop_checked(self) -> bool {
        #[cfg(target_os = "macos")]
        drop(self.tun);
        let _ = self.stop.send(());
        self.task.await.unwrap_or(false)
    }
}

fn pid_live(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal zero tests existence only. Never signal a recovered PID.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };
        // Another observer may still hold a handle after exit. Only a signaled
        // process or a missing PID proves the owner has stopped.
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            GetLastError() != ERROR_INVALID_PARAMETER
        } else {
            let exited = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
            CloseHandle(handle);
            !exited
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn exited_child_with_an_open_handle_is_not_a_live_owner() {
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert!(!pid_live(child.id()));
    assert!(pid_live(std::process::id()));
}

fn pid_executable(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn proc_pidpath(
                pid: libc::c_int,
                buffer: *mut libc::c_void,
                buffersize: u32,
            ) -> libc::c_int;
        }
        let mut buf = vec![0u8; 4096];
        // SAFETY: proc_pidpath writes at most buf.len() bytes into buf and returns byte count (>0 on success).
        let len = unsafe {
            proc_pidpath(
                pid as libc::c_int,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
            )
        };
        if len > 0 && (len as usize) <= buf.len() {
            buf.truncate(len as usize);
            String::from_utf8(buf).ok().map(PathBuf::from)
        } else {
            None
        }
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
    #[cfg(windows)]
    unsafe {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 4096];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok != 0 && len > 0 {
            Some(PathBuf::from(OsString::from_wide(&buf[..len as usize])))
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}

fn is_private_pico_socket(sock: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Some(parent) = sock.parent() else {
            return false;
        };
        sock.file_name().and_then(|n| n.to_str()) == Some("m.sock")
            && parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pc-"))
            && check(parent, true).is_ok()
            && parent.metadata().is_ok_and(|m| m.mode() & 0o777 == 0o700)
    }
    #[cfg(windows)]
    {
        sock.to_str()
            .is_some_and(|s| s.starts_with(r"\\.\pipe\pico-"))
    }
}

fn owns_ipc(pid: u32, sock: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Ok(out) = std::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", "-a", "-p", &pid.to_string(), "-U", "-Fn"])
            .output()
        else {
            return false;
        };
        let expected = format!("n{}", sock.display());
        let canonical = sock
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .map(|p| format!("n{}", p.join("m.sock").display()));
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line == expected || canonical.as_deref() == Some(line))
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            return false;
        };
        let sockets: std::collections::HashSet<_> = fds
            .flatten()
            .filter_map(|f| std::fs::read_link(f.path()).ok())
            .collect();
        let Ok(table) = std::fs::read_to_string("/proc/net/unix") else {
            return false;
        };
        let expected = sock.to_string_lossy();
        let canonical = sock
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .map(|p| p.join("m.sock").to_string_lossy().into_owned());
        table.lines().skip(1).any(|line| {
            let cols: Vec<_> = line.split_whitespace().collect();
            cols.len() >= 8
                && (cols[7] == expected.as_ref() || canonical.as_deref() == Some(cols[7]))
                && sockets.contains(Path::new(&format!("socket:[{}]", cols[6])))
        })
    }
    #[cfg(windows)]
    {
        let _ = pid;
        is_private_pico_socket(sock)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (pid, sock);
        false
    }
}

fn cleanup_stale_ipc(ipc: Option<&str>) {
    #[cfg(unix)]
    if let Some(ipc) = ipc {
        let sock = Path::new(ipc);
        let Some(parent) = sock.parent() else {
            return;
        };
        if !is_private_pico_socket(sock) {
            return;
        }
        if sock.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(sock);
        }
        let _ = std::fs::remove_dir(parent);
    }
    #[cfg(not(unix))]
    let _ = ipc;
}

fn read_owner_record(path: &Path) -> Result<(u32, serde_json::Value)> {
    check(path, false)?;
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).map_err(|_| "owner")?).map_err(|_| "owner")?;
    let pid = value["pid"]
        .as_u64()
        .filter(|v| *v > 0 && *v <= i32::MAX as u64)
        .ok_or("owner")? as u32;
    Ok((pid, value))
}

pub fn has_live_owner_record(root: &Path) -> bool {
    if super::service::required() {
        return false;
    }
    let path = root.join("recovery/child.json");
    if !path.exists() {
        return false;
    }
    read_owner_record(&path).is_ok_and(|(pid, _)| pid_live(pid))
}

pub fn check_owner(root: &Path) -> Result<()> {
    if super::service::required() {
        return Ok(());
    }
    let path = root.join("recovery/child.json");
    if !path.exists() {
        return Ok(());
    }
    let (pid, value) = read_owner_record(&path)?;
    if pid_live(pid) {
        return Err("owner".into());
    }
    cleanup_stale_ipc(value["ipc"].as_str());
    let _ = std::fs::remove_file(&path);
    Ok(())
}

async fn verify_orphan_record(root: &Path) -> Option<(u32, String)> {
    if super::service::required() {
        return None;
    }
    let path = root.join("recovery/child.json");
    if !path.exists() {
        return None;
    }
    let (pid, value) = read_owner_record(&path).ok()?;
    if !pid_live(pid) {
        return None;
    }
    // 1. Must belong to this exact Pico data directory.
    let expected_home = root.join("mihomo").canonicalize().ok()?;
    let recorded_home = PathBuf::from(value["home"].as_str()?).canonicalize().ok()?;
    if recorded_home != expected_home {
        return None;
    }
    // 2. Recorded binary digest must match our bundled core digest.
    if value["digest"].as_str() != Some(env!("PICO_CORE_HASH")) {
        return None;
    }
    let recorded_exe = PathBuf::from(value["exe"].as_str().filter(|s| !s.is_empty())?);
    let ipc_str = value["ipc"].as_str().filter(|s| !s.is_empty())?.to_owned();
    let ipc_path = PathBuf::from(&ipc_str);
    if !is_private_pico_socket(&ipc_path) {
        return None;
    }
    // 3. Live PID must be executing the exact pinned pico-mihomo binary and own the private IPC.
    let check_ipc = ipc_path.clone();
    let owns_exe_and_ipc = tokio::task::spawn_blocking(move || {
        let live_exe = pid_executable(pid)?;
        let same_path = live_exe == recorded_exe
            || live_exe
                .canonicalize()
                .ok()
                .zip(recorded_exe.canonicalize().ok())
                .is_some_and(|(a, b)| a == b);
        if !same_path {
            return Some(false);
        }
        let digest_ok = !live_exe.is_symlink()
            && digest::executable(&live_exe).is_ok_and(|h| h == env!("PICO_CORE_HASH"));
        Some(digest_ok && owns_ipc(pid, &check_ipc))
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false);
    if !owns_exe_and_ipc {
        return None;
    }
    // 4. Private IPC must actively respond with our pinned Mihomo version.
    let endpoint = Endpoint::local(ipc_path).ok()?;
    let version = tokio::time::timeout(
        Duration::from_secs(1),
        endpoint
            .client
            .fetch_version(crate::mihomo::transport::LOCAL, ""),
    )
    .await
    .ok()?
    .ok()?;
    if version != super::verify::include_version() {
        return None;
    }
    Some((pid, ipc_str))
}

pub async fn is_verified_orphan(root: &Path) -> bool {
    verify_orphan_record(root).await.is_some()
}

// Explicit user-initiated recovery for a positively verified orphan pico-mihomo
// left behind by a force-quit or crash. Never signals any unverified PID.
pub async fn stop_verified_orphan(root: &Path) -> Result<()> {
    let Some((pid, ipc)) = verify_orphan_record(root).await else {
        return Err("owner".into());
    };
    #[cfg(unix)]
    {
        // SAFETY: pid was just verified across home, binary digest, private 0700 IPC, and lsof/proc ownership.
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        for _ in 0..50 {
            if !pid_live(pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if pid_live(pid)
            && verify_orphan_record(root)
                .await
                .is_some_and(|(p, _)| p == pid)
        {
            // SAFETY: re-verified immediately before SIGKILL.
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
            }
            for _ in 0..20 {
                if !pid_live(pid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE,
            },
        };
        // SAFETY: pid was positively verified above.
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if !handle.is_null() {
                TerminateProcess(handle, 1);
                WaitForSingleObject(handle, 2000);
                CloseHandle(handle);
            }
        }
    }
    if pid_live(pid) {
        return Err("owner".into());
    }
    cleanup_stale_ipc(Some(&ipc));
    let path = root.join("recovery/child.json");
    if let Err(e) = std::fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err("storage".into());
        }
    }
    Ok(())
}

// Explicit user-initiated repair path for PID reuse after a crash or reboot.
// Refuses to clear if the recorded private IPC still responds or the live PID
// still matches the recorded pico-mihomo executable.
pub async fn clear_owner_record(root: &Path) -> Result<()> {
    if super::service::required() {
        return Err("owner".into());
    }
    let path = root.join("recovery/child.json");
    if !path.exists() {
        return Ok(());
    }
    let (pid, value) = read_owner_record(&path)?;
    let ipc = value["ipc"].as_str().map(str::to_owned);
    if pid_live(pid) {
        if let Some(ref ipc_path) = ipc {
            if let Ok(endpoint) = Endpoint::local(PathBuf::from(ipc_path)) {
                let alive = tokio::time::timeout(
                    Duration::from_secs(1),
                    endpoint
                        .client
                        .fetch_version(crate::mihomo::transport::LOCAL, ""),
                )
                .await
                .is_ok_and(|res| res.is_ok());
                if alive {
                    return Err("owner".into());
                }
            }
        }
        if let Some(recorded_exe) = value["exe"].as_str().filter(|s| !s.is_empty()) {
            let recorded = PathBuf::from(recorded_exe);
            let actual = tokio::task::spawn_blocking(move || pid_executable(pid))
                .await
                .ok()
                .flatten();
            let same_exe = match actual {
                Some(live_exe) => {
                    live_exe == recorded
                        || live_exe
                            .canonicalize()
                            .ok()
                            .zip(recorded.canonicalize().ok())
                            .is_some_and(|(a, b)| a == b)
                }
                // If we cannot inspect the live PID's executable, refuse conservatively.
                None => true,
            };
            if same_exe {
                return Err("owner".into());
            }
        }
    }
    cleanup_stale_ipc(ipc.as_deref());
    std::fs::remove_file(&path).map_err(|_| "storage")?;
    Ok(())
}

pub async fn start(
    root: &Path,
    v: &Version,
    log: &Arc<Diagnostics>,
    exited: tokio::sync::mpsc::UnboundedSender<String>,
    #[cfg(target_os = "macos")] tun: Option<super::tun::Config>,
    #[cfg(target_os = "macos")] bytes: &[u8],
) -> Result<Running> {
    #[cfg(target_os = "macos")]
    if super::service::required() {
        let (session, pid) =
            super::service::Session::launch(root, v, bytes, tun.clone(), log.as_ref().clone())
                .await?;
        let mut endpoint =
            Endpoint::local(PathBuf::from("/private/var/run/com.qzj.pico.tun/m.sock"))?;
        endpoint.client.service = Some(session.clone());
        let (stop, rx) = oneshot::channel();
        let id = unique_id();
        let instance = id.clone();
        let task = tokio::spawn(async move {
            let result = session.supervise(pid, rx).await;
            if matches!(result, Ok(true)) {
                let _ = exited.send(instance);
            }
            matches!(result, Ok(false))
        });
        return Ok(Running {
            tun,
            endpoint,
            pid,
            id,
            stop,
            task,
        });
    }
    check_owner(root)?;
    let home = root.join("mihomo");
    let ipc = private_ipc(&home)?;
    let endpoint = Endpoint::local(ipc.path.clone())?;
    let exe = binary()?;
    #[cfg(target_os = "macos")]
    let yaml = tun.as_ref().map(|t| t.render(bytes)).transpose()?;
    let (mut child, _drains) = command(
        &exe,
        &home,
        v,
        Some(&ipc),
        log,
        #[cfg(target_os = "macos")]
        tun.as_ref().and_then(|t| t.packet_fd()),
    )?;
    #[cfg(target_os = "macos")]
    if let Some(yaml) = yaml {
        use tokio::io::AsyncWriteExt;
        let mut stdin = child.stdin.take().ok_or("launch")?;
        tokio::time::timeout(Duration::from_secs(5), stdin.write_all(yaml.as_bytes()))
            .await
            .map_err(|_| "launch")?
            .map_err(|_| "launch")?;
    }
    let pid = child.id().ok_or("launch")?;
    let path = root.join("recovery/child.json");
    let id = unique_id();
    let saved = save(
        &path,
        &serde_json::json!({"pid":pid,"id":id,"started":chrono::Utc::now().timestamp_millis(),"exe":exe,"digest":env!("PICO_CORE_HASH"),"home":home,"ipc":ipc.path}),
    );
    let (stop, mut rx) = oneshot::channel();
    let instance = id.clone();
    let task = tokio::spawn(async move {
        let unexpected = tokio::select! {
            _ = child.wait() => true,
            _ = &mut rx => {
                #[cfg(unix)]
                if matches!(child.try_wait(), Ok(None)) {
                    // SAFETY: this is our still-unreaped child, never a PID read from disk.
                    unsafe { libc::kill(pid as i32, libc::SIGTERM); }
                    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                }
                if child.id().is_some() { let _ = child.kill().await; }
                false
            }
        };
        if child.id().is_none() {
            let _ = std::fs::remove_file(path);
            drop(ipc);
        }
        if unexpected {
            let _ = exited.send(instance);
        }
        child.id().is_none()
    });
    if let Err(err) = saved {
        let _ = stop.send(());
        let _ = task.await;
        return Err(err);
    }
    Ok(Running {
        #[cfg(target_os = "macos")]
        tun,
        endpoint,
        pid,
        id,
        stop,
        task,
    })
}
