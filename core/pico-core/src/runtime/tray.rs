use crate::state::AppState;
use crate::sysproxy_mgr::{SysProxyDisplayState, SysProxyStatus};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

pub fn fmt_bytes_compact(bytes: u64) -> String {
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

pub fn display_mode_label(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "global" => "Global",
        "direct" => "Direct",
        _ => "Rule",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MenuMetricColumn {
    pub index: usize,
    pub caption: String,
    pub value: String,
    pub width: u32,
    pub short_width: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MonitorMenuState {
    pub show_icon: bool,
    pub left_click: String,
    pub columns: Vec<MenuMetricColumn>,
    pub columns_summary: String,
    pub system_summary_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrayTopApp {
    pub name: String,
    pub rate_bytes_per_sec: u64,
}

/// Complete, privacy-sanitized menu bar & tray state snapshot published independently
/// of any foreground page subscriptions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraySnapshot {
    pub status_text: String,
    pub proxy_text: String,
    pub direct_text: String,
    pub top_apps_text: String,
    pub system_summary_text: String,
    pub connected: bool,
    pub can_control: bool,
    pub paused: bool,
    pub privacy_mode: bool,
    pub language: String,
    pub backend_mode: String,
    pub today_proxy_up: u64,
    pub today_proxy_down: u64,
    pub today_direct_up: u64,
    pub today_direct_down: u64,
    pub top_live_apps: Vec<TrayTopApp>,
    pub sysproxy_text: String,
    pub sysproxy_checked: bool,
    pub sysproxy_enabled: bool,
    pub sysproxy_state: SysProxyDisplayState,
    pub sysproxy_simulated: bool,
    pub show_icon: bool,
    pub left_click: String,
    pub columns: Vec<MenuMetricColumn>,
    pub columns_summary: String,
}

fn format_sysproxy_tray(
    sp: &SysProxyStatus,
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

pub fn build_tray_snapshot(state: &AppState) -> TraySnapshot {
    let (connected, today_proxy_down, today_proxy_up, today_direct_down, today_direct_up, raw_top) = {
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
    let (language, privacy_mode, default_show_icon, default_left_click) = {
        let cfg = state.settings.read();
        (
            cfg.language.clone(),
            cfg.privacy_mode,
            cfg.monitor.show_icon,
            cfg.monitor.left_click.clone(),
        )
    };
    let is_en = language == "en";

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

    let top_live_apps: Vec<TrayTopApp> = raw_top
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
            TrayTopApp {
                name: display,
                rate_bytes_per_sec: *rate,
            }
        })
        .collect();

    let top_apps_text = if top_live_apps.is_empty() {
        if is_en {
            "Live Top: Idle".to_string()
        } else {
            "实时消耗: 当前空闲".to_string()
        }
    } else {
        let parts: Vec<String> = top_live_apps
            .iter()
            .map(|app| {
                format!(
                    "{} ({}/s)",
                    app.name,
                    fmt_bytes_compact(app.rate_bytes_per_sec)
                )
            })
            .collect();
        format!(
            "{}: {}",
            if is_en { "Live Top" } else { "实时 Top" },
            parts.join(" · ")
        )
    };

    let sp_status = state.sysproxy.status();
    let (sysproxy_text, sysproxy_checked, sysproxy_enabled) =
        format_sysproxy_tray(&sp_status, is_en, privacy_mode);

    let monitor_menu = state.monitor_menu.read().clone();
    let show_icon = if monitor_menu.columns_summary.is_empty() {
        default_show_icon
    } else {
        monitor_menu.show_icon
    };
    let left_click = if monitor_menu.left_click.is_empty() {
        default_left_click
    } else {
        monitor_menu.left_click
    };
    let columns_summary = if monitor_menu.columns_summary.is_empty() {
        if is_en {
            "Pico · No active metrics".to_string()
        } else {
            "Pico · 未启用指标".to_string()
        }
    } else {
        monitor_menu.columns_summary
    };
    let system_summary_text = if monitor_menu.system_summary_text.is_empty() {
        if is_en {
            "CPU  —   ·   Memory  —   ·   CPU max  —   ·   Disk used  —".to_string()
        } else {
            "CPU  —   ·   内存  —   ·   CPU 最高温  —   ·   磁盘已用  —".to_string()
        }
    } else {
        monitor_menu.system_summary_text
    };

    TraySnapshot {
        status_text,
        proxy_text,
        direct_text,
        top_apps_text,
        system_summary_text,
        connected,
        can_control,
        paused: is_paused,
        privacy_mode,
        language,
        backend_mode: current_mode.to_string(),
        today_proxy_up,
        today_proxy_down,
        today_direct_up,
        today_direct_down,
        top_live_apps,
        sysproxy_text,
        sysproxy_checked,
        sysproxy_enabled,
        sysproxy_state: sp_status.state,
        sysproxy_simulated: sp_status.simulated,
        show_icon,
        left_click,
        columns: monitor_menu.columns,
        columns_summary,
    }
}
