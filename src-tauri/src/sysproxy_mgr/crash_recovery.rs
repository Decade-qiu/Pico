//! When launchd terminates a dead owner's core, macOS can still have HTTP,
//! HTTPS and SOCKS pointed at that port. Reconcile the user-owned journal in
//! the same login context. The root service never reads or trusts this file.
use super::*;
use std::io::{Read, Write};
use std::process::{ChildStdin, Command, Stdio};

const ARG: &str = "--pico-watch-system-proxy";

#[derive(Default)]
pub(super) struct Watcher(parking_lot::Mutex<Option<ChildStdin>>);

impl Watcher {
    pub(super) fn arm(&self, root: &Path) -> Result<(), String> {
        if is_isolated_runtime() {
            return Ok(());
        }
        let mut slot = self.0.lock();
        if slot.is_some() {
            return Ok(());
        }
        let mut child = Command::new(std::env::current_exe().map_err(|_| "sysproxy_read_failed")?)
            .arg(ARG)
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "sysproxy_read_failed")?;
        *slot = child.stdin.take();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    pub(super) fn disarm(&self) {
        if let Some(mut pipe) = self.0.lock().take() {
            let _ = pipe.write_all(&[1]);
        }
    }
}

pub(crate) fn maybe_run() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    if is_isolated_runtime() {
        return true;
    }
    let Some(root) = args.next().map(PathBuf::from) else {
        return true;
    };
    // The worker can only operate on the production data directory of its
    // own login. Never accept an arbitrary recovery root from a command line.
    let Some(home) = std::env::home_dir() else {
        return true;
    };
    let production = home.join("Library/Application Support/com.qzj.pico");
    if production.canonicalize().ok().as_ref() != Some(&root) {
        return true;
    }
    if !matches!(std::io::stdin().read(&mut [0]), Ok(0)) {
        return true;
    }
    // EOF without a disarm byte. A new instance that already holds the
    // exclusive lock will perform startup recovery itself.
    let Ok((root, _lock)) = crate::core_manager::storage::lock_root(&production, None) else {
        return true;
    };
    let manager = SysProxyManager::new(&root, &AppSettings::default());
    if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        rt.block_on(manager.recover_on_startup(false));
    }
    true
}
