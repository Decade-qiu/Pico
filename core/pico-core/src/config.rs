use crate::core_manager::storage::{atomic, check};
use crate::system_monitor::settings::MonitorSettings;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecentProxySwitch {
    pub group: String,
    pub node: String,
    pub switched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub source: Source,
    pub controller_url: String,
    #[serde(default)]
    pub socket_path: Option<String>,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default, deserialize_with = "legacy_tray_speed")]
    pub show_tray_speed: bool,
    #[serde(default)]
    pub monitor: MonitorSettings,
    #[serde(default = "default_minute_days")]
    pub retention_minute_days: u32,
    #[serde(default = "default_hour_days")]
    pub retention_hour_days: u32,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_overview_refresh_sec")]
    pub overview_refresh_sec: u32,
    #[serde(default = "default_delay_test_url")]
    pub delay_test_url: String,
    #[serde(default = "default_delay_test_timeout_ms")]
    pub delay_test_timeout_ms: u32,
    #[serde(default)]
    pub hide_unavailable_nodes: bool,
    #[serde(default = "default_proxy_sort_mode")]
    pub proxy_sort_mode: String,
    #[serde(default)]
    pub privacy_mode: bool,
    #[serde(default)]
    pub favorite_nodes: Vec<String>,
    #[serde(default)]
    pub recent_proxy_switches: Vec<RecentProxySwitch>,
    #[serde(default = "default_appearance_mode")]
    pub appearance_mode: String,
    #[serde(default = "default_theme_id")]
    pub theme_id: String,
    #[serde(default = "default_accent_id")]
    pub accent_id: String,
    #[serde(default = "default_chart_palette_id")]
    pub chart_palette_id: String,
    #[serde(default = "default_vibrancy")]
    pub vibrancy: String,
    #[serde(default)]
    pub sysproxy_auto_enable: bool,
    #[serde(default)]
    pub sysproxy_guard: bool,
    #[serde(default = "default_sysproxy_guard_interval_sec")]
    pub sysproxy_guard_interval_sec: u32,
    #[serde(default = "default_sysproxy_bypass")]
    pub sysproxy_bypass: Vec<String>,
    #[serde(default = "default_core_find_process_mode")]
    pub core_find_process_mode: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Unconfigured,
    #[default]
    External,
    Managed,
    Repair,
}

fn default_minute_days() -> u32 {
    7
}

fn default_hour_days() -> u32 {
    90
}

fn default_language() -> String {
    "zh".to_string()
}

fn default_overview_refresh_sec() -> u32 {
    1
}

pub fn default_delay_test_url() -> String {
    "http://www.gstatic.com/generate_204".to_string()
}

fn default_delay_test_timeout_ms() -> u32 {
    5000
}

fn default_proxy_sort_mode() -> String {
    "default".to_string()
}

fn default_appearance_mode() -> String {
    "system".to_string()
}

fn default_theme_id() -> String {
    "native".to_string()
}

fn default_accent_id() -> String {
    "blue".to_string()
}

fn default_chart_palette_id() -> String {
    "classic".to_string()
}

fn default_vibrancy() -> String {
    "auto".to_string()
}

fn default_sysproxy_guard_interval_sec() -> u32 {
    30
}

fn default_core_find_process_mode() -> String {
    "always".to_string()
}

pub fn default_sysproxy_bypass() -> Vec<String> {
    vec![
        "127.0.0.1".to_string(),
        "localhost".to_string(),
        "*.local".to_string(),
        "169.254.0.0/16".to_string(),
        "10.0.0.0/8".to_string(),
        "172.16.0.0/12".to_string(),
        "192.168.0.0/16".to_string(),
        "100.64.0.0/10".to_string(),
        "fc00::/7".to_string(),
        "fe80::/10".to_string(),
        "::1".to_string(),
        "*.crashlytics.com".to_string(),
    ]
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            revision: 0,
            source: Source::Unconfigured,
            controller_url: String::new(),
            socket_path: None,
            secret: String::new(),
            auto_start: false,
            show_tray_speed: false,
            monitor: MonitorSettings::default(),
            retention_minute_days: 7,
            retention_hour_days: 90,
            language: default_language(),
            overview_refresh_sec: default_overview_refresh_sec(),
            delay_test_url: default_delay_test_url(),
            delay_test_timeout_ms: default_delay_test_timeout_ms(),
            hide_unavailable_nodes: false,
            proxy_sort_mode: default_proxy_sort_mode(),
            privacy_mode: false,
            favorite_nodes: Vec::new(),
            recent_proxy_switches: Vec::new(),
            appearance_mode: default_appearance_mode(),
            theme_id: default_theme_id(),
            accent_id: default_accent_id(),
            chart_palette_id: default_chart_palette_id(),
            vibrancy: default_vibrancy(),
            sysproxy_auto_enable: false,
            sysproxy_guard: false,
            sysproxy_guard_interval_sec: default_sysproxy_guard_interval_sec(),
            sysproxy_bypass: default_sysproxy_bypass(),
            core_find_process_mode: default_core_find_process_mode(),
        }
    }
}

fn legacy_tray_speed<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_bool()
        .unwrap_or(false))
}

pub fn settings_file_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("settings.json")
}

pub fn load_or_init_settings(app_data_dir: &Path) -> (AppSettings, bool) {
    let path = settings_file_path(app_data_dir);
    if matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return (AppSettings::default(), true);
    }
    let repair = || {
        (
            AppSettings {
                source: Source::Repair,
                ..Default::default()
            },
            false,
        )
    };
    if check(&path, false).is_err() {
        return repair();
    }
    let Ok(raw) = fs::read(&path) else {
        return repair();
    };
    let Ok(mut cfg) = serde_json::from_slice::<AppSettings>(&raw) else {
        return repair();
    };
    if cfg.schema_version > 1 {
        return repair();
    }
    if cfg.show_tray_speed
        && serde_json::from_slice::<serde_json::Value>(&raw)
            .is_ok_and(|v| v.get("monitor").is_none())
    {
        cfg.monitor = MonitorSettings::legacy();
    }
    cfg.show_tray_speed = cfg.monitor.mihomo();
    crate::appearance::normalize_settings(&mut cfg);
    if cfg.schema_version == 0 {
        let backup = app_data_dir.join("settings.v0.bak");
        if backup.exists() {
            if check(&backup, false).is_err() {
                return repair();
            }
            // If the user downgraded to v0, modified settings, and re-upgraded,
            // preserve the original settings.v0.bak untouched and record the
            // latest pre-upgrade snapshot before migrating cleanly.
            if !fs::read(&backup).is_ok_and(|b| b == raw)
                && atomic(&app_data_dir.join("settings.v0.reupgrade.bak"), &raw).is_err()
            {
                return repair();
            }
        } else if atomic(&backup, &raw).is_err() {
            return repair();
        }
        cfg.schema_version = 1;
        cfg.source = Source::External;
        if persist_settings(app_data_dir, &cfg).is_err() {
            return repair();
        }
    }
    (cfg, false)
}

pub fn persist_settings(app_data_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    if settings.source == Source::Repair {
        return Err("repair_settings".into());
    }
    crate::core_manager::storage::save(&settings_file_path(app_data_dir), settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_settings_updates_existing_file_without_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppSettings::default();
        persist_settings(dir.path(), &cfg).unwrap();
        cfg.privacy_mode = true;
        cfg.recent_proxy_switches.push(RecentProxySwitch {
            group: "Group".into(),
            node: "Example".into(),
            switched_at: 123,
        });
        persist_settings(dir.path(), &cfg).unwrap();
        let (loaded, first_run) = load_or_init_settings(dir.path());
        assert!(!first_run && loaded.privacy_mode);
        assert_eq!(loaded.recent_proxy_switches, cfg.recent_proxy_switches);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_appearance_fields_keep_system_native_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            settings_file_path(dir.path()),
            r#"{"controllerUrl":"http://127.0.0.1:9090","secret":""}"#,
        )
        .unwrap();
        let (loaded, first_run) = load_or_init_settings(dir.path());
        assert!(!first_run);
        assert_eq!(loaded.appearance_mode, "system");
        assert_eq!(loaded.theme_id, "native");
        assert_eq!(loaded.accent_id, "blue");
        assert_eq!(loaded.chart_palette_id, "classic");
        assert_eq!(loaded.vibrancy, "auto");
    }

    #[test]
    fn invalid_appearance_fields_on_disk_are_normalized_on_load() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            settings_file_path(dir.path()),
            r#"{"controllerUrl":"http://127.0.0.1:9090","secret":"","appearanceMode":"sepia","themeId":"nord","accentId":"gold","chartPaletteId":"rainbow","vibrancy":"maybe"}"#,
        )
        .unwrap();
        let (loaded, first_run) = load_or_init_settings(dir.path());
        assert!(!first_run);
        assert_eq!(loaded.appearance_mode, "system");
        assert_eq!(loaded.theme_id, "native");
        assert_eq!(loaded.accent_id, "blue");
        assert_eq!(loaded.chart_palette_id, "classic");
        assert_eq!(loaded.vibrancy, "auto");
    }
}
