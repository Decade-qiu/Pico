use crate::state::AppState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

#[cfg(any(target_os = "macos", test))]
const TOPBAR_HEIGHT: f64 = 48.0;
#[cfg(any(target_os = "macos", test))]
const TRAFFIC_LIGHT_X: f64 = 17.0;
#[cfg(any(target_os = "macos", test))]
const TRAFFIC_LIGHT_CENTER_Y: f64 = TOPBAR_HEIGHT * 0.5;

#[cfg(any(target_os = "macos", test))]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct PicoTrafficLightMetrics {
    close_origin_y: f64,
    close_width: f64,
    close_height: f64,
    button_spacing: f64,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct TrafficLightLayout {
    x: f64,
    tao_y: f64,
    target_container_height: f64,
    button_y: f64,
    spacing: f64,
    zoom_right_px: f64,
}

#[cfg(any(target_os = "macos", test))]
fn compute_traffic_light_layout(m: PicoTrafficLightMetrics) -> TrafficLightLayout {
    let target_container_height = TRAFFIC_LIGHT_CENTER_Y + m.close_origin_y + m.close_height * 0.5;
    let tao_y = (target_container_height - m.close_height).max(0.0);
    let zoom_right_px = (TRAFFIC_LIGHT_X + 2.0 * m.button_spacing + m.close_width).ceil();
    TrafficLightLayout {
        x: TRAFFIC_LIGHT_X,
        tao_y,
        target_container_height,
        button_y: m.close_origin_y,
        spacing: m.button_spacing,
        zoom_right_px,
    }
}

#[cfg(target_os = "macos")]
extern "C" {
    fn pico_measure_traffic_lights() -> PicoTrafficLightMetrics;
    fn pico_install_titlebar_guard(
        ns_window: *mut std::ffi::c_void,
        x: f64,
        target_h: f64,
        button_y: f64,
        spacing: f64,
        callback: extern "C" fn(bool),
    );
    fn pico_reapply_traffic_lights(ns_window: *mut std::ffi::c_void);
    fn pico_prepare_webview_release(webview: *mut std::ffi::c_void);
    fn pico_finish_webview_release();
}

#[cfg(target_os = "macos")]
static TITLEBAR_APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
extern "C" fn on_fullscreen_change(fullscreen: bool) {
    if let Some(app) = TITLEBAR_APP.get() {
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.emit("pico://window-fullscreen", fullscreen);
        }
    }
}

#[cfg(target_os = "macos")]
fn measured_traffic_light_layout() -> TrafficLightLayout {
    use std::sync::OnceLock;
    static LAYOUT: OnceLock<TrafficLightLayout> = OnceLock::new();
    *LAYOUT.get_or_init(|| {
        let metrics = unsafe { pico_measure_traffic_lights() };
        compute_traffic_light_layout(metrics)
    })
}

#[cfg(target_os = "macos")]
pub fn reapply_traffic_lights(window: &tauri::WebviewWindow) {
    let win = window.clone();
    let _ = window.run_on_main_thread(move || {
        if let Ok(ptr) = win.ns_window() {
            unsafe { pico_reapply_traffic_lights(ptr) };
        }
    });
}

#[cfg(target_os = "macos")]
fn install_titlebar_guard(
    app: &AppHandle,
    window: &tauri::WebviewWindow,
    layout: TrafficLightLayout,
) {
    let _ = TITLEBAR_APP.set(app.clone());
    let win = window.clone();
    let _ = window.run_on_main_thread(move || {
        if let Ok(ptr) = win.ns_window() {
            unsafe {
                pico_install_titlebar_guard(
                    ptr,
                    layout.x,
                    layout.target_container_height,
                    layout.button_y,
                    layout.spacing,
                    on_fullscreen_change,
                );
            }
        }
    });
}

const RELEASE_AFTER: Duration = Duration::from_secs(180);
const STARTUP_WATCHDOG: Duration = Duration::from_secs(3);

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct WindowSession {
    generation: u64,
    revision: u64,
    controls: Option<serde_json::Value>,
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Absent,
    Loading,
    Open,
    Hidden,
    // destroy() posts an event. Reopen only after Tauri removes the old label.
    Releasing {
        reopen: bool,
    },
}

#[derive(Default)]
struct Lifecycle {
    phase: Phase,
    editor_revision: u64,
    editor_pending: bool,
    ticket: u64,
    timer: Option<tauri::async_runtime::JoinHandle<()>>,
    session: WindowSession,
    size: Option<tauri::LogicalSize<f64>>,
}

#[derive(Default)]
pub struct MainWindow(Mutex<Lifecycle>);

impl Lifecycle {
    fn cancel_timer(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }

    fn open(&mut self) -> Option<u64> {
        self.cancel_timer();
        match &mut self.phase {
            Phase::Releasing { reopen } => {
                *reopen = true;
                None
            }
            Phase::Loading => None,
            Phase::Open | Phase::Hidden => {
                self.phase = Phase::Open;
                Some(self.session.generation)
            }
            Phase::Absent => {
                self.session.generation += 1;
                self.session.revision = 0;
                self.phase = Phase::Loading;
                Some(self.session.generation)
            }
        }
    }

    fn ready(&mut self, generation: u64) -> bool {
        if self.session.generation != generation || self.phase != Phase::Loading {
            return false;
        }
        self.phase = Phase::Open;
        true
    }

    fn close(&mut self) -> u64 {
        self.cancel_timer();
        self.ticket += 1;
        self.phase = Phase::Hidden;
        self.ticket
    }

    fn release(&mut self, ticket: u64) -> bool {
        if self.phase != Phase::Hidden || self.ticket != ticket || self.editor_pending {
            return false;
        }
        self.phase = Phase::Releasing { reopen: false };
        true
    }

    fn destroyed(&mut self) -> bool {
        self.cancel_timer();
        self.editor_revision = 0;
        self.editor_pending = false;
        let reopen = self.phase == Phase::Releasing { reopen: true };
        self.phase = Phase::Absent;
        reopen
    }
}

const MAX_WINDOW_SESSION_BYTES: usize = 512 * 1024;

struct SessionSizeCounter {
    count: usize,
    limit: usize,
}

impl std::io::Write for SessionSizeCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.count = self.count.saturating_add(buf.len());
        if self.count > self.limit {
            return Err(std::io::Error::other("window session exceeds size limit"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn is_valid_window_controls(controls: Option<&serde_json::Value>) -> bool {
    let Some(c) = controls.filter(|v| v.is_object()) else {
        return false;
    };
    let mut counter = SessionSizeCounter {
        count: 0,
        limit: MAX_WINDOW_SESSION_BYTES,
    };
    serde_json::to_writer(&mut counter, c).is_ok()
}

impl MainWindow {
    pub fn editor_pending(&self) -> bool {
        self.0.lock().editor_pending
    }

    pub fn can_receive_navigation(&self) -> bool {
        matches!(self.0.lock().phase, Phase::Loading | Phase::Open)
    }

    pub fn is_loading(&self) -> bool {
        self.0.lock().phase == Phase::Loading
    }

    pub fn session(&self) -> WindowSession {
        self.0.lock().session.clone()
    }

    pub fn save(&self, session: WindowSession) -> Result<(), String> {
        // Validate structure and serialized byte size before taking the lifecycle mutex.
        let valid_controls = is_valid_window_controls(session.controls.as_ref());
        let mut lifecycle = self.0.lock();
        if session.generation != lifecycle.session.generation
            || session.revision <= lifecycle.session.revision
            || matches!(lifecycle.phase, Phase::Absent | Phase::Releasing { .. })
        {
            return Ok(());
        }
        if !valid_controls {
            return Err("invalid window session".into());
        }
        lifecycle.session = session;
        Ok(())
    }
}

// Only a revision and a boolean cross IPC, never a document or a secret.
#[tauri::command]
pub fn set_editor_pending(
    window: tauri::WebviewWindow,
    main: tauri::State<'_, MainWindow>,
    generation: u64,
    revision: u64,
    pending: bool,
) {
    if window.label() != "main" {
        return;
    }
    let mut lifecycle = main.inner().0.lock();
    if lifecycle.session.generation == generation && revision > lifecycle.editor_revision {
        lifecycle.editor_revision = revision;
        lifecycle.editor_pending = pending;
    }
}

fn reveal(app: &AppHandle, generation: u64) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if !app.state::<MainWindow>().0.lock().ready(generation) {
        return;
    }
    let _ = window.show();
    let _ = window.set_focus();
    // macOS can emit DidUnhide while a new window is still waiting for paint.
    // Reconcile after show so a stale "hidden" cannot suppress live streams.
    crate::system_monitor::note_panel_foreground(app);
    let _ = window.emit("pico://window-visible", true);
}

pub fn main_window_ready(app: AppHandle, generation: u64) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || reveal(&handle, generation));
}

fn schedule_release(app: AppHandle, ticket: u64) -> tauri::async_runtime::JoinHandle<()> {
    // Hold only the app handle. Never keep the WebView alive in a sleeping task.
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(RELEASE_AFTER).await;
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let state = handle.state::<Arc<AppState>>();
            if state.explicit_quit.load(Ordering::SeqCst) {
                return;
            }
            let Some(window) = handle.get_webview_window("main") else {
                return;
            };
            let main = handle.state::<MainWindow>();
            if window.is_visible().unwrap_or(true) || !main.0.lock().release(ticket) {
                return;
            }
            #[cfg(target_os = "macos")]
            let _ = window.with_webview(|view| unsafe {
                pico_prepare_webview_release(view.inner());
            });
            if let Err(err) = window.destroy() {
                main.0.lock().phase = Phase::Hidden;
                eprintln!("[pico] could not release hidden window: {err}");
            }
        });
    })
}

pub fn show_or_create_main_window(app: &AppHandle) -> Result<(), String> {
    let main = app.state::<MainWindow>();
    let Some(generation) = main.0.lock().open() else {
        return Ok(());
    };
    let state = app.state::<Arc<AppState>>();
    state.trigger_flush_async();

    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = app.show();
    }

    if let Some(existing) = app.get_webview_window("main") {
        crate::system_monitor::note_panel_foreground(app);
        let _ = existing.emit("pico://window-visible", true);
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        #[cfg(target_os = "macos")]
        {
            reapply_traffic_lights(&existing);
            let _ = existing.emit(
                "pico://window-fullscreen",
                existing.is_fullscreen().unwrap_or(false),
            );
        }
        return Ok(());
    }

    let settings = state.settings.read().clone();
    #[cfg(target_os = "macos")]
    let traffic_layout = measured_traffic_light_layout();
    #[cfg(target_os = "macos")]
    let init_script = crate::appearance::boot_script(&settings, Some(traffic_layout.zoom_right_px));
    #[cfg(not(target_os = "macos"))]
    let init_script = crate::appearance::boot_script(&settings, None);

    let size = main
        .0
        .lock()
        .size
        .unwrap_or(tauri::LogicalSize::new(1060.0, 720.0));
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .disable_drag_drop_handler() // Let the webview handle menu metric reordering.
        .title("Pico")
        .inner_size(size.width, size.height)
        .min_inner_size(880.0, 580.0)
        .visible(false)
        .initialization_script(init_script);

    #[cfg(target_os = "macos")]
    let builder = builder
        .transparent(true)
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(
            traffic_layout.x,
            traffic_layout.tao_y,
        ));

    let window = builder.build().map_err(|err| {
        main.0.lock().phase = Phase::Absent;
        err.to_string()
    })?;
    crate::appearance::apply_to_window(&window, &settings);
    #[cfg(target_os = "macos")]
    {
        install_titlebar_guard(app, &window, traffic_layout);
        crate::system_monitor::platform::observe(&window);
    }
    crate::system_monitor::note_panel_foreground(app);

    let handle = app.clone();
    window.on_window_event(move |event| {
        let state = handle.state::<Arc<AppState>>();
        let main = handle.state::<MainWindow>();
        if main.0.lock().session.generation != generation {
            return;
        }
        if matches!(event, WindowEvent::Destroyed) {
            #[cfg(target_os = "macos")]
            unsafe {
                pico_finish_webview_release();
            }
            detach_main_window(&state);
            if main.0.lock().destroyed() && !state.explicit_quit.load(Ordering::SeqCst) {
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let app = handle.clone();
                    let _ = handle.run_on_main_thread(move || {
                        let _ = show_or_create_main_window(&app);
                    });
                });
            }
            return;
        }
        if matches!(event, WindowEvent::Focused(false)) {
            crate::system_monitor::note_panel_background(&handle, false);
        }
        if matches!(event, WindowEvent::Focused(true)) {
            state.monitor.cancel_process_grace();
        }
        #[cfg(not(target_os = "macos"))]
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::Focused(_)) {
            let Some(win) = handle.get_webview_window("main") else {
                return;
            };
            let visible = win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(true);
            if visible {
                if state.monitor.visibility(true) {
                    crate::system_monitor::note_panel_foreground(&handle);
                }
                let _ = win.emit("pico://window-visible", true);
            } else {
                let _ = win.emit("pico://window-visible", false);
                crate::system_monitor::note_panel_background(&handle, true);
            }
        }
        if let WindowEvent::CloseRequested { api, .. } = event {
            state.logs.close();
            if state.exit_ready.load(Ordering::SeqCst) {
                return;
            }
            api.prevent_close();
            if state.explicit_quit.load(Ordering::SeqCst) {
                return;
            }
            let Some(win) = handle.get_webview_window("main") else {
                return;
            };
            // Capture windowed geometry before hiding can change the native frame.
            if matches!(win.is_fullscreen(), Ok(false)) && matches!(win.is_minimized(), Ok(false)) {
                if let (Ok(size), Ok(scale)) = (win.inner_size(), win.scale_factor()) {
                    if size.width > 0 && size.height > 0 {
                        main.0.lock().size = Some(size.to_logical(scale));
                    }
                }
            }
            {
                let mut lifecycle = main.0.lock();
                let ticket = lifecycle.close();
                lifecycle.timer = Some(schedule_release(handle.clone(), ticket));
            }
            let _ = win.emit("pico://window-visible", false);
            let _ = win.emit("pico://window-park", ());
            let _ = win.hide();
            crate::system_monitor::note_panel_background(&handle, true);
            #[cfg(target_os = "macos")]
            let _ = handle.set_activation_policy(tauri::ActivationPolicy::Accessory);
        }
    });

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_WATCHDOG).await;
        main_window_ready(handle, generation);
    });
    Ok(())
}

pub(crate) fn detach_main_window(state: &AppState) {
    state.logs.close();
    // A destroyed WebView may not run Solid cleanup. The next update tick
    // resumes deferred downloads after checking persisted file edits.
    state.editing_profile.write().take();
    state.monitor.cancel_process_grace();
    state.readers.set_visible(false);
    state.monitor.visibility(false);
    state.wave_subs.write().clear();
    state.conn_subs.write().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_light_layout_centers_buttons_across_macos_versions() {
        // macOS 26/27 Tahoe geometry: 14x14pt buttons at y=9 inside 32pt titlebar, spacing 23pt.
        let tahoe = PicoTrafficLightMetrics {
            close_origin_y: 9.0,
            close_width: 14.0,
            close_height: 14.0,
            button_spacing: 23.0,
        };
        let layout = compute_traffic_light_layout(tahoe);
        assert_eq!(layout.x, 17.0);
        assert_eq!(layout.button_y, tahoe.close_origin_y);
        assert_eq!(layout.spacing, tahoe.button_spacing);
        assert_eq!(layout.target_container_height, 40.0);
        assert_eq!(
            layout.tao_y + tahoe.close_height,
            layout.target_container_height
        );
        let center_y_from_top =
            layout.target_container_height - (tahoe.close_origin_y + tahoe.close_height * 0.5);
        assert_eq!(center_y_from_top, TOPBAR_HEIGHT * 0.5);
        assert_eq!(layout.zoom_right_px, 77.0);

        // macOS 14/15 Sequoia geometry: 12x16pt frame at y=6 inside 28pt titlebar, spacing 20pt.
        let sequoia = PicoTrafficLightMetrics {
            close_origin_y: 6.0,
            close_width: 12.0,
            close_height: 16.0,
            button_spacing: 20.0,
        };
        let layout_seq = compute_traffic_light_layout(sequoia);
        assert_eq!(layout_seq.button_y, sequoia.close_origin_y);
        assert_eq!(layout_seq.spacing, sequoia.button_spacing);
        assert_eq!(layout_seq.target_container_height, 38.0);
        assert_eq!(
            layout_seq.tao_y + sequoia.close_height,
            layout_seq.target_container_height
        );
        let seq_center_y = layout_seq.target_container_height
            - (sequoia.close_origin_y + sequoia.close_height * 0.5);
        assert_eq!(seq_center_y, TOPBAR_HEIGHT * 0.5);
        assert_eq!(layout_seq.zoom_right_px, 69.0);
    }

    #[test]
    fn only_the_last_uninterrupted_close_releases_the_window() {
        assert_eq!(RELEASE_AFTER, Duration::from_secs(180));
        let mut state = Lifecycle::default();
        let generation = state.open().unwrap();
        assert!(state.open().is_none());
        assert!(state.ready(generation));
        let old = state.close();
        assert!(!state.ready(generation));
        assert_eq!(state.open(), Some(generation));
        assert!(!state.release(old));
        let latest = state.close();
        assert!(!state.release(old));
        assert!(state.release(latest));
        assert!(!state.release(latest));
        assert!(!state.destroyed());
        let new = state.open().unwrap();
        assert!(!state.ready(generation));
        assert!(state.ready(new));
    }

    #[test]
    fn unsaved_editor_survives_window_park() {
        let mut state = Lifecycle::default();
        let generation = state.open().unwrap();
        assert!(state.ready(generation));
        state.editor_pending = true;
        let ticket = state.close();
        assert!(!state.release(ticket));
        assert_eq!(state.open(), Some(generation));
        state.editor_pending = false;
        let ticket = state.close();
        assert!(state.release(ticket));
    }

    #[test]
    fn reopening_during_asynchronous_destroy_is_deferred() {
        let main = MainWindow::default();
        let generation = main.0.lock().open().unwrap();
        assert!(main.0.lock().ready(generation));
        let ticket = main.0.lock().close();
        assert!(!main.is_loading());
        assert!(main.0.lock().release(ticket));
        assert!(main.0.lock().open().is_none());
        assert!(main.0.lock().open().is_none());
        assert!(!main.can_receive_navigation());
        assert!(main.0.lock().destroyed());
        assert!(!main.can_receive_navigation());
        let next = main.0.lock().open().unwrap();
        assert_ne!(next, generation);
        assert!(main.is_loading());
        assert!(main.can_receive_navigation());
        assert!(main.0.lock().ready(next));
        assert!(!main.is_loading());
        assert!(main.can_receive_navigation());
    }

    #[test]
    fn controls_survive_recreation_and_stale_messages_cannot_overwrite_them() {
        let main = MainWindow::default();
        let generation = main.0.lock().open().unwrap();
        let controls = serde_json::json!({"page":"connections","connections":{"protocol":"udp"}});
        let session = WindowSession {
            generation,
            revision: 2,
            controls: Some(controls.clone()),
        };
        main.save(session.clone()).unwrap();
        main.save(WindowSession {
            revision: 1,
            controls: Some(serde_json::json!({})),
            ..session.clone()
        })
        .unwrap();
        assert_eq!(main.session().controls, Some(controls.clone()));
        main.0.lock().destroyed();
        main.0.lock().open();
        main.save(WindowSession {
            revision: 3,
            controls: Some(serde_json::json!({})),
            ..session
        })
        .unwrap();
        let next = main.session();
        assert_eq!(next.controls, Some(controls));
        assert_eq!(next.revision, 0);
        assert_ne!(next.generation, generation);
    }

    #[test]
    fn save_validates_payload_limits_and_handles_concurrent_revisions() {
        let main = Arc::new(MainWindow::default());
        let generation = main.0.lock().open().unwrap();

        // Non-object and missing controls are rejected.
        assert!(main
            .save(WindowSession {
                generation,
                revision: 1,
                controls: None,
            })
            .is_err());
        assert!(main
            .save(WindowSession {
                generation,
                revision: 1,
                controls: Some(serde_json::json!(["not", "an", "object"])),
            })
            .is_err());

        // Oversized (> 512KB) controls are rejected without mutating stored session.
        let huge = "x".repeat(MAX_WINDOW_SESSION_BYTES + 16);
        assert!(main
            .save(WindowSession {
                generation,
                revision: 1,
                controls: Some(serde_json::json!({ "blob": huge })),
            })
            .is_err());
        assert_eq!(main.session().revision, 0);

        // Concurrent saves converge strictly on the highest revision.
        let handles: Vec<_> = (1u64..=16)
            .map(|rev| {
                let m = Arc::clone(&main);
                std::thread::spawn(move || {
                    m.save(WindowSession {
                        generation,
                        revision: rev,
                        controls: Some(serde_json::json!({ "rev": rev })),
                    })
                    .unwrap();
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let latest = main.session();
        assert_eq!(latest.revision, 16);
        assert_eq!(latest.controls, Some(serde_json::json!({ "rev": 16 })));
    }
}
