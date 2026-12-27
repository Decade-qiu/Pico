use crate::state::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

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
        crate::system_monitor::note_panel_foreground(app);
        let _ = existing.emit("pico://window-visible", true);
        return Ok(());
    }

    let settings = app.state::<Arc<AppState>>().settings.read().clone();
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .disable_drag_drop_handler() // Let the webview handle menu metric reordering.
        .title("Pico")
        .inner_size(1060.0, 720.0)
        .min_inner_size(880.0, 580.0)
        .visible(false)
        .initialization_script(crate::appearance::boot_script(&settings));

    #[cfg(target_os = "macos")]
    let builder = builder
        .transparent(true)
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    let window = builder.build().map_err(|e| e.to_string())?;
    crate::appearance::apply_to_window(&window, &settings);

    #[cfg(target_os = "macos")]
    crate::system_monitor::platform::observe(&window);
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
