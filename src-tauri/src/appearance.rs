use crate::config::AppSettings;
use parking_lot::Mutex;
use tauri::{AppHandle, Manager, Theme, WebviewWindow};

static LAST_APPLIED: Mutex<Option<(Option<Theme>, bool)>> = Mutex::new(None);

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

#[cfg(any(test, target_os = "macos"))]
pub fn appearance_is_dark(settings: &AppSettings, system_dark: bool) -> bool {
    match settings.appearance_mode.as_str() {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    }
}

#[cfg(any(test, target_os = "macos"))]
pub fn effective_theme_id(settings: &AppSettings, appearance_dark: bool) -> &str {
    match settings.theme_id.as_str() {
        "oled" if appearance_dark => "oled",
        "paper" if !appearance_dark => "paper",
        "graphite" => "graphite",
        _ => "native",
    }
}

#[cfg(any(test, target_os = "macos"))]
pub fn vibrancy_enabled(settings: &AppSettings, appearance_dark: bool) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    match settings.vibrancy.as_str() {
        "on" => true,
        "off" => false,
        _ => effective_theme_id(settings, appearance_dark) != "oled",
    }
}

pub fn boot_script(settings: &AppSettings, traffic_light_end: Option<f64>) -> String {
    let prefs = serde_json::json!({
        "mode": settings.appearance_mode,
        "themeId": settings.theme_id,
        "accentId": settings.accent_id,
        "chartPaletteId": settings.chart_palette_id,
        "vibrancy": settings.vibrancy,
    });
    let vibrancy_supported = cfg!(target_os = "macos");
    let platform = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "other"
    };
    let traffic_light_css = traffic_light_end
        .map(|px| format!(r#"root.style.setProperty("--traffic-light-end", "{px}px");"#))
        .unwrap_or_default();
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
    var vibrancySupported = {vibrancy_supported};
    var vibrancy = prefs.vibrancy || "auto";
    var vibrancyOn = vibrancySupported && (vibrancy === "on" || (vibrancy !== "off" && themeId !== "oled"));
    var root = document.documentElement;
    root.dataset.platform = "{platform}";
    {traffic_light_css}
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

fn apply_to_window_inner(window: &WebviewWindow, settings: &AppSettings, force: bool) {
    let next_theme = window_theme(settings);
    let mut last = LAST_APPLIED.lock();
    let prev = *last;
    let theme_changed = force || prev.is_none_or(|(t, _)| t != next_theme);
    if theme_changed {
        let _ = window.set_theme(next_theme);
    }

    #[cfg(target_os = "macos")]
    let next_vibrancy = {
        let system_dark = matches!(window.theme(), Ok(Theme::Dark));
        let appearance_dark = appearance_is_dark(settings, system_dark);
        let enabled = vibrancy_enabled(settings, appearance_dark);
        let vibrancy_changed =
            force || (theme_changed && enabled) || prev.is_none_or(|(_, v)| v != enabled);
        if vibrancy_changed {
            apply_macos_vibrancy(window, enabled);
        }
        if theme_changed || vibrancy_changed {
            crate::macos::window::reapply_traffic_lights(window);
        }
        enabled
    };

    #[cfg(not(target_os = "macos"))]
    let next_vibrancy = false;

    *last = Some((next_theme, next_vibrancy));
}

pub fn apply_to_window(window: &WebviewWindow, settings: &AppSettings) {
    apply_to_window_inner(window, settings, true);
}

pub fn apply_to_app(app: &AppHandle, settings: &AppSettings) {
    if let Some(window) = app.get_webview_window("main") {
        apply_to_window_inner(&window, settings, false);
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_vibrancy(window: &WebviewWindow, enabled: bool) {
    use window_vibrancy::{apply_vibrancy, clear_vibrancy, NSVisualEffectMaterial};
    let _ = clear_vibrancy(window);
    if enabled {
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
        assert_eq!(vibrancy_enabled(&settings, true), cfg!(target_os = "macos"));
        settings.vibrancy = "auto".into();
        settings.appearance_mode = "light".into();
        assert!(!appearance_is_dark(&settings, true));
        assert_eq!(effective_theme_id(&settings, false), "native");
        assert_eq!(
            vibrancy_enabled(&settings, false),
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn boot_script_matches_platform_vibrancy_support() {
        let script = boot_script(&AppSettings::default(), None);
        let expected = format!("var vibrancySupported = {};", cfg!(target_os = "macos"));
        assert!(script.contains(&expected));
        let expected_platform = if cfg!(target_os = "macos") {
            r#"root.dataset.platform = "macos";"#
        } else {
            r#"root.dataset.platform = "other";"#
        };
        assert!(script.contains(expected_platform));
    }

    #[test]
    fn boot_script_with_chrome_injects_traffic_light_end() {
        let script = boot_script(&AppSettings::default(), Some(77.0));
        assert!(script.contains(r#"root.style.setProperty("--traffic-light-end", "77px");"#));
    }
}
