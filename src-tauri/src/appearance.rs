use crate::config::AppSettings;
use tauri::{AppHandle, Manager, Theme, WebviewWindow};

pub fn normalize_settings(settings: &mut AppSettings) {
    settings.appearance_mode = match settings.appearance_mode.as_str() {
        "light" | "dark" | "system" => settings.appearance_mode.clone(),
        _ => "system".to_string(),
    };
    settings.theme_id = match settings.theme_id.as_str() {
        "native" | "oled" | "graphite" | "paper" => settings.theme_id.clone(),
        _ => "native".to_string(),
    };
    settings.accent_id = match settings.accent_id.as_str() {
        "blue" | "sky" | "indigo" | "purple" | "pink" | "orange" | "green" | "graphite" => {
            settings.accent_id.clone()
        }
        _ => "blue".to_string(),
    };
    settings.chart_palette_id = match settings.chart_palette_id.as_str() {
        "classic" | "blueGreen" | "cyanOrange" | "violetTeal" | "tealRose" | "slateAmber"
        | "oliveCopper" | "indigoSand" => settings.chart_palette_id.clone(),
        _ => "classic".to_string(),
    };
    settings.vibrancy = match settings.vibrancy.as_str() {
        "auto" | "on" | "off" => settings.vibrancy.clone(),
        _ => "auto".to_string(),
    };
}

pub fn window_theme(settings: &AppSettings) -> Option<Theme> {
    match settings.appearance_mode.as_str() {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

pub fn appearance_is_dark(settings: &AppSettings, system_dark: bool) -> bool {
    match settings.appearance_mode.as_str() {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    }
}

pub fn effective_theme_id(settings: &AppSettings, appearance_dark: bool) -> &str {
    match settings.theme_id.as_str() {
        "oled" if appearance_dark => "oled",
        "paper" if !appearance_dark => "paper",
        "graphite" => "graphite",
        _ => "native",
    }
}

pub fn vibrancy_enabled(settings: &AppSettings, appearance_dark: bool) -> bool {
    match settings.vibrancy.as_str() {
        "on" => true,
        "off" => false,
        _ => effective_theme_id(settings, appearance_dark) != "oled",
    }
}

pub fn boot_script(settings: &AppSettings) -> String {
    let prefs = serde_json::json!({
        "mode": settings.appearance_mode,
        "themeId": settings.theme_id,
        "accentId": settings.accent_id,
        "chartPaletteId": settings.chart_palette_id,
        "vibrancy": settings.vibrancy,
    });
    format!(
        r#"(function(){{
  try {{
    var prefs = {prefs};
    localStorage.setItem("pico.appearance", JSON.stringify(prefs));
    var mode = prefs.mode === "light" || prefs.mode === "dark" ? prefs.mode : "system";
    var dark = mode === "dark" || (mode !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
    var appearance = dark ? "dark" : "light";
    var themeId = prefs.themeId || "native";
    if (themeId === "oled" && appearance !== "dark") themeId = "native";
    if (themeId === "paper" && appearance !== "light") themeId = "native";
    var vibrancy = prefs.vibrancy || "auto";
    var vibrancyOn = vibrancy === "on" || (vibrancy !== "off" && themeId !== "oled");
    var root = document.documentElement;
    root.dataset.appearance = appearance;
    root.dataset.theme = themeId;
    root.dataset.accent = prefs.accentId || "blue";
    root.dataset.chart = prefs.chartPaletteId || "classic";
    root.dataset.vibrancy = vibrancyOn ? "on" : "off";
    root.style.colorScheme = appearance;
  }} catch (e) {{}}
}})();"#
    )
}

pub fn apply_to_window(window: &WebviewWindow, settings: &AppSettings) {
    let _ = window.set_theme(window_theme(settings));
    #[cfg(target_os = "macos")]
    apply_macos_chrome(window, settings);
}

pub fn apply_to_app(app: &AppHandle, settings: &AppSettings) {
    if let Some(window) = app.get_webview_window("main") {
        apply_to_window(&window, settings);
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_chrome(window: &WebviewWindow, settings: &AppSettings) {
    use window_vibrancy::{apply_vibrancy, clear_vibrancy, NSVisualEffectMaterial};
    let system_dark = matches!(window.theme(), Ok(Theme::Dark));
    let appearance_dark = appearance_is_dark(settings, system_dark);
    let _ = clear_vibrancy(window);
    if vibrancy_enabled(settings, appearance_dark) {
        let _ = apply_vibrancy(window, NSVisualEffectMaterial::Sidebar, None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_appearance_fields_fall_back_to_defaults() {
        let mut settings = AppSettings {
            appearance_mode: "sepia".into(),
            theme_id: "nord".into(),
            accent_id: "gold".into(),
            chart_palette_id: "rainbow".into(),
            vibrancy: "maybe".into(),
            ..AppSettings::default()
        };
        normalize_settings(&mut settings);
        assert_eq!(settings.appearance_mode, "system");
        assert_eq!(settings.theme_id, "native");
        assert_eq!(settings.accent_id, "blue");
        assert_eq!(settings.chart_palette_id, "classic");
        assert_eq!(settings.vibrancy, "auto");

        settings.accent_id = "sky".into();
        normalize_settings(&mut settings);
        assert_eq!(settings.accent_id, "sky");

        settings.chart_palette_id = "tealRose".into();
        normalize_settings(&mut settings);
        assert_eq!(settings.chart_palette_id, "tealRose");
    }

    #[test]
    fn oled_auto_vibrancy_turns_off() {
        let mut settings = AppSettings {
            theme_id: "oled".into(),
            vibrancy: "auto".into(),
            ..AppSettings::default()
        };
        assert!(!vibrancy_enabled(&settings, true));
        settings.vibrancy = "on".into();
        assert!(vibrancy_enabled(&settings, true));
        settings.vibrancy = "auto".into();
        settings.appearance_mode = "light".into();
        assert!(!appearance_is_dark(&settings, true));
        assert_eq!(effective_theme_id(&settings, false), "native");
        assert!(vibrancy_enabled(&settings, false));
    }
}
