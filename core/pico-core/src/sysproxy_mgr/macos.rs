#![cfg(target_os = "macos")]

use super::backend::{
    BoxFuture, OsNetworkState, ProtocolProxy, ProxyStep, ServiceProxySnapshot, SysProxyBackend,
    REAL_OS_WRITE_COUNT,
};
use super::{is_isolated_runtime, SysProxyOsEvent};
use std::ffi::CStr;
use std::os::raw::c_char;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::mpsc;

const NETWORKSETUP_BIN: &str = "/usr/sbin/networksetup";
const CMD_TIMEOUT: Duration = Duration::from_secs(5);

extern "C" {
    fn pico_sysproxy_list_services() -> *mut c_char;
    fn pico_sysproxy_start_observer(callback: extern "C" fn(i32)) -> bool;
    fn pico_sysproxy_stop_observer();
}

static EVENT_TX: OnceLock<parking_lot::Mutex<Option<mpsc::UnboundedSender<SysProxyOsEvent>>>> =
    OnceLock::new();

extern "C" fn on_macos_os_event(reason: i32) {
    let event = match reason {
        1 => SysProxyOsEvent::SystemWake,
        _ => SysProxyOsEvent::NetworkOrProxyChanged,
    };
    if let Some(lock) = EVENT_TX.get() {
        if let Some(tx) = lock.lock().as_ref() {
            let _ = tx.send(event);
        }
    }
}

pub fn start_os_observer(tx: mpsc::UnboundedSender<SysProxyOsEvent>) -> bool {
    if is_isolated_runtime() {
        return false;
    }
    let slot = EVENT_TX.get_or_init(|| parking_lot::Mutex::new(None));
    *slot.lock() = Some(tx);
    // SAFETY: `on_macos_os_event` is an extern "C" function valid for the program lifetime.
    unsafe { pico_sysproxy_start_observer(on_macos_os_event) }
}

pub fn stop_os_observer() {
    if let Some(lock) = EVENT_TX.get() {
        lock.lock().take();
    }
    // SAFETY: tears down SCDynamicStore and NSWorkspace observers safely.
    unsafe {
        pico_sysproxy_stop_observer();
    }
}

fn read_services_sync() -> Result<OsNetworkState, String> {
    // SAFETY: pico_sysproxy_list_services allocates a NUL-terminated UTF-8 JSON C string via strdup.
    let ptr = unsafe { pico_sysproxy_list_services() };
    if ptr.is_null() {
        return Err("sysproxy_read_failed".into());
    }
    let json_result = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| "sysproxy_read_failed".to_string())
        .and_then(|s| {
            serde_json::from_str::<OsNetworkState>(s)
                .map_err(|_| "sysproxy_read_failed".to_string())
        });
    // SAFETY: `ptr` was allocated by `strdup` in macos_sc.m.
    unsafe {
        libc::free(ptr.cast());
    }
    json_result
}

async fn run_networksetup(args: &[String]) -> Result<(), String> {
    // Defense in depth: never execute networksetup in debug, test, or PICO_DATA_DIR runs.
    if is_isolated_runtime() {
        return Err("isolated_write_blocked".into());
    }
    REAL_OS_WRITE_COUNT.fetch_add(1, Ordering::SeqCst);
    let mut cmd = Command::new(NETWORKSETUP_BIN);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(CMD_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "sysproxy_write_timeout".to_string())?
        .map_err(|_| "sysproxy_write_failed".to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if !output.status.success() || combined.contains("** Error:") {
        if combined.contains("requires administrator")
            || combined.contains("must be root")
            || combined.contains("not authorized")
            || combined.contains("Authorization")
        {
            return Err("sysproxy_permission_denied".into());
        }
        if combined.contains("not a recognized network service") {
            return Err("service_missing".into());
        }
        return Err("sysproxy_write_failed".into());
    }
    Ok(())
}

async fn write_protocol(
    service_name: &str,
    set_flag: &str,
    state_flag: &str,
    proto: &ProtocolProxy,
) -> Result<(), String> {
    if proto.enabled {
        let args = vec![
            set_flag.to_string(),
            service_name.to_string(),
            proto.host.clone(),
            proto.port.to_string(),
        ];
        run_networksetup(&args).await
    } else if !proto.host.is_empty() || proto.port > 0 {
        let args = vec![
            set_flag.to_string(),
            service_name.to_string(),
            proto.host.clone(),
            proto.port.to_string(),
        ];
        run_networksetup(&args).await?;
        let off = vec![
            state_flag.to_string(),
            service_name.to_string(),
            "off".to_string(),
        ];
        run_networksetup(&off).await
    } else {
        let off = vec![
            state_flag.to_string(),
            service_name.to_string(),
            "off".to_string(),
        ];
        run_networksetup(&off).await
    }
}

pub struct MacOsBackend;

impl SysProxyBackend for MacOsBackend {
    fn supported(&self) -> bool {
        true
    }

    fn simulated(&self) -> bool {
        false
    }

    fn read_state(&self) -> BoxFuture<'_, Result<OsNetworkState, String>> {
        Box::pin(async {
            tokio::task::spawn_blocking(read_services_sync)
                .await
                .map_err(|_| "sysproxy_read_failed".to_string())?
        })
    }

    fn write_step<'a>(
        &'a self,
        _service_id: &'a str,
        service_name: &'a str,
        step: ProxyStep,
        target: &'a ServiceProxySnapshot,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if service_name.trim().is_empty() {
                return Err("service_missing".into());
            }
            match step {
                ProxyStep::Http => {
                    write_protocol(
                        service_name,
                        "-setwebproxy",
                        "-setwebproxystate",
                        &target.http,
                    )
                    .await
                }
                ProxyStep::Https => {
                    write_protocol(
                        service_name,
                        "-setsecurewebproxy",
                        "-setsecurewebproxystate",
                        &target.https,
                    )
                    .await
                }
                ProxyStep::Socks => {
                    write_protocol(
                        service_name,
                        "-setsocksfirewallproxy",
                        "-setsocksfirewallproxystate",
                        &target.socks,
                    )
                    .await
                }
                ProxyStep::Pac => {
                    if target.pac.enabled {
                        let url = target.pac.url.trim();
                        if url.is_empty() || url.starts_with('-') {
                            return Err("unreadable_pac".into());
                        }
                        let args = vec![
                            "-setautoproxyurl".to_string(),
                            service_name.to_string(),
                            url.to_string(),
                        ];
                        run_networksetup(&args).await
                    } else {
                        let args = vec![
                            "-setautoproxystate".to_string(),
                            service_name.to_string(),
                            "off".to_string(),
                        ];
                        run_networksetup(&args).await
                    }
                }
                ProxyStep::AutoDiscovery => {
                    let args = vec![
                        "-setproxyautodiscovery".to_string(),
                        service_name.to_string(),
                        if target.auto_discovery { "on" } else { "off" }.to_string(),
                    ];
                    run_networksetup(&args).await
                }
                ProxyStep::Bypass => {
                    let mut args = vec![
                        "-setproxybypassdomains".to_string(),
                        service_name.to_string(),
                    ];
                    if target.bypass.is_empty() {
                        args.push("Empty".to_string());
                    } else {
                        args.extend(target.bypass.iter().cloned());
                    }
                    run_networksetup(&args).await
                }
            }
        })
    }
}
