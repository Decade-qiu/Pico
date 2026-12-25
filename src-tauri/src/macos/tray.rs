use crate::macos::window::show_or_create_main_window;
use crate::state::{AppState, TrayHandles};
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

pub fn setup_native_tray(app: &AppHandle, state: Arc<AppState>) -> Result<(), String> {
    let is_en = state.settings.read().language == "en";
    let status_item = MenuItem::with_id(
        app,
        "status",
        if is_en {
            "● Waiting for Mihomo..."
        } else {
            "● 等待连接 Mihomo..."
        },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let proxy_item = MenuItem::with_id(
        app,
        "today_proxy",
        if is_en {
            "Today Proxy: 0 B"
        } else {
            "今日代理: 0 B"
        },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let direct_item = MenuItem::with_id(
        app,
        "today_direct",
        if is_en {
            "Today Direct: 0 B"
        } else {
            "今日直连: 0 B"
        },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let top_apps_item = MenuItem::with_id(
        app,
        "top_apps",
        if is_en {
            "Live Top: Idle"
        } else {
            "实时排行: 空闲"
        },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let sep1 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let open_item = MenuItem::with_id(
        app,
        "open_main",
        if is_en {
            "Open Pico Dashboard"
        } else {
            "打开 Pico 分析面板"
        },
        true,
        Some("CmdOrCtrl+O"),
    )
    .map_err(|e| e.to_string())?;
    let proxies_item = MenuItem::with_id(
        app,
        "open_proxies",
        if is_en {
            "Proxies & Subscriptions"
        } else {
            "节点与订阅"
        },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let pause_item = MenuItem::with_id(
        app,
        "toggle_pause",
        if is_en {
            "Pause Collection"
        } else {
            "暂停流量采集"
        },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let sep2 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let restart_item = MenuItem::with_id(
        app,
        "restart_pico",
        if is_en { "Restart Pico" } else { "重启 Pico" },
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let quit_item = MenuItem::with_id(
        app,
        "quit_pico",
        if is_en { "Quit Pico" } else { "退出 Pico" },
        true,
        Some("CmdOrCtrl+Q"),
    )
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
        let _ = tokio::time::timeout(Duration::from_secs(1), flush_done_rx.wait_for(|&done| done))
            .await;
        if restart {
            app.request_restart();
        } else {
            app.exit(0);
        }
    });
}

pub fn refresh_tray_presentation(app: &AppHandle, state: &Arc<AppState>) {
    let (tick, top_apps) = {
        let rt = state.runtime.read();
        (rt.latest_tick.clone(), rt.top_live_apps.clone())
    };
    let current_mode = display_mode_label(&state.backend_mode.read());
    let is_paused = state.paused.load(Ordering::Relaxed);
    let (show_speed, is_en) = {
        let cfg = state.settings.read();
        (cfg.show_tray_speed, cfg.language == "en")
    };

    if let Some(handles) = state.tray_handles.read().as_ref() {
        let status_text = if is_paused {
            if is_en {
                "⏸ Collection Paused".to_string()
            } else {
                "⏸ 流量采集已暂停".to_string()
            }
        } else if tick.connected {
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
        let _ = handles.status_item.set_text(status_text);

        let _ = handles.proxy_item.set_text(format!(
            "{}: ↓ {}  ↑ {}",
            if is_en { "Today Proxy" } else { "今日代理" },
            fmt_bytes_compact(tick.today_proxy_down),
            fmt_bytes_compact(tick.today_proxy_up)
        ));
        let _ = handles.direct_item.set_text(format!(
            "{}: ↓ {}  ↑ {}",
            if is_en {
                "Today Direct"
            } else {
                "今日直连"
            },
            fmt_bytes_compact(tick.today_direct_down),
            fmt_bytes_compact(tick.today_direct_up)
        ));

        let top_text = if top_apps.is_empty() {
            if is_en {
                "Live Top: Idle".to_string()
            } else {
                "实时消耗: 当前空闲".to_string()
            }
        } else {
            let parts: Vec<String> = top_apps
                .iter()
                .map(|(name, rate)| format!("{name} ({}/s)", fmt_bytes_compact(*rate)))
                .collect();
            format!(
                "{}: {}",
                if is_en { "Live Top" } else { "实时 Top" },
                parts.join(" · ")
            )
        };
        let _ = handles.top_apps_item.set_text(top_text);

        let _ = handles.open_item.set_text(if is_en {
            "Open Pico Dashboard"
        } else {
            "打开 Pico 分析面板"
        });
        let _ = handles.proxies_item.set_text(if is_en {
            "Proxies & Subscriptions"
        } else {
            "节点与订阅"
        });
        let _ = handles.pause_item.set_text(if is_paused {
            if is_en {
                "Resume Collection"
            } else {
                "恢复流量采集"
            }
        } else if is_en {
            "Pause Collection"
        } else {
            "暂停流量采集"
        });
        let _ = handles
            .restart_item
            .set_text(if is_en { "Restart Pico" } else { "重启 Pico" });
        let _ = handles
            .quit_item
            .set_text(if is_en { "Quit Pico" } else { "退出 Pico" });
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if show_speed && tick.connected && !is_paused {
            // Fixed-width formatting to minimize macOS status bar jitter & WindowServer redraws
            let title = if tick.down_rate + tick.up_rate < 1024 {
                " 0 KB/s".to_string()
            } else {
                format!(" ↓{}/s", fmt_bytes_compact(tick.down_rate))
            };
            let _ = tray.set_title(Some(&title));
        } else {
            let _ = tray.set_title(Some(""));
        }
    }
}
