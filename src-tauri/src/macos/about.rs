use tauri::AppHandle;

#[cfg(any(target_os = "macos", test))]
const ABOUT_ICON_PNG: &[u8] = include_bytes!("../../icons/128x128@2x.png");

fn about_description(is_en: bool) -> &'static str {
    if is_en {
        "Ultra-lightweight Clash / Mihomo traffic analytics"
    } else {
        "超轻量 Clash / Mihomo 流量分析工具"
    }
}

fn about_metadata(app: &AppHandle, is_en: bool) -> (String, String, &'static str) {
    let name = app
        .config()
        .product_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Pico".to_string());
    let version = app.package_info().version.to_string();
    (name, version, about_description(is_en))
}

#[cfg(target_os = "macos")]
extern "C" {
    fn pico_show_about(
        name: *const std::ffi::c_char,
        version: *const std::ffi::c_char,
        credits: *const std::ffi::c_char,
        icon_bytes: *const u8,
        icon_len: usize,
    );
}

#[cfg(target_os = "macos")]
pub fn show_about_panel(app: &AppHandle, is_en: bool) {
    use std::ffi::CString;

    let (name, version, credits) = about_metadata(app, is_en);
    let _ = app.run_on_main_thread(move || {
        let c_name = CString::new(name).unwrap_or_default();
        let c_version = CString::new(version).unwrap_or_default();
        let c_credits = CString::new(credits).unwrap_or_default();
        unsafe {
            pico_show_about(
                c_name.as_ptr(),
                c_version.as_ptr(),
                c_credits.as_ptr(),
                ABOUT_ICON_PNG.as_ptr(),
                ABOUT_ICON_PNG.len(),
            );
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn show_about_panel(app: &AppHandle, is_en: bool) {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

    if let Some(existing) = app.get_webview_window("about") {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return;
    }

    let (name, version, description) = about_metadata(app, is_en);
    let title = if is_en {
        format!("About {name}")
    } else {
        format!("关于 {name}")
    };
    let payload = serde_json::json!({
        "name": name,
        "version": version,
        "description": description,
        "lang": if is_en { "en" } else { "zh" },
    });
    let settings = app
        .try_state::<std::sync::Arc<crate::state::AppState>>()
        .map(|s| s.settings.read().clone())
        .unwrap_or_default();
    let init_script = format!(
        "{}\nwindow.__PICO_ABOUT__ = {};",
        crate::appearance::boot_script(&settings, None),
        payload
    );

    if let Ok(win) = WebviewWindowBuilder::new(
        app,
        "about",
        WebviewUrl::App("index.html?view=about".into()),
    )
    .title(title)
    .inner_size(320.0, 230.0)
    .resizable(false)
    .minimizable(false)
    .maximizable(false)
    .center()
    .initialization_script(init_script)
    .build()
    {
        crate::appearance::apply_to_window(&win, &settings);
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_about_icon_is_valid_png() {
        assert!(ABOUT_ICON_PNG.len() > 8);
        assert_eq!(&ABOUT_ICON_PNG[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn about_description_is_bilingual() {
        assert!(about_description(true).contains("Mihomo"));
        assert!(about_description(false).contains("Mihomo"));
        assert_ne!(about_description(true), about_description(false));
    }
}
