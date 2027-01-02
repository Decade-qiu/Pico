use crate::macos::window::{show_or_create_main_window, MainWindow};
use crate::state::{AppState, TrayHandles, TrayRenderCache};
use crate::sysproxy_mgr::SysProxyDisplayState;
use crate::updater::{self, Error as UpdateError};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub(crate) const TRAY_ID: &str = "pico-tray";

pub(crate) fn fmt_bytes_compact(bytes: u64) -> String {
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
    if (val * 10.).round() >= 10240. && idx < UNITS.len() - 1 {
        val /= 1024.;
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

fn mode_item_labels(is_en: bool) -> (&'static str, &'static str, &'static str) {
    if is_en {
        ("Rule Mode", "Direct Mode", "Global Mode")
    } else {
        ("规则模式 (Rule)", "直连模式 (Direct)", "全局模式 (Global)")
    }
}

fn invalidate_tray_mode_cache(state: &AppState) {
    if let Some(handles) = state.tray_handles.read().as_ref() {
        handles.render_cache.lock().mode_checked = None;
    }
}

fn invalidate_tray_sysproxy_cache(state: &AppState) {
    if let Some(handles) = state.tray_handles.read().as_ref() {
        handles.render_cache.lock().sysproxy_checked = None;
    }
}

fn format_sysproxy_tray(
    sp: &crate::sysproxy_mgr::SysProxyStatus,
    is_en: bool,
    privacy_mode: bool,
) -> (String, bool, bool) {
    let sim_suffix = if sp.simulated {
        if is_en {
            " (Sim)"
        } else {
            "（模拟）"
        }
    } else {
        ""
    };
    match sp.state {
        SysProxyDisplayState::Unsupported => (
            if is_en {
                "System Proxy (Unavailable)".to_string()
            } else {
                "系统代理（当前平台未启用）".to_string()
            },
            false,
            false,
        ),
        SysProxyDisplayState::NeedsRepair => (
            if is_en {
                format!("System Proxy · Restore Required{sim_suffix}")
            } else {
                format!("系统代理 · 待恢复修复{sim_suffix}")
            },
            false,
            true,
        ),
        SysProxyDisplayState::ExternalModified => (
            if is_en {
                format!("System Proxy · Modified Externally{sim_suffix}")
            } else {
                format!("系统代理 · 已被外部修改{sim_suffix}")
            },
            false,
            true,
        ),
        SysProxyDisplayState::Active => {
            let label = match (privacy_mode, sp.active_port) {
                (false, Some(port)) => {
                    if is_en {
                        format!("System Proxy (127.0.0.1:{port}){sim_suffix}")
                    } else {
                        format!("系统代理 (127.0.0.1:{port}){sim_suffix}")
                    }
                }
                _ => {
                    if is_en {
                        format!("System Proxy{sim_suffix}")
                    } else {
                        format!("系统代理{sim_suffix}")
                    }
                }
            };
            (label, sp.os_matches_pico, true)
        }
        SysProxyDisplayState::Busy => (
            if is_en {
                format!("System Proxy · Updating…{sim_suffix}")
            } else {
                format!("系统代理 · 处理中…{sim_suffix}")
            },
            sp.os_matches_pico,
            false,
        ),
        SysProxyDisplayState::Off => (
            if is_en {
                format!("System Proxy{sim_suffix}")
            } else {
                format!("系统代理{sim_suffix}")
            },
            false,
            sp.can_enable,
        ),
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
    let system_init = if is_en {
        "Open System Resources"
    } else {
        "打开系统资源"
    };
    let system_item = MenuItem::with_id(app, "open_system", system_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let summary_item = MenuItem::with_id(app, "system_summary", "Pico", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let pause_init = if is_en {
        "Pause Mihomo Collection"
    } else {
        "暂停 Mihomo 采集"
    };
    let restart_init = if is_en { "Restart Pico" } else { "重启 Pico" };
    let quit_init = if is_en { "Quit Pico" } else { "退出 Pico" };
    let about_init = if is_en { "About Pico" } else { "关于 Pico" };

    let status_item = MenuItem::with_id(app, "status", status_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let proxy_item = MenuItem::with_id(app, "today_proxy", proxy_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let direct_item = MenuItem::with_id(app, "today_direct", direct_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let top_apps_item = MenuItem::with_id(app, "top_apps", top_apps_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;

    let (mode_rule_init, mode_direct_init, mode_global_init) = mode_item_labels(is_en);
    let init_mode = display_mode_label(&state.backend_mode.read());
    let sp_init = state.sysproxy.status();
    let (sysproxy_init_text, sysproxy_init_checked, sysproxy_init_enabled) =
        format_sysproxy_tray(&sp_init, is_en, state.settings.read().privacy_mode);
    let sep_mode = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let sysproxy_item = CheckMenuItem::with_id(
        app,
        "toggle_sysproxy",
        &sysproxy_init_text,
        sysproxy_init_enabled,
        sysproxy_init_checked,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let mode_rule_item = CheckMenuItem::with_id(
        app,
        "mode_rule",
        mode_rule_init,
        false,
        init_mode == "Rule",
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let mode_direct_item = CheckMenuItem::with_id(
        app,
        "mode_direct",
        mode_direct_init,
        false,
        init_mode == "Direct",
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let mode_global_item = CheckMenuItem::with_id(
        app,
        "mode_global",
        mode_global_init,
        false,
        init_mode == "Global",
        None::<&str>,
    )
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
    let sep3 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let about_item = MenuItem::with_id(app, "about_pico", about_init, true, None::<&str>)
        .map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        app,
        &[
            &status_item,
            &proxy_item,
            &direct_item,
            &top_apps_item,
            &summary_item,
            &sep_mode,
            &sysproxy_item,
            &mode_rule_item,
            &mode_direct_item,
            &mode_global_item,
            &sep1,
            &open_item,
            &proxies_item,
            &system_item,
            &pause_item,
            &sep2,
            &restart_item,
            &quit_item,
            &sep3,
            &about_item,
        ],
    )
    .map_err(|e| e.to_string())?;

    *state.tray_handles.write() = Some(TrayHandles {
        status_item,
        proxy_item,
        direct_item,
        top_apps_item,
        system_item,
        summary_item,
        mode_rule_item,
        mode_direct_item,
        mode_global_item,
        sysproxy_item,
        open_item,
        proxies_item,
        pause_item,
        restart_item,
        quit_item,
        about_item,
        render_cache: Mutex::new(TrayRenderCache {
            status: status_init.to_string(),
            proxy: proxy_init.to_string(),
            direct: direct_init.to_string(),
            top_apps: top_apps_init.to_string(),
            mode_rule: mode_rule_init.to_string(),
            mode_direct: mode_direct_init.to_string(),
            mode_global: mode_global_init.to_string(),
            mode_checked: Some(init_mode.to_string()),
            mode_enabled: Some(false),
            sysproxy_text: sysproxy_init_text,
            sysproxy_checked: Some(sysproxy_init_checked),
            sysproxy_enabled: Some(sysproxy_init_enabled),
            open: open_init.to_string(),
            proxies: proxies_init.to_string(),
            pause: pause_init.to_string(),
            restart: restart_init.to_string(),
            quit: quit_init.to_string(),
            about: about_init.to_string(),
            system: system_init.into(),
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
                position,
                rect,
                ..
            } = event
            {
                let app = tray.app_handle();
                let state = app.state::<Arc<AppState>>();
                let offset = position.x - rect.position.to_physical::<f64>(1.).x;
                match crate::system_monitor::presentation::click(app, &state, offset) {
                    Some("popover") => {}
                    Some("system") => open_main_at_page(app, "system"),
                    Some(metric) => navigate(app, "system", Some(metric)),
                    None => {
                        let _ = show_or_create_main_window(app);
                    }
                }
            }
        })
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            "status" => {
                let connected = state_for_menu.core.ready()
                    || state_for_menu.runtime.read().latest_tick.connected;
                open_main_at_page(app_handle, if connected { "overview" } else { "settings" });
            }
            "today_proxy" | "today_direct" => {
                open_main_at_page(app_handle, "overview");
            }
            "top_apps" => {
                open_main_at_page(app_handle, "connections");
            }
            "toggle_sysproxy" => {
                // macOS NSMenu toggles CheckMenuItem state on click before this handler runs;
                // always reconcile the checkmark from authoritative OS readback.
                invalidate_tray_sysproxy_cache(&state_for_menu);
                let sp = state_for_menu.sysproxy.status();
                match sp.state {
                    SysProxyDisplayState::ExternalModified | SysProxyDisplayState::NeedsRepair => {
                        refresh_tray_presentation(app_handle, &state_for_menu);
                        open_main_at_page(app_handle, "settings");
                    }
                    SysProxyDisplayState::Active => {
                        let app = app_handle.clone();
                        let state = Arc::clone(&state_for_menu);
                        let generation = state.core.generation();
                        tauri::async_runtime::spawn(async move {
                            if let Err(err) = state
                                .set_system_proxy_checked(generation, false, None)
                                .await
                            {
                                eprintln!("[pico] tray disable system proxy failed: {err}");
                                open_main_at_page(&app, "settings");
                            }
                            invalidate_tray_sysproxy_cache(&state);
                            refresh_tray_presentation(&app, &state);
                        });
                    }
                    SysProxyDisplayState::Off => {
                        let app = app_handle.clone();
                        let state = Arc::clone(&state_for_menu);
                        let generation = state.core.generation();
                        tauri::async_runtime::spawn(async move {
                            if let Err(err) =
                                state.set_system_proxy_checked(generation, true, None).await
                            {
                                eprintln!("[pico] tray enable system proxy failed: {err}");
                                open_main_at_page(&app, "settings");
                            }
                            invalidate_tray_sysproxy_cache(&state);
                            refresh_tray_presentation(&app, &state);
                        });
                    }
                    SysProxyDisplayState::Busy | SysProxyDisplayState::Unsupported => {
                        refresh_tray_presentation(app_handle, &state_for_menu);
                    }
                }
            }
            "mode_rule" | "mode_direct" | "mode_global" => {
                let target = match event.id().as_ref() {
                    "mode_direct" => "direct",
                    "mode_global" => "global",
                    _ => "rule",
                };
                // macOS NSMenu toggles CheckMenuItem state on click before this handler runs;
                // force-reconcile checkmarks from authoritative state on both hit and error.
                invalidate_tray_mode_cache(&state_for_menu);
                let current = display_mode_label(&state_for_menu.backend_mode.read());
                if current == display_mode_label(target) {
                    refresh_tray_presentation(app_handle, &state_for_menu);
                } else {
                    let app = app_handle.clone();
                    let state = Arc::clone(&state_for_menu);
                    let generation = state.core.generation();
                    tauri::async_runtime::spawn(async move {
                        if let Err(err) =
                            crate::ipc::commands::apply_proxy_mode(&app, &state, target, generation)
                                .await
                        {
                            eprintln!(
                                "[pico] tray routing mode switch to '{target}' failed: {err}"
                            );
                            invalidate_tray_mode_cache(&state);
                            refresh_tray_presentation(&app, &state);
                        }
                    });
                }
            }
            "open_proxies" => {
                open_main_at_page(app_handle, "proxies");
            }
            "open_system" | "system_summary" => open_main_at_page(app_handle, "system"),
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
            "about_pico" => {
                crate::macos::about::show_about_panel(app_handle);
            }
            _ => {}
        })
        .build(app)
        .map_err(|e| e.to_string())?;

    Ok(())
}

fn open_main_at_page(app_handle: &AppHandle, page: &str) {
    navigate(app_handle, page, None)
}
fn navigate(app: &AppHandle, page: &str, detail: Option<&str>) {
    let state = app.state::<Arc<AppState>>();
    let id = state.monitor.next_nav.fetch_add(1, Ordering::Relaxed) + 1;
    let target = if page == "settings" {
        serde_json::json!({"id":id,"page":page,"settingsTab":detail})
    } else {
        serde_json::json!({"id":id,"page":page,"metric":detail})
    };
    *state.monitor.navigation.lock() = Some(target.clone());
    // While destroy is queued the old label still exists. Leave the target
    // pending for the replacement WebView instead of waking the old listener.
    if show_or_create_main_window(app).is_ok() && app.state::<MainWindow>().can_receive_navigation()
    {
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.emit("pico://navigate", target);
        }
    }
}

pub fn trigger_graceful_exit_or_restart(
    app_handle: &AppHandle,
    state: &Arc<AppState>,
    restart: bool,
) {
    exit(
        app_handle,
        state,
        if restart { Exit::Restart } else { Exit::Quit },
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Exit {
    Quit,
    Restart,
    Update,
    #[cfg(unix)]
    Signal,
}

pub fn trigger_update_restart(app: &AppHandle, state: &Arc<AppState>) {
    exit(app, state, Exit::Update);
}

#[cfg(unix)]
pub fn trigger_signal_exit(app: &AppHandle, state: &Arc<AppState>) {
    exit(app, state, Exit::Signal);
}

fn exit(app_handle: &AppHandle, state: &Arc<AppState>, intent: Exit) {
    if state.explicit_quit.swap(true, Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    let mut flush_done_rx = state.flush_done_tx.subscribe();
    let app = app_handle.clone();
    tauri::async_runtime::spawn(async move {
        // 1. Wait for any in-flight config commit or port migration before tearing down.
        let _guard = state.mode_switch_lock.lock().await;
        // Only a voluntary quit or the explicit updater button can install.
        let voluntary = matches!(intent, Exit::Quit | Exit::Update);
        let installing = voluntary && updater::begin(&app);
        if intent == Exit::Update && !installing {
            state.explicit_quit.store(false, Ordering::SeqCst);
            return;
        }
        if installing && app.state::<MainWindow>().editor_pending() {
            updater::blocked(&app, UpdateError::Draft);
            state.explicit_quit.store(false, Ordering::SeqCst);
            open_main_at_page(&app, "profiles");
            let _ = app.emit_to("main", "pico://resolve-draft", ());
            return;
        }
        let cancel = || {
            if installing {
                updater::blocked(&app, UpdateError::Restore);
            }
            state.sysproxy.cancel_shutdown();
            state.explicit_quit.store(false, Ordering::SeqCst);
            refresh_tray_presentation(&app, &state);
            navigate(&app, "settings", Some("connection"));
        };
        // 2. Drain Guard and restore Pico-owned OS settings while Mihomo is still running.
        let restored = state.sysproxy.begin_shutdown_and_restore().await.is_ok();
        if (!restored && voluntary)
            || (installing
                && (state.sysproxy.has_pending_recovery()
                    || state.core.status().service.error.as_deref() == Some("cleanup")))
        {
            cancel();
            return;
        }
        #[cfg(target_os = "macos")]
        if state.release_tun_for_exit().await.is_err() && intent != Exit::Signal {
            cancel();
            return;
        }
        // 3. Flush SQLite. Never replace the app on an unconfirmed final flush.
        state.logs.close();
        state.shutdown_tx.send_replace(true);
        let flushed = state.core.status().statistics_offline
            || (matches!(
                tokio::time::timeout(
                    Duration::from_secs(if installing { 10 } else { 2 }),
                    flush_done_rx.wait_for(|&done| done)
                )
                .await,
                Ok(Ok(_))
            ) && !state.flush_failed.load(Ordering::Acquire));
        // 4. Stop and reap only our own child. After shutdown has committed,
        // a failed swap relaunches the intact app with a persisted diagnostic.
        let stopped = state.core.stop_checked().await;
        let failure = if !stopped {
            Some(UpdateError::Restore)
        } else if !flushed {
            Some(UpdateError::Flush)
        } else {
            None
        };
        let failed = updater::finish(&app, installing, failure).await.is_err();
        let restart = matches!(intent, Exit::Update | Exit::Restart) || failed;
        state.exit_ready.store(true, Ordering::SeqCst);
        // 5. Release the single-instance lock right before exiting or restarting.
        if let Some(lock) = app.try_state::<crate::core_manager::storage::InstanceLock>() {
            lock.release();
        }
        if restart {
            if cfg!(debug_assertions) {
                // Under `tauri dev`, exiting the parent terminates Vite (localhost:1420),
                // which would strand a respawned debug binary on a blank gray WebView.
                eprintln!("[pico] dev mode cannot respawn Vite on restart; exiting cleanly (re-run make dev-isolated)");
                app.exit(0);
            } else {
                app.request_restart();
            }
        } else {
            app.exit(0);
        }
    });
}

pub fn refresh_tray_presentation(_app: &AppHandle, state: &Arc<AppState>) {
    refresh_tray_state(state);
}

pub fn refresh_tray_state(state: &Arc<AppState>) {
    let (connected, today_proxy_down, today_proxy_up, today_direct_down, today_direct_up, top_apps) = {
        let rt = state.runtime.read();
        (
            rt.latest_tick.connected,
            rt.latest_tick.today_proxy_down,
            rt.latest_tick.today_proxy_up,
            rt.latest_tick.today_direct_down,
            rt.latest_tick.today_direct_up,
            rt.top_live_apps.clone(),
        )
    };
    let current_mode = display_mode_label(&state.backend_mode.read());
    let is_paused = state.paused.load(Ordering::Relaxed);
    let (is_en, privacy_mode) = {
        let cfg = state.settings.read();
        (cfg.language == "en", cfg.privacy_mode)
    };

    let (source, port, offline) = state.core.tray_status();
    let can_control = connected || port.is_some();
    let status_text = if let Some(port) = port {
        let suffix = if offline {
            if is_en {
                "Stats offline"
            } else {
                "统计离线"
            }
        } else if is_paused {
            if is_en {
                "Stats paused"
            } else {
                "统计暂停"
            }
        } else {
            current_mode
        };
        if privacy_mode {
            format!("Mihomo · {suffix}")
        } else {
            format!("Mihomo · 127.0.0.1:{port} · {suffix}")
        }
    } else if source == crate::config::Source::Unconfigured {
        if is_en {
            "Set up a connection".to_string()
        } else {
            "设置连接".to_string()
        }
    } else if is_paused {
        if is_en {
            "Mihomo Paused".to_string()
        } else {
            "Mihomo 采集已暂停".to_string()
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
            "Resume Mihomo Collection"
        } else {
            "恢复 Mihomo 采集"
        }
    } else if is_en {
        "Pause Mihomo Collection"
    } else {
        "暂停 Mihomo 采集"
    };
    let restart_text = if is_en { "Restart Pico" } else { "重启 Pico" };
    let quit_text = if is_en { "Quit Pico" } else { "退出 Pico" };
    let about_text = if is_en { "About Pico" } else { "关于 Pico" };
    if state.settings.read().monitor.mihomo() {
        state.monitor.changed.notify_one();
    }
    let system_text = if is_en {
        "Open System Resources"
    } else {
        "打开系统资源"
    };
    let (mode_rule_text, mode_direct_text, mode_global_text) = mode_item_labels(is_en);
    let sp_status = state.sysproxy.status();
    let (sysproxy_text, sysproxy_checked, sysproxy_enabled) =
        format_sysproxy_tray(&sp_status, is_en, privacy_mode);

    if let Some(handles) = state.tray_handles.read().as_ref() {
        let mut pending_updates: Vec<(&tauri::menu::MenuItem<tauri::Wry>, String)> = Vec::new();
        let mut pending_check_texts: Vec<(&tauri::menu::CheckMenuItem<tauri::Wry>, String)> =
            Vec::new();
        let mut update_mode_checked = false;
        let mut update_mode_enabled = false;
        let mut update_sysproxy_checked = false;
        let mut update_sysproxy_enabled = false;
        {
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
            if cache.mode_rule != mode_rule_text {
                cache.mode_rule.clear();
                cache.mode_rule.push_str(mode_rule_text);
                pending_check_texts.push((&handles.mode_rule_item, mode_rule_text.to_string()));
            }
            if cache.mode_direct != mode_direct_text {
                cache.mode_direct.clear();
                cache.mode_direct.push_str(mode_direct_text);
                pending_check_texts.push((&handles.mode_direct_item, mode_direct_text.to_string()));
            }
            if cache.mode_global != mode_global_text {
                cache.mode_global.clear();
                cache.mode_global.push_str(mode_global_text);
                pending_check_texts.push((&handles.mode_global_item, mode_global_text.to_string()));
            }
            if cache.mode_checked.as_deref() != Some(current_mode) {
                cache.mode_checked = Some(current_mode.to_string());
                update_mode_checked = true;
            }
            if cache.mode_enabled != Some(can_control) {
                cache.mode_enabled = Some(can_control);
                update_mode_enabled = true;
            }
            if cache.sysproxy_text != sysproxy_text {
                cache.sysproxy_text = sysproxy_text.clone();
                pending_check_texts.push((&handles.sysproxy_item, sysproxy_text));
            }
            if cache.sysproxy_checked != Some(sysproxy_checked) {
                cache.sysproxy_checked = Some(sysproxy_checked);
                update_sysproxy_checked = true;
            }
            if cache.sysproxy_enabled != Some(sysproxy_enabled) {
                cache.sysproxy_enabled = Some(sysproxy_enabled);
                update_sysproxy_enabled = true;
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
            if cache.about != about_text {
                cache.about.clear();
                cache.about.push_str(about_text);
                pending_updates.push((&handles.about_item, about_text.to_string()));
            }

            if cache.system != system_text {
                cache.system = system_text.into();
                pending_updates.push((&handles.system_item, system_text.into()));
            }
        }
        for (item, text) in pending_updates {
            let _ = item.set_text(text);
        }
        for (item, text) in pending_check_texts {
            let _ = item.set_text(text);
        }
        if update_mode_checked {
            let _ = handles.mode_rule_item.set_checked(current_mode == "Rule");
            let _ = handles
                .mode_direct_item
                .set_checked(current_mode == "Direct");
            let _ = handles
                .mode_global_item
                .set_checked(current_mode == "Global");
        }
        if update_mode_enabled {
            let _ = handles.mode_rule_item.set_enabled(can_control);
            let _ = handles.mode_direct_item.set_enabled(can_control);
            let _ = handles.mode_global_item.set_enabled(can_control);
        }
        if update_sysproxy_checked {
            let _ = handles.sysproxy_item.set_checked(sysproxy_checked);
        }
        if update_sysproxy_enabled {
            let _ = handles.sysproxy_item.set_enabled(sysproxy_enabled);
        }
    }
}
