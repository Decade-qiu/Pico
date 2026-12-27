use super::{samples::*, Source};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CStr},
    sync::{OnceLock, Weak},
    time::Instant,
};
use tauri::{Emitter, Manager};

#[derive(Default)]
pub struct System {
    denied_swap: bool,
}

extern "C" {
    fn pico_cpu(detail: bool, out: *mut Ticks, cap: u32) -> i32;
    fn pico_topology(cores: u32) -> *mut c_char;
    fn pico_memory(out: *mut u64) -> bool;
    fn pico_swap(out: *mut u64) -> i32;
    fn pico_interfaces() -> *mut c_char;
    fn pico_io() -> *mut c_char;
    fn pico_volume() -> *mut c_char;
    fn pico_battery() -> *mut c_char;
    #[cfg(feature = "hardware-sensors")]
    fn pico_sensors(mask: u32, generation: u64) -> *mut c_char;
    fn pico_processes(out: *mut Proc, cap: i32) -> i32;
    fn pico_application_names() -> *mut c_char;
    fn pico_process_info(
        pid: i32,
        start: u64,
        out: *mut c_char,
        size: i32,
        uid: *mut u32,
        threads: *mut u32,
    ) -> bool;
    fn pico_user_name(uid: u32, out: *mut c_char, size: i32) -> bool;
    fn pico_events(enable: bool);
    fn pico_levels(p: *mut i32, t: *mut i32);
    fn pico_observe(window: *mut c_void, callback: extern "C" fn(i32));
    fn pico_wake(callback: extern "C" fn(i32));
    fn free(p: *mut c_void);
}

// All non-null results are strdup'd UTF-8, released before returning to Rust.
unsafe fn decode(ptr: *mut c_char) -> Sample {
    if ptr.is_null() {
        return Err("error");
    }
    let result = serde_json::from_slice(CStr::from_ptr(ptr).to_bytes()).map_err(|_| "error");
    free(ptr.cast());
    result
}
pub fn interfaces() -> Result<Vec<Counter>, &'static str> {
    serde_json::from_value(unsafe { decode(pico_interfaces())? }).map_err(|_| "error")
}
#[cfg(not(feature = "hardware-sensors"))]
pub fn sensors(_: u32, _: u64) -> Sample {
    Err("unsupported")
}
#[cfg(feature = "hardware-sensors")]
pub fn sensors(mask: u32, generation: u64) -> Sample {
    let v = unsafe { decode(pico_sensors(mask, generation))? };
    if v["denied"] == true {
        return Err("denied");
    }
    if v["retry"] == true {
        return Err("error");
    }
    filled(v)
}
fn filled(value: Value) -> Sample {
    if value.as_object().is_none_or(|o| o.is_empty()) {
        Err("unsupported")
    } else {
        Ok(value)
    }
}
pub fn events(active: bool) {
    unsafe { pico_events(active) }
}
pub fn levels() -> (Sample, Sample) {
    let (mut p, mut t) = (0, 0);
    unsafe { pico_levels(&mut p, &mut t) }
    (
        match p {
            1 => Ok(json!("normal")),
            2 => Ok(json!("warning")),
            4 => Ok(json!("critical")),
            _ => Err("waiting"),
        },
        ["nominal", "fair", "serious", "critical"]
            .get(t as usize)
            .map(|s| json!(s))
            .ok_or("error"),
    )
}

impl Sampler {
    pub fn sample(&mut self, src: Source, mode: u32, generation: u64) -> Sample {
        // The ABI accepts caller-owned buffers and checks their element counts before writing.
        unsafe {
            match src {
                Source::Cpu => {
                    let mut ticks = vec![[0; 4]; if mode != 0 { 1024 } else { 1 }];
                    let n = pico_cpu(mode != 0, ticks.as_mut_ptr(), ticks.len() as u32);
                    ticks.truncate(n as usize);
                    self.cpu.read(ticks, mode != 0, || {
                        if mode != 0 {
                            decode(pico_topology(n as u32)).unwrap_or_default()
                        } else {
                            Value::Null
                        }
                    })
                }
                Source::Memory => {
                    let mut raw = [0; 7];
                    for _ in 0..2 {
                        if pico_memory(raw.as_mut_ptr()) {
                            if let Ok(mem) = vm(raw) {
                                return Ok(mem);
                            }
                        }
                    }
                    Err("error")
                }
                Source::Swap => {
                    if self.os.denied_swap {
                        return Err("denied");
                    }
                    let mut bytes = 0;
                    match pico_swap(&mut bytes) {
                        1 => Ok(json!(bytes)),
                        -1 => {
                            self.os.denied_swap = true;
                            Err("denied")
                        }
                        _ => Err("error"),
                    }
                }
                Source::Interfaces => self.rates.read(interfaces()?, Instant::now()),
                Source::Processes => {
                    let count = pico_processes(std::ptr::null_mut(), 0);
                    if !(1..=200000).contains(&count) {
                        return Err("denied");
                    }
                    let mut rows = vec![Proc::default(); count as usize + 256];
                    let n = pico_processes(rows.as_mut_ptr(), rows.len() as i32);
                    rows.truncate(n as usize);
                    let now = Instant::now();
                    let private = mode != 0;
                    let names = if private {
                        Value::Null
                    } else {
                        decode(pico_application_names()).unwrap_or_default()
                    };
                    let mut users = HashMap::new();
                    self.processes.read(rows, now, private, |pid, start| {
                        let mut buf = [0; 256];
                        let (mut uid, mut threads) = (u32::MAX, 0);
                        if !pico_process_info(
                            pid as i32,
                            start,
                            buf.as_mut_ptr(),
                            255,
                            &mut uid,
                            &mut threads,
                        ) {
                            return None;
                        }
                        let name = CStr::from_ptr(buf.as_ptr()).to_string_lossy();
                        let user = (uid != u32::MAX).then(|| {
                            users
                                .entry(uid)
                                .or_insert_with(|| {
                                    let mut user = [0; 256];
                                    if pico_user_name(uid, user.as_mut_ptr(), 255) {
                                        CStr::from_ptr(user.as_ptr()).to_string_lossy().into_owned()
                                    } else {
                                        uid.to_string()
                                    }
                                })
                                .clone()
                        });
                        Some(ProcessInfo {
                            display_name: names[pid.to_string()].as_str().map(str::to_owned),
                            name: if name.is_empty() {
                                format!("PID {pid}")
                            } else {
                                name.into_owned()
                            },
                            threads: (threads > 0).then_some(threads),
                            user,
                        })
                    })
                }
                Source::Sensors | Source::Ssd | Source::BatteryTemp => sensors(mode, generation),
                Source::Battery => filled(decode(pico_battery())?),
                Source::Volume => volume(decode(pico_volume())?),
                Source::Io => {
                    let counters =
                        serde_json::from_value(decode(pico_io())?).map_err(|_| "error")?;
                    self.rates.read(counters, Instant::now())
                }
            }
        }
    }
}
static STATE: OnceLock<Weak<crate::state::AppState>> = OnceLock::new();
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
extern "C" fn change(event: i32) {
    let Some(state) = STATE.get().and_then(Weak::upgrade) else {
        return;
    };
    if event == 2 {
        state.monitor.redetect();
    } else {
        if let Some(app) = APP.get() {
            if event != 0 {
                crate::system_monitor::note_panel_foreground(app);
            }
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.emit("pico://window-visible", event != 0);
            }
            if event == 0 {
                crate::system_monitor::note_panel_background(app, true);
            }
        } else {
            state.monitor.visibility(event != 0);
        }
    }
}
pub fn install(app: &tauri::AppHandle, state: Weak<crate::state::AppState>) {
    let _ = STATE.set(state);
    let _ = APP.set(app.clone());
    unsafe { pico_wake(change) }
}
pub fn observe(window: &tauri::WebviewWindow) {
    if let Ok(ptr) = window.ns_window() {
        unsafe { pico_observe(ptr, change) }
    }
}
