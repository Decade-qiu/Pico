use crate::system_monitor::settings::MonitorSettings;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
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

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            controller_url: "http://127.0.0.1:9090".to_string(),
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
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(&raw) {
            if parsed.show_tray_speed
                && serde_json::from_str::<serde_json::Value>(&raw)
                    .is_ok_and(|v| v.get("monitor").is_none())
            {
                parsed.monitor = MonitorSettings::legacy();
            }
            parsed.show_tray_speed = parsed.monitor.mihomo();
            crate::appearance::normalize_settings(&mut parsed);
            return (parsed, false);
        }
    }
    (AppSettings::default(), true)
}

pub fn persist_settings(app_data_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    fs::create_dir_all(app_data_dir).map_err(|e| e.to_string())?;
    let path = settings_file_path(app_data_dir);
    let json = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(app_data_dir).map_err(|e| e.to_string())?;
    tmp.write_all(&json).map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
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
