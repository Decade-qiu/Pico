use crate::macos::window::show_or_create_main_window;
use crate::state::{AppState, TrayHandles, TrayRenderCache};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

const TRAY_ID: &str = "pico-tray";

fn fmt_bytes_compact(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

fn display_mode_label(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "global" => "Global",
        "direct" => "Direct",
        _ => "Rule",
    }
}

fn compute_tray_title(
    show_speed: bool,
    connected: bool,
    is_paused: bool,
    down_rate: u64,
    up_rate: u64,
) -> String {
    if show_speed && connected && !is_paused {
        // Fixed-width formatting to minimize macOS status bar jitter & WindowServer redraws
        if down_rate >= 1024 {
            format!(" ↓{}/s", fmt_bytes_compact(down_rate))
        } else if up_rate >= 1024 {
            format!(" ↑{}/s", fmt_bytes_compact(up_rate))
        } else {
            " 0 KB/s".to_string()
        }
    } else {
        String::new()
    }
}

pub fn setup_native_tray(app: &AppHandle, state: Arc<AppState>) -> Result<(), String> {
    let is_en = state.settings.read().language == "en";
    let status_init = if is_en {
        "● Waiting for Mihomo..."
    } else {
        "● 等待连接 Mihomo..."
    };
    let proxy_init = if is_en {
        "Today Proxy: 0 B"
    } else {
        "今日代理: 0 B"
    };
    let direct_init = if is_en {
        "Today Direct: 0 B"
    } else {
        "今日直连: 0 B"
    };
    let top_apps_init = if is_en {
        "Live Top: Idle"
    } else {
        "实时排行: 空闲"
    };
    let open_init = if is_en {
        "Open Pico Dashboard"
    } else {
        "打开 Pico 分析面板"
    };
    let proxies_init = if is_en {
        "Proxies & Subscriptions"
    } else {
        "节点与订阅"
    };
    let pause_init = if is_en {
        "Pause Collection"
    } else {
        "暂停流量采集"
    };
    let restart_init = if is_en { "Restart Pico" } else { "重启 Pico" };
    let quit_init = if is_en { "Quit Pico" } else { "退出 Pico" };

    let status_item = MenuItem::with_id(app, "status", status_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let proxy_item = MenuItem::with_id(app, "today_proxy", proxy_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let direct_item = MenuItem::with_id(app, "today_direct", direct_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let top_apps_item = MenuItem::with_id(app, "top_apps", top_apps_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;

    let sep1 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let open_item = MenuItem::with_id(app, "open_main", open_init, true, Some("CmdOrCtrl+O"))
        .map_err(|e| e.to_string())?;
    let proxies_item = MenuItem::with_id(app, "open_proxies", proxies_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let pause_item = MenuItem::with_id(app, "toggle_pause", pause_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let sep2 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let restart_item = MenuItem::with_id(app, "restart_pico", restart_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let quit_item = MenuItem::with_id(app, "quit_pico", quit_init, true, Some("CmdOrCtrl+Q"))
        .map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        app,
        &[
            &status_item,
            &proxy_item,
            &direct_item,
            &top_apps_item,
            &sep1,
            &open_item,
            &proxies_item,
            &pause_item,
            &sep2,
            &restart_item,
            &quit_item,
        ],
    )
    .map_err(|e| e.to_string())?;

    *state.tray_handles.write() = Some(TrayHandles {
        status_item,
        proxy_item,
        direct_item,
        top_apps_item,
        open_item,
        proxies_item,
        pause_item,
        restart_item,
        quit_item,
        render_cache: Mutex::new(TrayRenderCache {
            status: status_init.to_string(),
            proxy: proxy_init.to_string(),
            direct: direct_init.to_string(),
            top_apps: top_apps_init.to_string(),
            open: open_init.to_string(),
            proxies: proxies_init.to_string(),
            pause: pause_init.to_string(),
            restart: restart_init.to_string(),
            quit: quit_init.to_string(),
            title: Some(String::new()),
        }),
    });

    #[cfg(target_os = "macos")]
    let icon = Image::from_bytes(include_bytes!("../../icons/tray-template@2x.png"))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let icon =
        Image::from_bytes(include_bytes!("../../icons/32x32.png")).map_err(|e| e.to_string())?;

    let state_for_menu = Arc::clone(&state);
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(icon)
        .tooltip("Pico — Clash / Mihomo 流量统计")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .show_menu_on_right_click(true)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = show_or_create_main_window(tray.app_handle());
            }
        })
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            "status" => {
                let connected = state_for_menu.runtime.read().latest_tick.connected;
                open_main_at_page(app_handle, if connected { "overview" } else { "settings" });
            }
            "today_proxy" | "today_direct" => {
                open_main_at_page(app_handle, "overview");
            }
            "top_apps" => {
                open_main_at_page(app_handle, "connections");
            }
            "open_proxies" => {
                open_main_at_page(app_handle, "proxies");
            }
            "open_main" => {
                let _ = show_or_create_main_window(app_handle);
            }
            "toggle_pause" => {
                state_for_menu.paused.fetch_xor(true, Ordering::SeqCst);
                refresh_tray_presentation(app_handle, &state_for_menu);
            }
            "restart_pico" => {
                trigger_graceful_exit_or_restart(app_handle, &state_for_menu, true);
            }
            "quit_pico" => {
                trigger_graceful_exit_or_restart(app_handle, &state_for_menu, false);
            }
            _ => {}
        })
        .build(app)
        .map_err(|e| e.to_string())?;

    Ok(())
}

fn open_main_at_page(app_handle: &AppHandle, page: &str) {
    if show_or_create_main_window(app_handle).is_ok() {
        if let Some(win) = app_handle.get_webview_window("main") {
            let _ = win.emit("pico://navigate", page);
        }
    }
}

fn trigger_graceful_exit_or_restart(app_handle: &AppHandle, state: &Arc<AppState>, restart: bool) {
    if state.explicit_quit.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = state.shutdown_tx.send(true);
    let mut flush_done_rx = state.flush_done_tx.subscribe();
    let app = app_handle.clone();
    tauri::async_runtime::spawn(async move {
        let _ = tokio::time::timeout(Duration::from_secs(2), flush_done_rx.wait_for(|&done| done))
            .await;
        if restart {
            app.request_restart();
        } else {
            app.exit(0);
        }
    });
}

/// Fast-path 1 Hz update used when live menu bar speed is enabled: skips all 9 NSMenuItem
/// checks and only calls `tray.set_title` when the formatted speed string actually changes.
pub fn refresh_tray_title_only(app: &AppHandle, state: &Arc<AppState>) {
    let show_speed = state.settings.read().show_tray_speed;
    let is_paused = state.paused.load(Ordering::Relaxed);
    let (connected, down_rate, up_rate) = {
        let rt = state.runtime.read();
        (
            rt.latest_tick.connected,
            rt.latest_tick.down_rate,
            rt.latest_tick.up_rate,
        )
    };
    let next_title = compute_tray_title(show_speed, connected, is_paused, down_rate, up_rate);

    let title_to_set = {
        let guard = state.tray_handles.read();
        let Some(handles) = guard.as_ref() else {
            return;
        };
        let mut cache = handles.render_cache.lock();
        if cache.title.as_deref() != Some(next_title.as_str()) {
            cache.title = Some(next_title.clone());
            Some(next_title)
        } else {
            None
        }
    };

    if let Some(title) = title_to_set {
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_title(Some(&title));
        }
    }
}

pub fn refresh_tray_presentation(app: &AppHandle, state: &Arc<AppState>) {
    let (
        connected,
        down_rate,
        up_rate,
        today_proxy_down,
        today_proxy_up,
        today_direct_down,
        today_direct_up,
        top_apps,
    ) = {
        let rt = state.runtime.read();
        (
            rt.latest_tick.connected,
            rt.latest_tick.down_rate,
            rt.latest_tick.up_rate,
            rt.latest_tick.today_proxy_down,
            rt.latest_tick.today_proxy_up,
            rt.latest_tick.today_direct_down,
            rt.latest_tick.today_direct_up,
            rt.top_live_apps.clone(),
        )
    };
    let current_mode = display_mode_label(&state.backend_mode.read());
    let is_paused = state.paused.load(Ordering::Relaxed);
    let (show_speed, is_en, privacy_mode) = {
        let cfg = state.settings.read();
        (cfg.show_tray_speed, cfg.language == "en", cfg.privacy_mode)
    };

    let status_text = if is_paused {
        if is_en {
            "⏸ Collection Paused".to_string()
        } else {
            "⏸ 流量采集已暂停".to_string()
        }
    } else if connected {
        if is_en {
            format!("● Connected ({current_mode})")
        } else {
            format!("● 已连接 Mihomo ({current_mode})")
        }
    } else if is_en {
        "○ Disconnected (Reconnecting...)".to_string()
    } else {
        "○ 未连接 Mihomo (自动重连中)".to_string()
    };

    let proxy_text = format!(
        "{}: ↓ {}  ↑ {}",
        if is_en { "Today Proxy" } else { "今日代理" },
        fmt_bytes_compact(today_proxy_down),
        fmt_bytes_compact(today_proxy_up)
    );
    let direct_text = format!(
        "{}: ↓ {}  ↑ {}",
        if is_en {
            "Today Direct"
        } else {
            "今日直连"
        },
        fmt_bytes_compact(today_direct_down),
        fmt_bytes_compact(today_direct_up)
    );

    let top_text = if top_apps.is_empty() {
        if is_en {
            "Live Top: Idle".to_string()
        } else {
            "实时消耗: 当前空闲".to_string()
        }
    } else {
        let parts: Vec<String> = top_apps
            .iter()
            .enumerate()
            .map(|(idx, (name, rate))| {
                let display = if privacy_mode {
                    if is_en {
                        format!("App {:02}", idx + 1)
                    } else {
                        format!("应用 {:02}", idx + 1)
                    }
                } else {
                    name.clone()
                };
                format!("{display} ({}/s)", fmt_bytes_compact(*rate))
            })
            .collect();
        format!(
            "{}: {}",
            if is_en { "Live Top" } else { "实时 Top" },
            parts.join(" · ")
        )
    };

    let open_text = if is_en {
        "Open Pico Dashboard"
    } else {
        "打开 Pico 分析面板"
    };
    let proxies_text = if is_en {
        "Proxies & Subscriptions"
    } else {
        "节点与订阅"
    };
    let pause_text = if is_paused {
        if is_en {
            "Resume Collection"
        } else {
            "恢复流量采集"
        }
    } else if is_en {
        "Pause Collection"
    } else {
        "暂停流量采集"
    };
    let restart_text = if is_en { "Restart Pico" } else { "重启 Pico" };
    let quit_text = if is_en { "Quit Pico" } else { "退出 Pico" };
    let next_title = compute_tray_title(show_speed, connected, is_paused, down_rate, up_rate);

    let title_to_set = if let Some(handles) = state.tray_handles.read().as_ref() {
        let mut pending_updates: Vec<(&tauri::menu::MenuItem<tauri::Wry>, String)> = Vec::new();
        let title_update = {
            let mut cache = handles.render_cache.lock();

            if cache.status != status_text {
                cache.status = status_text.clone();
                pending_updates.push((&handles.status_item, status_text));
            }
            if cache.proxy != proxy_text {
                cache.proxy = proxy_text.clone();
                pending_updates.push((&handles.proxy_item, proxy_text));
            }
            if cache.direct != direct_text {
                cache.direct = direct_text.clone();
                pending_updates.push((&handles.direct_item, direct_text));
            }
            if cache.top_apps != top_text {
                cache.top_apps = top_text.clone();
                pending_updates.push((&handles.top_apps_item, top_text));
            }
            if cache.open != open_text {
                cache.open.clear();
                cache.open.push_str(open_text);
                pending_updates.push((&handles.open_item, open_text.to_string()));
            }
            if cache.proxies != proxies_text {
                cache.proxies.clear();
                cache.proxies.push_str(proxies_text);
                pending_updates.push((&handles.proxies_item, proxies_text.to_string()));
            }
            if cache.pause != pause_text {
                cache.pause.clear();
                cache.pause.push_str(pause_text);
                pending_updates.push((&handles.pause_item, pause_text.to_string()));
            }
            if cache.restart != restart_text {
                cache.restart.clear();
                cache.restart.push_str(restart_text);
                pending_updates.push((&handles.restart_item, restart_text.to_string()));
            }
            if cache.quit != quit_text {
                cache.quit.clear();
                cache.quit.push_str(quit_text);
                pending_updates.push((&handles.quit_item, quit_text.to_string()));
            }

            if cache.title.as_deref() != Some(next_title.as_str()) {
                cache.title = Some(next_title.clone());
                Some(next_title)
            } else {
                None
            }
        };

        for (item, text) in pending_updates {
            let _ = item.set_text(text);
        }
        title_update
    } else {
        None
    };

    if let Some(title) = title_to_set {
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_title(Some(&title));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::compute_tray_title;

    #[test]
    fn tray_title_handles_pure_upload_and_idle_thresholds() {
        assert_eq!(compute_tray_title(true, true, false, 0, 0), " 0 KB/s");
        assert_eq!(compute_tray_title(true, true, false, 600, 600), " 0 KB/s");
        assert_eq!(
            compute_tray_title(true, true, false, 0, 2 * 1024 * 1024),
            " ↑2.0 MB/s"
        );
        assert_eq!(
            compute_tray_title(true, true, false, 200, 5 * 1024 * 1024),
            " ↑5.0 MB/s"
        );
        assert_eq!(
            compute_tray_title(true, true, false, 3 * 1024 * 1024, 5 * 1024 * 1024),
            " ↓3.0 MB/s"
        );
        assert_eq!(compute_tray_title(true, true, true, 5_000_000, 0), "");
        assert_eq!(compute_tray_title(false, true, false, 5_000_000, 0), "");
        assert_eq!(compute_tray_title(true, false, false, 5_000_000, 0), "");
    }
}
