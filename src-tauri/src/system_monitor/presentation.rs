use super::{
    samples::network,
    settings::{MonitorSettings, METRICS},
    Readings, Source,
};
use crate::{
    macos::tray::{fmt_bytes_compact, TRAY_ID},
    state::{AppState, RealtimeWaveTick},
};
use serde_json::{json, Value};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use tauri::AppHandle;

#[derive(Default)]
pub struct Renderer {
    config: Option<(MonitorSettings, bool)>,
    next: Option<Instant>,
    online: bool,
    reset: u64,
    upload: bool,
    flips: u8,
    last_direction_at: Option<i64>,
    last: Option<String>,
    last_menu: Option<String>,
}

fn part(key: &str, caption: &str, value: &str, cfg: &MonitorSettings) -> Value {
    let index = METRICS.iter().position(|m| *m == key).unwrap_or_default();
    // Reserve the same width across samples, including temporarily unavailable values.
    let (width, compact) = match key {
        "network" => (72, 56),
        "memory" if cfg.memory_mode == "used" => (56, 48),
        "temperature" => (39, 34),
        _ => (36, 31),
    };
    json!({"index":index,"caption":caption,"value":value,"width":width,"shortWidth":compact})
}
fn rate(bytes: u64) -> String {
    format!("{}/s", fmt_bytes_compact(bytes))
}
fn value<'a>(data: &'a Readings, key: &str) -> &'a Value {
    data.get(key).map(|v| &v["value"]).unwrap_or(&Value::Null)
}
// Share the readings and display formats, while keeping the context menu's
// four system metrics independent of the status item's visibility and order.
struct Metric {
    key: &'static str,
    label: &'static str,
    caption: &'static str,
    text: String,
}

fn system_metrics(cfg: &MonitorSettings, en: bool, data: &Readings) -> [Metric; 4] {
    let percent = |v: &Value| {
        v.as_f64()
            .map_or_else(|| "—".into(), |p| format!("{p:.0}%"))
    };
    let memory = value(data, "memory");
    let memory_text = match (memory["usedBytes"].as_f64(), memory["totalBytes"].as_f64()) {
        (Some(used), Some(total)) if total > 0. => {
            if cfg.memory_mode == "used" {
                format!("{:.1} GB", used / 1073741824.)
            } else {
                format!("{:.0}%", 100. * used / total)
            }
        }
        _ => "—".into(),
    };
    let source = Source::temperature(&cfg.temperature_source).key();
    let label = match (cfg.temperature_source.as_str(), en) {
        ("ssd", _) => "SSD",
        ("battery", true) => "Battery",
        ("battery", false) => "电池",
        ("gpuMax", true) => "GPU max",
        ("gpuMax", false) => "GPU 最高温",
        (_, true) => "CPU max",
        (_, false) => "CPU 最高温",
    };
    [
        Metric {
            key: "cpu",
            label: "CPU",
            caption: "CPU",
            text: percent(&value(data, "cpu")["busyPct"]),
        },
        Metric {
            key: "memory",
            label: if en { "Memory" } else { "内存" },
            caption: "MEM",
            text: memory_text,
        },
        Metric {
            key: "temperature",
            label,
            caption: "SEN",
            text: value(data, source)[&cfg.temperature_source]
                .as_f64()
                .map_or_else(|| "—".into(), |c| format!("{c:.0}°C")),
        },
        Metric {
            key: "disk",
            label: if en { "Disk used" } else { "磁盘已用" },
            caption: "DISK",
            text: percent(&value(data, "volume")["usedPct"]),
        },
    ]
}

fn menu_summary(metrics: &[Metric], data: &Readings) -> String {
    let disk = value(data, "volume");
    metrics
        .iter()
        .map(|m| {
            if m.key == "disk" {
                if let (Some(used), Some(total)) = (disk["used"].as_u64(), disk["total"].as_u64()) {
                    return format!(
                        "{}  {} / {} ({})",
                        m.label,
                        fmt_bytes_compact(used),
                        fmt_bytes_compact(total),
                        m.text
                    );
                }
            }
            format!("{}  {}", m.label, m.text)
        })
        .collect::<Vec<_>>()
        .join("   ·   ")
}

impl Renderer {
    fn direction(&mut self, down: u64, up: u64) -> bool {
        let (current, other) = if self.upload { (up, down) } else { (down, up) };
        if other as f64 > current as f64 * 1.2 {
            self.flips += 1;
            if self.flips >= 2 {
                self.upload = !self.upload;
                self.flips = 0;
            }
        } else {
            self.flips = 0;
        }
        self.upload
    }
    fn network_columns(
        &mut self,
        cfg: &MonitorSettings,
        rates: Option<(u64, u64)>,
        at: Option<i64>,
    ) -> Vec<(&'static str, String)> {
        if cfg.network.mode == "dual" {
            return vec![
                ("DOWN", rates.map_or_else(|| "—".into(), |(d, _)| rate(d))),
                ("UP", rates.map_or_else(|| "—".into(), |(_, u)| rate(u))),
            ];
        }
        let Some((down, up)) = rates else {
            return vec![("DOWN", "—".into())];
        };
        let upload = if cfg.network.mode == "dominant" {
            if self.last_direction_at != at {
                self.direction(down, up);
                self.last_direction_at = at;
            }
            self.upload
        } else if cfg.mihomo() {
            // Preserve the idle threshold of the original tray speed setting.
            if down < 1024 && up < 1024 {
                return vec![("DOWN", "0 KB/s".into())];
            }
            down < 1024
        } else {
            down == 0 && up > 0
        };
        vec![if upload {
            ("UP", rate(up))
        } else {
            ("DOWN", rate(down))
        }]
    }
    pub(super) fn refresh(
        &mut self,
        app: &AppHandle,
        state: &AppState,
        cfg: &MonitorSettings,
        en: bool,
        now: Instant,
        read: impl FnOnce() -> Readings,
    ) -> Option<Instant> {
        let reset = state.monitor.reset.load(Ordering::Relaxed);
        let changed = reset != self.reset
            || self
                .config
                .as_ref()
                .is_none_or(|(c, e)| c != cfg || *e != en);
        if changed {
            self.reset = reset;
            self.config = Some((cfg.clone(), en));
            self.upload = false;
            self.flips = 0;
            self.last_direction_at = None;
        }
        let tick = cfg
            .mihomo()
            .then(|| state.runtime.read().latest_tick.clone());
        let online = tick.as_ref().is_some_and(|t| {
            t.connected
                && !state.paused.load(Ordering::Relaxed)
                && (chrono::Utc::now().timestamp() - t.ts).abs() <= 3
        });
        let transition = online != self.online;
        if transition {
            self.flips = 0;
            self.last_direction_at = None;
        }
        self.online = online;
        if !changed && !transition && self.next.is_none_or(|d| now < d) {
            return self.next;
        }
        // The menu still needs a current summary in icon-only mode. Use the
        // slowest display cadence then, without polling any additional sources.
        let interval = Duration::from_secs(if cfg.enabled.is_empty() {
            5
        } else {
            cfg.interval_sec
        });
        self.next = Some(if changed {
            now + Duration::from_millis(100)
        } else if transition {
            now + interval
        } else {
            self.next
                .map(|d| d + interval)
                .filter(|d| *d > now)
                .unwrap_or(now + interval)
        });
        let data = read();
        let metrics = system_metrics(cfg, en, &data);
        let menu = menu_summary(&metrics, &data);
        if self.last_menu.as_ref() != Some(&menu) {
            let item = state
                .tray_handles
                .read()
                .as_ref()
                .map(|h| h.summary_item.clone());
            if item.is_some_and(|i| i.set_text(&menu).is_ok()) {
                self.last_menu = Some(menu);
            }
        }
        let (parts, summary) =
            self.columns(cfg, en, &data, &metrics, tick.as_ref().filter(|_| online));
        let signature = format!("{}{summary}{parts:?}", cfg.show_icon);
        if self.last.as_ref() != Some(&signature)
            && render(app, state, &parts, &summary, cfg.show_icon)
        {
            self.last = Some(signature);
        }
        self.next
    }

    fn columns(
        &mut self,
        cfg: &MonitorSettings,
        en: bool,
        data: &Readings,
        metrics: &[Metric],
        tick: Option<&RealtimeWaveTick>,
    ) -> (Vec<Value>, String) {
        let mut parts = Vec::new();
        let mut labels = vec![];
        for key in cfg.order.iter().filter(|k| cfg.has(k)) {
            if key == "network" {
                let rates = match cfg.network.source.as_str() {
                    "mihomo" => tick.map(|t| (t.down_rate, t.up_rate)),
                    "physical" => network(value(data, "interfaces"), None),
                    _ => cfg
                        .network
                        .interface_key
                        .as_deref()
                        .and_then(|k| network(value(data, "interfaces"), Some(k))),
                };
                let at = tick
                    .map(|t| t.ts * 1000)
                    .or_else(|| data.get("interfaces")?["sampledAtMs"].as_i64());
                let mut label = if cfg.mihomo() {
                    "Mihomo"
                } else if en {
                    "Network"
                } else {
                    "网络"
                }
                .to_owned();
                for (caption, num) in self.network_columns(cfg, rates, at) {
                    let dir = if caption == "UP" { "↑" } else { "↓" };
                    label.push_str(&format!("  {dir}{num}"));
                    parts.push(part(key, caption, &num, cfg));
                }
                labels.push(label);
            } else if let Some(m) = metrics.iter().find(|m| m.key == key) {
                labels.push(format!("{}  {}", m.label, m.text));
                parts.push(part(key, m.caption, &m.text, cfg));
            }
        }
        let summary = if labels.is_empty() {
            if en {
                "Pico · No active metrics"
            } else {
                "Pico · 未启用指标"
            }
            .to_string()
        } else {
            labels.join("\n")
        };
        (parts, summary)
    }
}
fn render(
    app: &AppHandle,
    state: &AppState,
    parts: &[Value],
    summary: &str,
    show_icon: bool,
) -> bool {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return false;
    };
    *state.monitor.summary.lock() = summary.into();
    #[cfg(not(all(target_os = "macos", feature = "native-metrics")))]
    let _ = show_icon;
    #[cfg(all(target_os = "macos", feature = "native-metrics"))]
    {
        let bytes = std::ffi::CString::new(json!(parts).to_string()).unwrap();
        let label = std::ffi::CString::new(summary).unwrap();
        if tray
            .with_inner_tray_icon(move |t| {
                t.ns_status_item().is_some_and(|item| unsafe {
                    pico_render(
                        &*item as *const _ as *mut std::ffi::c_void,
                        bytes.as_ptr(),
                        label.as_ptr(),
                        show_icon,
                    )
                })
            })
            .unwrap_or(false)
        {
            return true;
        }
    }
    let title = summary.replace('\n', "  ");
    #[cfg(target_os = "windows")]
    {
        tray.set_tooltip(Some(if parts.is_empty() { "Pico" } else { &title }))
            .is_ok()
    }
    #[cfg(not(target_os = "windows"))]
    {
        tray.set_title(Some(if parts.is_empty() { "" } else { &title }))
            .is_ok()
    }
}
#[cfg(all(target_os = "macos", feature = "native-metrics"))]
extern "C" {
    fn pico_render(
        item: *mut std::ffi::c_void,
        data: *const std::ffi::c_char,
        label: *const std::ffi::c_char,
        show_icon: bool,
    ) -> bool;
    fn pico_hit(
        item: *mut std::ffi::c_void,
        offset: f64,
        popover: bool,
        text: *const std::ffi::c_char,
    ) -> i32;
}
pub fn click(app: &AppHandle, state: &AppState, offset: f64) -> Option<&'static str> {
    let cfg = state.settings.read().monitor.clone();
    if cfg.left_click == "showMain" {
        return None;
    }
    let action = &cfg.left_click;
    #[cfg(all(target_os = "macos", feature = "native-metrics"))]
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let msg = std::ffi::CString::new(state.monitor.summary.lock().clone()).unwrap();
        let popover = action == "popover";
        if let Ok(Some(index)) = tray.with_inner_tray_icon(move |t| {
            t.ns_status_item().map(|item| unsafe {
                pico_hit(
                    &*item as *const _ as *mut std::ffi::c_void,
                    offset,
                    popover,
                    msg.as_ptr(),
                )
            })
        }) {
            if index == -2 {
                return Some("popover");
            }
            if let Some(key) = METRICS.get(index as usize) {
                return Some(key);
            }
        }
    }
    let _ = (app, offset);
    (action == "system").then_some("system")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_menu_always_has_four_metrics_including_disk_capacity() {
        let data = Readings::from([
            ("cpu", json!({"value":{"busyPct":11.2}})),
            ("memory", json!({"value":{"usedBytes":82,"totalBytes":100}})),
            ("sensors", json!({"value":{"cpuMax":47.2}})),
            (
                "volume",
                json!({"value":{"used":3221225472_u64,"total":4294967296_u64,"usedPct":75.0}}),
            ),
        ]);
        for enabled in [
            json!([]),
            json!(["network"]),
            json!(["disk", "memory", "temperature", "cpu"]),
        ] {
            let cfg = serde_json::from_value(json!({"enabled":enabled,"order":["disk","network"]}))
                .unwrap();
            let menu = menu_summary(&system_metrics(&cfg, false, &data), &data);
            assert_eq!(menu, "CPU  11%   ·   内存  82%   ·   CPU 最高温  47°C   ·   磁盘已用  3.0 GB / 4.0 GB (75%)");
        }
        let empty = Readings::new();
        assert_eq!(
            menu_summary(
                &system_metrics(&MonitorSettings::default(), true, &empty),
                &empty
            ),
            "CPU  —   ·   Memory  —   ·   CPU max  —   ·   Disk used  —"
        );
    }

    #[test]
    fn menu_columns_pair_each_value_with_a_caption_and_keep_width_while_warming() {
        let mut r = Renderer::default();
        let cfg: MonitorSettings = serde_json::from_value(json!({
            "enabled":["temperature","memory","cpu","disk"]
        }))
        .unwrap();
        let data = Readings::from([
            ("cpu", json!({"value":{"busyPct":19.9}})),
            ("memory", json!({"value":{"usedBytes":76,"totalBytes":100}})),
            ("sensors", json!({"value":{"cpuMax":43.2}})),
            ("volume", json!({"value":{"usedPct":67.9}})),
        ]);
        let (ready, _) = r.columns(&cfg, true, &data, &system_metrics(&cfg, true, &data), None);
        let (warming, _) = r.columns(
            &cfg,
            false,
            &Readings::new(),
            &system_metrics(&cfg, false, &Readings::new()),
            None,
        );
        assert_eq!(ready.len(), 4);
        assert_eq!(warming.len(), ready.len());
        for (i, (caption, number)) in [
            ("CPU", "20%"),
            ("MEM", "76%"),
            ("SEN", "43°C"),
            ("DISK", "68%"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(ready[i]["caption"], caption);
            assert_eq!(ready[i]["value"], number);
            assert_eq!(warming[i]["value"], "—");
            assert_eq!(warming[i]["width"], ready[i]["width"]);
            assert_eq!(warming[i]["shortWidth"], ready[i]["shortWidth"]);
            assert_eq!(ready[i]["index"], i + 1);
        }
    }

    #[test]
    fn network_columns_preserve_original_thresholds_and_dual_directions() {
        let mut r = Renderer::default();
        let mut cfg = MonitorSettings::legacy();
        for (rates, expected) in [
            (None, ("DOWN", "—")),
            (Some((0, 0)), ("DOWN", "0 KB/s")),
            (Some((600, 600)), ("DOWN", "0 KB/s")),
            (Some((0, 2 << 20)), ("UP", "2.0 MB/s")),
            (Some((200, 5 << 20)), ("UP", "5.0 MB/s")),
            (Some((3 << 20, 5 << 20)), ("DOWN", "3.0 MB/s")),
        ] {
            assert_eq!(
                r.network_columns(&cfg, rates, None),
                vec![(expected.0, expected.1.to_owned())]
            );
        }
        cfg.prefs.network.mode = "dual".into();
        assert_eq!(
            r.network_columns(&cfg, Some((1024, 2048)), None),
            vec![("DOWN", "1.0 KB/s".into()), ("UP", "2.0 KB/s".into())]
        );
        assert_eq!(r.network_columns(&cfg, None, None).len(), 2);
    }
    #[test]
    fn dominance_has_hysteresis_and_rounding_carries() {
        let mut r = Renderer::default();
        assert!(!r.direction(100, 200));
        assert!(!r.direction(100, 101));
        assert!(!r.direction(100, 200));
        assert!(r.direction(100, 200));
        assert!(r.direction(200, 100));
        assert!(!r.direction(200, 100));
        assert_eq!(fmt_bytes_compact(1024 * 1024 - 1), "1.0 MB");
    }
}
