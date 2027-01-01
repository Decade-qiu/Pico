//! Trend sampling lives for the lifetime of Pico. Process enumeration requires
//! an explicit start in the current panel subscription, then a one-minute grace
//! period on blur. Hiding the window ends the subscription immediately.
//! No database, controller or traffic subscription is involved.
mod history;
#[cfg(target_os = "macos")]
#[path = "darwin.rs"]
pub mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "portable.rs"]
mod platform;
pub mod presentation;
mod samples;
pub mod settings;

use crate::state::AppState;
use parking_lot::Mutex;
pub use samples::ProcessQuery;
use samples::{ProcessSnapshot, Sample, Sampler};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, AppHandle, Manager};
use tokio::sync::{mpsc, Notify};

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct ProcessControl {
    pub revision: u64,
    pub active: bool,
}

#[derive(Clone)]
struct Panel {
    processes: ProcessControl,
    process_query: ProcessQuery,
    id: u64,
    channel: Channel<Value>,
}
#[derive(Default)]
struct View {
    visible: bool,
    sub: Option<Panel>,
    process_grace: u64,
    blurred: bool,
}
#[derive(Default)]
pub struct Monitor {
    view: Mutex<View>,
    pub changed: Notify,
    pub reset: AtomicU64,
    pub navigation: Mutex<Option<Value>>,
    pub next_nav: AtomicU64,
    pub summary: Mutex<String>,
    pub probes: tokio::sync::Mutex<Option<(u64, Instant, Value)>>,
}

pub const PROCESS_GRACE: Duration = Duration::from_secs(60);
impl Monitor {
    pub fn redetect(&self) {
        self.reset.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_one();
    }
    pub fn is_visible(&self) -> bool {
        self.view.lock().visible
    }
    pub fn visibility(&self, visible: bool) -> bool {
        let mut view = self.view.lock();
        let changed = view.visible != visible;
        view.visible = visible;
        let previous = if !visible { view.sub.take() } else { None };
        drop(view);
        if changed || previous.is_some() {
            self.changed.notify_one();
        }
        changed
    }
    pub fn subscribe(&self, id: u64, channel: Channel<Value>) -> Result<Value, String> {
        let mut view = self.view.lock();
        if !view.visible || view.sub.as_ref().is_some_and(|s| s.id > id) {
            return Err("hidden".into());
        }
        // Only one main webview exists. Supersede an unclean webview reload atomically.
        let previous = view.sub.replace(Panel {
            id,
            channel,
            processes: ProcessControl::default(),
            process_query: ProcessQuery::default(),
        });
        drop(view);
        drop(previous);
        self.changed.notify_one();
        Ok(json!({"subId":id,"epoch":id,"capabilities":capabilities()}))
    }
    fn notify_closed(panel: Panel) {
        let _ = panel
            .channel
            .send(json!({"epoch": panel.id, "closed": true}));
    }

    pub fn foreground(&self) -> bool {
        let mut view = self.view.lock();
        let revealed = !view.visible;
        view.process_grace = view.process_grace.wrapping_add(1);
        view.visible = true;
        view.blurred = false;
        self.changed.notify_one();
        revealed
    }

    pub fn hide_background(&self) {
        let previous = {
            let mut view = self.view.lock();
            view.process_grace = view.process_grace.wrapping_add(1);
            view.blurred = false;
            view.visible = false;
            view.sub.take()
        };
        if let Some(panel) = previous {
            Self::notify_closed(panel);
        }
        self.changed.notify_one();
    }

    pub fn has_subscription(&self, id: u64) -> bool {
        self.view.lock().sub.as_ref().is_some_and(|p| p.id == id)
    }

    pub fn set_processes(&self, id: u64, next: ProcessControl) -> Result<(), String> {
        let mut view = self.view.lock();
        let Some(panel) = view.sub.as_mut().filter(|p| p.id == id) else {
            return Err("stale".into());
        };
        // Ignore delayed toggle commands, including a Start delivered after Pause.
        if next.revision > panel.processes.revision {
            panel.processes = next;
            self.changed.notify_one();
        }
        Ok(())
    }

    pub fn set_process_query(&self, id: u64, next: ProcessQuery) -> Result<(), String> {
        let mut view = self.view.lock();
        let Some(panel) = view.sub.as_mut().filter(|p| p.id == id) else {
            return Err("stale".into());
        };
        if next.revision >= panel.process_query.revision && panel.process_query != next {
            panel.process_query = next;
            self.changed.notify_one();
        }
        Ok(())
    }

    #[cfg(all(test, target_os = "macos"))]
    pub fn pause_processes(&self) {
        let mut view = self.view.lock();
        if let Some(panel) = view.sub.as_mut().filter(|p| p.processes.active) {
            panel.processes.active = false;
            self.changed.notify_one();
        }
    }

    pub fn processes_active(&self) -> bool {
        self.view
            .lock()
            .sub
            .as_ref()
            .is_some_and(|panel| panel.processes.active)
    }

    pub fn arm_process_grace(&self) -> u64 {
        let mut view = self.view.lock();
        view.process_grace = view.process_grace.wrapping_add(1);
        view.blurred = true;
        self.changed.notify_one();
        view.process_grace
    }

    pub fn cancel_process_grace(&self) {
        let mut view = self.view.lock();
        view.blurred = false;
        self.changed.notify_one();
        view.process_grace = view.process_grace.wrapping_add(1);
    }

    pub fn process_grace_is(&self, token: u64) -> bool {
        self.view.lock().process_grace == token
    }

    pub fn expire_process_grace(&self, token: u64, hide: bool) -> bool {
        let (changed, closed) = {
            let mut view = self.view.lock();
            if view.process_grace != token {
                return false;
            }
            if hide {
                view.visible = false;
                let previous = view.sub.take();
                (previous.is_some(), previous)
            } else if let Some(panel) = view.sub.as_mut().filter(|p| p.processes.active) {
                panel.processes.active = false;
                (true, None)
            } else {
                (false, None)
            }
        };
        if let Some(panel) = closed {
            Self::notify_closed(panel);
        }
        if changed {
            self.changed.notify_one();
        }
        true
    }

    pub fn unsubscribe(&self, id: u64) {
        let mut view = self.view.lock();
        if view.sub.as_ref().is_some_and(|s| s.id == id) {
            let previous = view.sub.take();
            drop(view);
            drop(previous);
            self.changed.notify_one()
        }
    }
}
fn capabilities() -> Value {
    let periods: serde_json::Map<_, _> = SOURCES
        .iter()
        .map(|src| (src.key().to_owned(), json!(src.request(false).period)))
        .collect();
    json!({"platform":std::env::consts::OS,"graphics":cfg!(all(target_os="macos",feature="native-metrics")),
        "thermal":cfg!(target_os="macos"),"pressure":cfg!(target_os="macos"),
        "modules":periods})
}
pub fn probe(generation: u64) -> Value {
    let mut caps = capabilities();
    caps["interfaces"] = json!(platform::interfaces()
        .unwrap_or_default()
        .iter()
        .filter(|r| r.connected())
        .map(|r| &r.key)
        .collect::<Vec<_>>());
    let readings = platform::sensors(31, generation);
    caps["sensorState"] = json!(readings.as_ref().err().copied().unwrap_or("ok"));
    caps["sensors"] = json!(readings
        .ok()
        .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()))
        .unwrap_or_default());
    caps
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Cpu,
    Memory,
    Swap,
    Interfaces,
    Processes,
    Sensors,
    Ssd,
    BatteryTemp,
    Volume,
    Io,
    Battery,
}
const SOURCES: [Source; 11] = [
    Source::Cpu,
    Source::Memory,
    Source::Swap,
    Source::Interfaces,
    Source::Processes,
    Source::Sensors,
    Source::Ssd,
    Source::BatteryTemp,
    Source::Volume,
    Source::Io,
    Source::Battery,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Request {
    mode: u32,
    period: u64,
}
impl Source {
    fn temperature(preference: &str) -> Self {
        match preference {
            "ssd" => Self::Ssd,
            "battery" => Self::BatteryTemp,
            _ => Self::Sensors,
        }
    }
    fn background_request(self, cfg: &settings::MonitorSettings, visible: bool) -> Option<Request> {
        // Keep trend counters and the menu summary, but skip per-core and fan readings.
        match self {
            Self::Cpu | Self::Memory | Self::Interfaces => Some(Request {
                mode: 0,
                period: cfg.display_interval(),
            }),
            Self::Volume => Some(self.request(false)),
            src if (visible || cfg.has("temperature"))
                && src == Self::temperature(&cfg.temperature_source) =>
            {
                let mut req = src.request(false);
                if src == Self::Sensors {
                    req.mode = if cfg.temperature_source == "gpuMax" {
                        2
                    } else {
                        1
                    };
                }
                Some(req)
            }
            _ => None,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Swap => "swap",
            Self::Interfaces => "interfaces",
            Self::Processes => "processes",
            Self::Sensors => "sensors",
            Self::Ssd => "ssd",
            Self::BatteryTemp => "batteryTemp",
            Self::Volume => "volume",
            Self::Io => "io",
            Self::Battery => "battery",
        }
    }
    fn request(self, private: bool) -> Request {
        let (mode, period) = match self {
            Self::Cpu => (1, 1),
            Self::Memory | Self::Interfaces => (0, 1),
            Self::Swap | Self::Io => (0, 5),
            Self::Processes => (private as u32, 3),
            Self::Sensors => (1 | 2 | 16, 5),
            Self::Ssd => (4, 300),
            Self::BatteryTemp => (8, 30),
            Self::Volume => (0, 300),
            Self::Battery => (0, 30),
        };
        Request { mode, period }
    }
}
type Readings = BTreeMap<&'static str, Value>;
fn reading(sample: Sample, at: i64) -> Value {
    match sample {
        Ok(value) => {
            let mut row = json!({"state":"ok","sampledAtMs":at});
            row["value"] = value;
            row
        }
        Err(reason) => {
            json!({"state":if reason=="waiting"{"warming"}else{reason},"reason":reason,"sampledAtMs":at})
        }
    }
}
fn wall() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Default)]
struct Slot {
    request: Option<Request>,
    generation: u64,
    due: Option<Instant>,
    running: Option<Instant>,
    sampler: Option<Sampler>,
    last: Option<(Instant, i64)>,
    failures: u8,
}
enum SamplePayload {
    Value(Sample),
    Processes(Result<ProcessSnapshot, &'static str>),
}

enum FinishedSample {
    Value(Value),
    Processes(Result<ProcessSnapshot, &'static str>, i64),
}

struct Completion {
    idx: usize,
    generation: u64,
    result: SamplePayload,
    sampler: Sampler,
    at: i64,
}
impl Slot {
    fn configure(&mut self, next: Option<Request>, reset: bool, now: Instant) -> bool {
        if self.request == next && (!reset || next.is_none()) {
            return false;
        }
        self.request = next;
        self.generation += 1;
        self.sampler = None;
        self.last = None;
        self.failures = 0;
        self.due = next.map(|_| now);
        true
    }
    fn start(&mut self, idx: usize, now: Instant, reset: u64, tx: &mpsc::Sender<Completion>) {
        let Some(req) = self.request else { return };
        if self.running.is_some() || self.due.is_none_or(|d| now < d) {
            return;
        }
        let at = wall();
        let period = Duration::from_secs(req.period);
        if self.last.is_some_and(|(last, ms)| {
            let elapsed = now.duration_since(last);
            elapsed > period * 3 || (at - ms - elapsed.as_millis() as i64).abs() > 1500
        }) {
            self.sampler = None
        }
        // Rate sources need two readings. Prime them once at launch or after
        // a real clock gap instead of waiting a full process or disk interval.
        let warming = self.sampler.is_none()
            && matches!(
                SOURCES[idx],
                Source::Cpu | Source::Interfaces | Source::Processes | Source::Io
            );
        let mut sampler = self.sampler.take().unwrap_or_default();
        self.last = Some((now, at));
        self.running = Some(now);
        self.due = Some(
            now + if warming {
                Duration::from_millis(400)
            } else {
                period
            },
        );
        let generation = self.generation;
        let tx = tx.clone();
        tokio::task::spawn_blocking(move || {
            let result = if SOURCES[idx] == Source::Processes {
                SamplePayload::Processes(sampler.sample_processes(req.mode != 0))
            } else {
                SamplePayload::Value(sampler.sample(SOURCES[idx], req.mode, reset))
            };
            let _ = tx.blocking_send(Completion {
                idx,
                generation,
                result,
                sampler,
                at,
            });
        });
    }
    fn finish(&mut self, c: Completion, now: Instant) -> Option<FinishedSample> {
        let start = self.running.take()?;
        if self.generation != c.generation {
            return None;
        }
        let req = self.request?;
        let period = Duration::from_secs(req.period);
        let stale = now.duration_since(start) > period.max(Duration::from_secs(2));
        let err = match &c.result {
            _ if stale => Some("stale"),
            SamplePayload::Value(Err(reason)) | SamplePayload::Processes(Err(reason)) => {
                Some(*reason)
            }
            SamplePayload::Value(Ok(_)) | SamplePayload::Processes(Ok(_)) => None,
        };
        match err {
            Some("denied" | "unsupported") => self.due = None,
            Some("error" | "stale") => {
                self.failures = self.failures.saturating_add(1);
                self.due = Some(now + period * (1 << self.failures.min(4)));
            }
            _ => {
                self.failures = 0;
                self.sampler = Some(c.sampler);
                if self.due.is_some_and(|d| d <= now) {
                    self.due = Some(now + period)
                }
            }
        }
        Some(match c.result {
            SamplePayload::Value(sample) => {
                FinishedSample::Value(reading(if stale { Err("stale") } else { sample }, c.at))
            }
            SamplePayload::Processes(sample) => {
                FinishedSample::Processes(if stale { Err("stale") } else { sample }, c.at)
            }
        })
    }
}
fn fresh(values: &Readings, slots: &[Slot]) -> Readings {
    let mut out = Readings::new();
    let now = wall();
    for (src, slot) in SOURCES.iter().zip(slots) {
        if *src == Source::Processes {
            continue;
        }
        let Some(req) = slot.request else { continue };
        let value = values.get(src.key());
        let stale = slot
            .running
            .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
            || value.is_some_and(|v| {
                v["state"] == "ok"
                    && (now - v["sampledAtMs"].as_i64().unwrap_or_default()).abs()
                        > req.period as i64 * 3000
            });
        if stale {
            out.insert(src.key(), reading(Err("stale"), now));
        } else if let Some(v) = value {
            out.insert(src.key(), v.clone());
        }
    }
    out
}

pub fn spawn(app: AppHandle, state: Arc<AppState>) {
    #[cfg(target_os = "macos")]
    platform::install(&app, Arc::downgrade(&state));
    tauri::async_runtime::spawn(run(Some(app), state));
}

// Allow integration tests to exercise the real worker and IPC lifecycle without a status item.
async fn run(app: Option<AppHandle>, state: Arc<AppState>) {
    let monitor = &state.monitor;
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut slots = SOURCES.map(|_| Slot::default());
    let mut latest = Readings::new();
    let mut history = history::History::default();
    let mut process_run = None;
    let mut latest_processes: Option<(i64, Result<ProcessSnapshot, &'static str>)> = None;
    let mut process_sample_seq = 0u64;
    let mut sent_processes: Option<(u64, ProcessQuery)> = None;
    let mut first_frame = true;
    let (tx, mut rx) = mpsc::channel(SOURCES.len());
    let mut reset = 0;
    let mut publisher = None;
    let mut epoch = None;
    let mut seq = 0u64;
    let mut renderer = presentation::Renderer::default();
    platform::events(true);
    loop {
        let now = Instant::now();
        let (panel, visible, blurred) = {
            let view = monitor.view.lock();
            (view.sub.clone(), view.visible, view.blurred)
        };
        if *shutdown.borrow() {
            break;
        }
        let current = monitor.reset.load(Ordering::Relaxed);
        let invalidate = current != reset;
        reset = current;
        let (cfg, private, en) = {
            let s = state.settings.read();
            (s.monitor.clone(), s.privacy_mode, s.language == "en")
        };
        if epoch != panel.as_ref().map(|p| p.id) {
            epoch = panel.as_ref().map(|p| p.id);
            first_frame = true;
            publisher = epoch.map(|_| {
                // Changing from aggregate to per-core ticks also needs two samples.
                if slots[Source::Cpu as usize].request != Some(Source::Cpu.request(private))
                    || latest.get("cpu").is_none_or(|v| v["state"] == "warming")
                {
                    now + Duration::from_millis(500)
                } else {
                    now
                }
            });
        }
        let next_run = panel
            .as_ref()
            .filter(|p| p.processes.active)
            .map(|p| (p.id, p.processes.revision));
        let detailed = panel.is_some() && !blurred;
        for (idx, slot) in slots.iter_mut().enumerate() {
            let src = SOURCES[idx];
            // Hardware reprobes must not discard healthy counter baselines.
            // Slot::start detects true sleep or clock gaps independently.
            let retry = invalidate
                && (matches!(
                    src,
                    Source::Sensors
                        | Source::Ssd
                        | Source::BatteryTemp
                        | Source::Battery
                        | Source::Volume
                ) || slot.due.is_none()
                    || slot.failures > 0);
            if src == Source::Processes {
                // No sampler, timer, retained names or CPU baseline while paused.
                // A late blocking result from a previous run fails the generation check.
                let request = next_run.map(|_| src.request(private));
                if slot.configure(request, retry || process_run != next_run, now) {
                    latest_processes = None;
                    sent_processes = None;
                }
                process_run = next_run;
            } else {
                let request = if detailed {
                    Some(src.request(private))
                } else {
                    src.background_request(&cfg, visible && !blurred)
                };
                if slot.configure(request, retry, now) {
                    latest.remove(src.key());
                }
            }
            slot.start(idx, now, reset, &tx);
        }
        let processes_dirty = panel.as_ref().is_some_and(|p| {
            p.processes.active
                && latest_processes.is_some()
                && sent_processes.as_ref() != Some(&(process_sample_seq, p.process_query.clone()))
        });
        if processes_dirty && !blurred {
            publisher = Some(now);
        }
        if let Some(p) = panel.filter(|_| publisher.is_some_and(|d| d <= now)) {
            publisher = Some(now + Duration::from_secs(if blurred { 3 } else { 1 }));
            let mut data = fresh(&latest, &slots);
            let mut included_processes = false;
            if processes_dirty {
                if let Some((at, result)) = latest_processes.as_ref() {
                    let rendered = match result {
                        Ok(snap) => reading(Ok(snap.to_value(&p.process_query)), *at),
                        Err(reason) => reading(Err(reason), *at),
                    };
                    data.insert("processes", rendered);
                    included_processes = true;
                }
            }
            let (pressure, thermal) = platform::levels();
            data.insert("pressure", reading(pressure, wall()));
            data.insert("thermal", reading(thermal, wall()));
            seq += 1;
            let mut frame =
                json!({"epoch":p.id,"tsMs":wall(),"seq":seq,"processControl":p.processes});
            frame["samples"] =
                Value::Object(data.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
            frame["history"] = history.take(first_frame);
            first_frame = false;
            let valid = monitor
                .view
                .lock()
                .sub
                .as_ref()
                .is_some_and(|s| s.id == p.id && s.processes == p.processes)
                && state.settings.read().privacy_mode == private;
            if !valid {
                first_frame = true;
            } else if p.channel.send(frame).is_err() {
                monitor.unsubscribe(p.id);
            } else if included_processes {
                sent_processes = Some((process_sample_seq, p.process_query.clone()));
            }
        }
        let tray_due = app.as_ref().and_then(|app| {
            renderer.refresh(app, &state, &cfg, en, now, || fresh(&latest, &slots))
        });
        let deadline = slots
            .iter()
            .filter(|s| s.running.is_none())
            .filter_map(|s| s.due)
            .chain(publisher)
            .chain(tray_due)
            .min();
        tokio::select! {
            _=shutdown.changed()=>break,
            _=monitor.changed.notified()=>{},
            Some(c)=rx.recv()=>{
                let idx=c.idx;
                if let Some(finished)=slots[idx].finish(c,Instant::now()){
                    match finished {
                        FinishedSample::Processes(result, at) => {
                            latest_processes = Some((at, result));
                            process_sample_seq = process_sample_seq.wrapping_add(1);
                        }
                        FinishedSample::Value(value) => {
                            let src = SOURCES[idx];
                            history.record(src, &value);
                            latest.insert(src.key(), value);
                        }
                    }
                }
            }
            _=async{
                match deadline{
                    Some(d)=>tokio::time::sleep_until(d.into()).await,
                    None=>std::future::pending::<()>().await
                }
            }=>{}
        }
    }
    platform::events(false);
}

pub fn note_panel_foreground(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    state.readers.set_visible(true);
    if state.monitor.foreground() {
        state.trigger_flush_async();
    }
}

pub fn note_panel_background(app: &AppHandle, hide_panel: bool) {
    let state = app.state::<Arc<AppState>>();
    if hide_panel {
        state.logs.detach(None);
        state.readers.set_visible(false);
        state.monitor.hide_background();
        return;
    }
    if !state.monitor.processes_active() {
        return;
    }
    let token = state.monitor.arm_process_grace();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(PROCESS_GRACE).await;
        let state = handle.state::<Arc<AppState>>();
        if !state.monitor.process_grace_is(token) {
            return;
        }
        let hidden = handle
            .get_webview_window("main")
            .map(|window| {
                !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(true)
            })
            .unwrap_or(true);
        state.monitor.expire_process_grace(token, hidden);
    });
}

#[cfg(test)]
mod tests;
