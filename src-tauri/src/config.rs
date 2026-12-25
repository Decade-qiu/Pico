use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub controller_url: String,
    #[serde(default)]
    pub socket_path: Option<String>,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub show_tray_speed: bool,
    #[serde(default = "default_minute_days")]
    pub retention_minute_days: u32,
    #[serde(default = "default_hour_days")]
    pub retention_hour_days: u32,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_overview_refresh_sec")]
    pub overview_refresh_sec: u32,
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

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            controller_url: "http://127.0.0.1:9090".to_string(),
            socket_path: None,
            secret: String::new(),
            auto_start: false,
            show_tray_speed: false,
            retention_minute_days: 7,
            retention_hour_days: 90,
            language: default_language(),
            overview_refresh_sec: default_overview_refresh_sec(),
        }
    }
}

pub fn settings_file_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("settings.json")
}

pub fn load_or_init_settings(app_data_dir: &Path) -> (AppSettings, bool) {
    let path = settings_file_path(app_data_dir);
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<AppSettings>(&raw) {
            return (parsed, false);
        }
    }
    (AppSettings::default(), true)
}

pub fn persist_settings(app_data_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    fs::create_dir_all(app_data_dir).map_err(|e| e.to_string())?;
    let path = settings_file_path(app_data_dir);
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}
