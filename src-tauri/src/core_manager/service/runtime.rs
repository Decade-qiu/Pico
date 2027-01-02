use super::*;
use std::{
    ffi::CString,
    fs::File,
    io::Write,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

extern "C" {
    fn pico_core_service_prepare(handle: *mut usize, exe: i32) -> i32;
    fn pico_core_service_request(
        handle: usize,
        action: i32,
        fd: i32,
        name: *const libc::c_char,
        port: i32,
        value: *mut i32,
        startup: *mut i32,
    ) -> i32;
    fn pico_core_service_release(handle: usize);
}

// Keep in sync with tun/protocol.h. An XPC connection is the session identity.
// No PID, command line, destination path or environment crosses this interface.
#[repr(i32)]
enum Request {
    Stage = 3,
    Start,
    Stop,
    Status,
    Verify,
    Connect,
    Commit,
    Network,
}

pub(crate) struct Session {
    handle: usize,
    startup: parking_lot::Mutex<Option<process::Diagnostics>>,
    geo_digests: parking_lot::Mutex<std::collections::HashMap<&'static str, String>>,
}

fn result(rc: i32) -> Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(code(rc).into())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the last Arc exclusively consumes the retained XPC connection.
        unsafe { pico_core_service_release(self.handle) }
    }
}

impl Session {
    fn open(log: process::Diagnostics) -> Result<Self> {
        let exe = File::open(process::binary()?).map_err(|_| "binary")?;
        let mut handle = 0;
        // SAFETY: the descriptor and output slot live through the synchronous call.
        unsafe { result(pico_core_service_prepare(&mut handle, exe.as_raw_fd()))? };
        Ok(Self {
            handle,
            startup: parking_lot::Mutex::new(Some(log)),
            geo_digests: Default::default(),
        })
    }

    fn call(
        &self,
        op: Request,
        input: Option<&File>,
        name: Option<&str>,
        port: u16,
    ) -> Result<i32> {
        let (mut value, mut diagnostic) = (0, 0);
        let verifying = matches!(op, Request::Verify);
        let name = name
            .map(CString::new)
            .transpose()
            .map_err(|_| "unsafe_path")?;
        // SAFETY: XPC connections support concurrent requests. The buffers and
        // descriptor stay alive until the bridge receives a reply or times out.
        let rc = unsafe {
            pico_core_service_request(
                self.handle,
                op as i32,
                input.map_or(-1, AsRawFd::as_raw_fd),
                name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
                port.into(),
                &mut value,
                &mut diagnostic,
            )
        };
        // Retain only a classified startup event. Runtime logs can contain
        // subscription secrets and must not evict startup diagnostics.
        if verifying || matches!(rc, 12 | 13) {
            if let Some(log) = self.startup.lock().take() {
                match if diagnostic != 0 { diagnostic } else { rc } {
                    12 => process::record(&log, "fatal"),
                    13 => process::record(&log, "port_conflict"),
                    15 => process::record(&log, "error"),
                    16 => process::record(&log, "warning"),
                    _ => {}
                }
            }
        }
        result(rc)?;
        Ok(value)
    }

    fn upload(&self, op: Request, name: &str, bytes: &[u8]) -> Result<i32> {
        let mut file = tempfile::tempfile().map_err(|_| "storage")?;
        file.write_all(bytes).map_err(|_| "storage")?;
        self.call(op, Some(&file), Some(name), 0)
    }

    pub fn verify(&self, pid: u32, port: u16) -> bool {
        self.call(Request::Verify, None, None, port) == Ok(pid as i32)
    }

    pub async fn connect(self: &Arc<Self>) -> Result<tokio::net::UnixStream> {
        let this = self.clone();
        let fd = tokio::task::spawn_blocking(move || {
            let fd = this.call(Request::Connect, None, None, 0)?;
            // SAFETY: the bridge returns a new CLOEXEC descriptor only on success.
            Ok::<_, String>(unsafe { OwnedFd::from_raw_fd(fd) })
        })
        .await
        .map_err(|_| "ipc_unavailable")??;
        tokio::net::UnixStream::from_std(fd.into()).map_err(|_| "ipc_unavailable".into())
    }

    pub async fn network(self: &Arc<Self>, device: Option<String>) -> Result<i32> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.call(Request::Network, None, device.as_deref(), 0))
            .await
            .map_err(|_| "network")?
    }

    pub async fn launch(
        root: &Path,
        v: &Version,
        bytes: &[u8],
        tun: Option<tun::Config>,
        log: process::Diagnostics,
    ) -> Result<(Arc<Self>, u32)> {
        let (home, version, bytes) = (root.join("mihomo"), v.clone(), bytes.to_vec());
        tokio::task::spawn_blocking(move || {
            let session = Arc::new(Self::open(log)?);
            let payload = session.stage(&home, &version, &bytes, tun.as_ref())?;
            let pid = session.upload(Request::Start, &version.id, payload.as_bytes())?;
            if pid <= 1 {
                return Err("launch".into());
            }
            Ok((session, pid as u32))
        })
        .await
        .map_err(|_| "launch")?
    }

    fn stage(
        &self,
        home: &Path,
        v: &Version,
        bytes: &[u8],
        tun: Option<&tun::Config>,
    ) -> Result<String> {
        let mut doc = profile::service_config(v, bytes)?;
        // Geo databases may be large. Avoid duplicating unchanged files in
        // the user temp directory and the service on every TUN switch.
        for &file in geo::FILES {
            let path = home.join(file);
            if path.exists() {
                let data = geo::file_bytes(&path)?;
                let hash = digest::digest(&data);
                let mut uploaded = self.geo_digests.lock();
                if uploaded.get(file) == Some(&hash) {
                    continue;
                }
                uploaded.remove(file);
                self.upload(Request::Stage, file, &data)?;
                uploaded.insert(file, hash);
            }
        }
        for cache in &v.caches {
            let provider = &doc[cache.kind.as_str()][cache.name.as_str()];
            if provider["type"] != "http" {
                continue;
            }
            let data = checked_bytes(
                &home.join("providers").join(&v.id).join(&cache.key),
                &cache.hash,
            )?;
            profile::validate_provider_bytes(&doc, cache, &data)?;
            self.upload(Request::Stage, &cache.hash, &data)?;
            let item = doc[cache.kind.as_str()][cache.name.as_str()]
                .as_mapping_mut()
                .ok_or("provider")?;
            item.remove("url");
            item.remove("interval");
            item.insert("type".into(), "file".into());
            item.insert("path".into(), cache.hash.clone().into());
        }
        for kind in ["proxy-providers", "rule-providers"] {
            if let Some(providers) = doc[kind].as_mapping() {
                if providers.values().any(|p| p["type"] == "http") {
                    return Err("provider".into());
                }
            }
        }
        if let Some(config) = tun {
            config.apply(&mut doc);
        }
        serde_json::to_string(&doc).map_err(|_| "yaml".into())
    }

    pub async fn reload(
        self: &Arc<Self>,
        endpoint: &Endpoint,
        root: &Path,
        v: &Version,
        bytes: &[u8],
        tun: Option<tun::Config>,
    ) -> Result<()> {
        let this = self.clone();
        let (home, version, bytes) = (root.join("mihomo"), v.clone(), bytes.to_vec());
        let payload =
            tokio::task::spawn_blocking(move || this.stage(&home, &version, &bytes, tun.as_ref()))
                .await
                .map_err(|_| "storage")??;
        endpoint.client.reload_payload(payload).await?;
        let this = self.clone();
        let mut manifest = v.id.clone();
        for c in &v.caches {
            if !c.hash.is_empty() {
                manifest.push(',');
                manifest.push_str(&c.hash);
            }
        }
        tokio::task::spawn_blocking(move || this.call(Request::Commit, None, Some(&manifest), 0))
            .await
            .map_err(|_| "reload_unknown")?
            .map_err(|_| "reload_unknown")?;
        Ok(())
    }

    pub async fn supervise(
        self: Arc<Self>,
        pid: u32,
        mut stop: tokio::sync::oneshot::Receiver<()>,
    ) -> Result<bool> {
        loop {
            tokio::select! {
                _ = &mut stop => {
                    tokio::task::spawn_blocking(move || self.call(Request::Stop, None, None, 0))
                        .await.map_err(|_| "cleanup")??;
                    return Ok(false);
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    let this = self.clone();
                    let status = tokio::task::spawn_blocking(move || this.call(Request::Status, None, None, 0)).await;
                    if !matches!(status, Ok(Ok(p)) if p == pid as i32) {
                        let _ = tokio::task::spawn_blocking(move || self.call(Request::Stop, None, None, 0)).await;
                        return Ok(true);
                    }
                }
            }
        }
    }
}
