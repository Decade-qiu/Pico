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
    proc_scratch: Vec<Proc>,
    users: HashMap<u32, String>,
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
    fn pico_processes(out: *mut Proc, cap: i32, include_info: bool) -> i32;
    fn pico_application_names() -> *mut c_char;
    fn pico_user_name(uid: u32, out: *mut c_char, size: i32) -> bool;
    fn pico_events(enable: bool);
    fn pico_levels(p: *mut i32, t: *mut i32);
    fn pico_observe(window: *mut c_void, callback: extern "C" fn(i32));
    fn pico_wake(callback: extern "C" fn(i32));
    fn free(p: *mut c_void);
}

// All non-null results are strdup'd UTF-8, released before returning to Rust.
unsafe fn decode<T: serde::de::DeserializeOwned>(ptr: *mut c_char) -> Result<T, &'static str> {
    if ptr.is_null() {
        return Err("error");
    }
    let result = serde_json::from_slice(CStr::from_ptr(ptr).to_bytes()).map_err(|_| "error");
    free(ptr.cast());
    result
}
pub fn interfaces() -> Result<Vec<Counter>, &'static str> {
    unsafe { decode(pico_interfaces()) }
}
#[cfg(not(feature = "hardware-sensors"))]
pub fn sensors(_: u32, _: u64) -> Sample {
    Err("unsupported")
}
#[cfg(feature = "hardware-sensors")]
pub fn sensors(mask: u32, generation: u64) -> Sample {
    let v: Value = unsafe { decode(pico_sensors(mask, generation))? };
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
    pub fn sample_processes(&mut self, private: bool) -> Result<ProcessSnapshot, &'static str> {
        unsafe {
            let count = pico_processes(std::ptr::null_mut(), 0, !private);
            if !(1..=200000).contains(&count) {
                return Err("denied");
            }
            let target = count as usize + 256;
            let mut rows = std::mem::take(&mut self.os.proc_scratch);
            if rows.len() < target {
                rows.resize(target, Proc::default());
            } else if rows.capacity() > target * 2 && rows.capacity() > 2048 {
                rows = vec![Proc::default(); target];
            }
            let n = pico_processes(rows.as_mut_ptr(), rows.len() as i32, !private);
            let slice = &rows[..(n.max(0) as usize).min(rows.len())];
            let now = Instant::now();
            let app_names: rustc_hash::FxHashMap<u64, String> = if private {
                Default::default()
            } else {
                decode::<HashMap<String, String>>(pico_application_names())
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|(k, v)| Some((k.parse::<u64>().ok()?, v)))
                    .collect()
            };
            let users = &mut self.os.users;
            let result = self.processes.read(slice, now, private, |p| {
                let end = p.name.iter().position(|&b| b == 0).unwrap_or(p.name.len());
                let raw_name = String::from_utf8_lossy(&p.name[..end]);
                if p.has_info == 0 && raw_name.is_empty() && !app_names.contains_key(&p.pid) {
                    return None;
                }
                let user = (p.has_uid != 0).then(|| {
                    users
                        .entry(p.uid)
                        .or_insert_with(|| {
                            let mut user = [0; 256];
                            if pico_user_name(p.uid, user.as_mut_ptr(), 255) {
                                CStr::from_ptr(user.as_ptr()).to_string_lossy().into_owned()
                            } else {
                                p.uid.to_string()
                            }
                        })
                        .clone()
                });
                Some(ProcessInfo {
                    display_name: app_names.get(&p.pid).cloned(),
                    name: if raw_name.is_empty() {
                        format!("PID {}", p.pid)
                    } else {
                        raw_name.into_owned()
                    },
                    threads: (p.threads > 0).then_some(p.threads),
                    user,
                })
            });
            self.os.proc_scratch = rows;
            result
        }
    }

    pub fn sample(&mut self, src: Source, mode: u32, generation: u64) -> Sample {
        // The ABI accepts caller-owned buffers and checks their element counts before writing.
        unsafe {
            match src {
                Source::Cpu => {
                    let mut ticks = std::mem::take(&mut self.cpu.scratch);
                    if ticks.is_empty() {
                        ticks.resize(if mode != 0 { 1024 } else { 1 }, [0; 4]);
                    }
                    let n = pico_cpu(mode != 0, ticks.as_mut_ptr(), ticks.len() as u32);
                    if n == 0 && mode != 0 && ticks.len() < 1024 {
                        // Topology may have changed since the buffer was primed.
                        self.cpu.scratch = Vec::new();
                        return Err("error");
                    }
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
                Source::Processes => self
                    .sample_processes(mode != 0)
                    .map(|snap| snap.to_value(&ProcessQuery::default())),
                Source::Sensors | Source::Ssd | Source::BatteryTemp => sensors(mode, generation),
                Source::Battery => filled(decode(pico_battery())?),
                Source::Volume => volume(decode(pico_volume())?),
                Source::Io => {
                    let counters = decode(pico_io())?;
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
            let Some(win) = app.get_webview_window("main") else {
                return;
            };
            if event != 0 {
                crate::system_monitor::note_panel_foreground(app);
            }
            let _ = win.emit("pico://window-visible", event != 0);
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
