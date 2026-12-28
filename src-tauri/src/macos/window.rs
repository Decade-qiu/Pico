use crate::state::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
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

pub fn show_or_create_main_window(app: &AppHandle) -> Result<(), String> {
    if let Some(state) = app.try_state::<Arc<AppState>>() {
        state.trigger_flush_async();
    }

    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = app.show();
    }

    if let Some(existing) = app.get_webview_window("main") {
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
        crate::system_monitor::note_panel_foreground(app);
        let _ = existing.emit("pico://window-visible", true);
        return Ok(());
    }

    let settings = app.state::<Arc<AppState>>().settings.read().clone();
    #[cfg(target_os = "macos")]
    let traffic_layout = measured_traffic_light_layout();
    #[cfg(target_os = "macos")]
    let init_script = crate::appearance::boot_script(&settings, Some(traffic_layout.zoom_right_px));
    #[cfg(not(target_os = "macos"))]
    let init_script = crate::appearance::boot_script(&settings, None);

    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .disable_drag_drop_handler() // Let the webview handle menu metric reordering.
        .title("Pico")
        .inner_size(1060.0, 720.0)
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

    let window = builder.build().map_err(|e| e.to_string())?;
    crate::appearance::apply_to_window(&window, &settings);

    #[cfg(target_os = "macos")]
    {
        install_titlebar_guard(app, &window, traffic_layout);
        crate::system_monitor::platform::observe(&window);
    }
    crate::system_monitor::note_panel_foreground(app);

    // Hide on close instead of destroying WebView: eliminates the 1-2s blank flash on reopen,
    // emits `pico://window-visible` so the frontend immediately unsubscribes IPC streams
    // (0% WebKit CPU in background), and hides the Dock icon on macOS until reopened.
    let closed_by_user = Arc::new(AtomicBool::new(false));
    let closed_for_events = Arc::clone(&closed_by_user);
    let win_for_events = window.clone();
    window.on_window_event(move |event| {
        let state = win_for_events.state::<Arc<AppState>>();
        // Keep process enumeration briefly after a quick app switch. The grace
        // task is generation-counted so a later focus cancels the pending pause.
        if matches!(event, WindowEvent::Focused(false)) {
            crate::system_monitor::note_panel_background(win_for_events.app_handle(), false);
        }
        if matches!(event, WindowEvent::Focused(true)) {
            state.monitor.cancel_process_grace();
        }
        if matches!(event, WindowEvent::Destroyed) {
            state.monitor.cancel_process_grace();
            state.readers.set_visible(false);
            state.monitor.visibility(false);
        }
        #[cfg(not(target_os = "macos"))]
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::Focused(_)) {
            let visible = win_for_events.is_visible().unwrap_or(false)
                && !win_for_events.is_minimized().unwrap_or(true);
            if visible {
                // A blur with a still-visible window must not cancel its own grace timer.
                if state.monitor.visibility(true) {
                    crate::system_monitor::note_panel_foreground(win_for_events.app_handle());
                }
                let _ = win_for_events.emit("pico://window-visible", true);
            } else {
                let _ = win_for_events.emit("pico://window-visible", false);
                crate::system_monitor::note_panel_background(win_for_events.app_handle(), true);
            }
        }
        if let WindowEvent::CloseRequested { api, .. } = event {
            let explicit_quit = win_for_events
                .try_state::<Arc<AppState>>()
                .is_some_and(|s| s.explicit_quit.load(Ordering::SeqCst));
            if !explicit_quit {
                api.prevent_close();
                closed_for_events.store(true, Ordering::SeqCst);
                let _ = win_for_events.hide();
                let _ = win_for_events.emit("pico://window-visible", false);
                crate::system_monitor::note_panel_background(win_for_events.app_handle(), true);
                #[cfg(target_os = "macos")]
                let _ = win_for_events
                    .app_handle()
                    .set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
        }
    });

    // Fallback reveal in case frontend first-paint signal takes longer than expected
    let win_fallback = window.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(450)).await;
        if !closed_by_user.load(Ordering::SeqCst) && !win_fallback.is_visible().unwrap_or(true) {
            let _ = win_fallback.show();
            let _ = win_fallback.set_focus();
        }
    });

    Ok(())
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
}
