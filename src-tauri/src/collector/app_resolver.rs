use std::path::Path;

#[cfg(target_os = "macos")]
use std::{fs, path::PathBuf, process::Command};

#[derive(Debug, Clone)]
pub struct ResolvedApp {
    pub app_key: String,
    pub display_name: String,
    pub bundle_id: Option<String>,
    pub bundle_path: Option<String>,
}

#[cfg(target_os = "macos")]
fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("v2_{hash:016x}.png")
}

/// Map common macOS system networking daemons to clear user-facing labels.
fn map_macos_daemon(proc_name: &str) -> Option<(&'static str, &'static str)> {
    match proc_name {
        "com.apple.WebKit.Networking" => Some(("macos.webkit", "Safari / WebKit")),
        "nsurlsessiond" => Some(("macos.nsurlsessiond", "macOS 系统后台传输")),
        "cloudd" => Some(("macos.icloud", "iCloud 同步服务")),
        "apsd" => Some(("macos.apns", "Apple 推送服务 (APNs)")),
        "softwareupdated" => Some(("macos.softwareupdate", "macOS 软件更新")),
        "mDNSResponder" => Some(("macos.mdns", "macOS DNS / Bonjour")),
        "trustd" => Some(("macos.trustd", "macOS 证书校验 (trustd)")),
        _ => None,
    }
}

/// Locate the OUTERMOST `.app` bundle from a process path so helper processes
/// (e.g. `.../Google Chrome.app/.../Helpers/Google Chrome Helper.app/...`)
/// collapse cleanly into the host application (`/Applications/Google Chrome.app`).
fn find_outermost_app_bundle(process_path: &str) -> Option<(&str, &str)> {
    let idx = process_path.find(".app/")?;
    let bundle_path = &process_path[..idx + 4];
    let file_stem = Path::new(bundle_path)
        .file_stem()
        .and_then(|s| s.to_str())?;
    Some((bundle_path, file_stem))
}

#[cfg(target_os = "macos")]
fn read_plist_string(plist_path: &Path, key: &str) -> Option<String> {
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(plist_path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(target_os = "macos")]
fn find_bundle_icns(bundle_path: &Path) -> Option<PathBuf> {
    let resources_dir = bundle_path.join("Contents").join("Resources");
    let info_plist = bundle_path.join("Contents").join("Info.plist");

    // 1. Official Info.plist keys: CFBundleIconFile / CFBundleIconName
    for key in ["CFBundleIconFile", "CFBundleIconName"] {
        if let Some(icon_name) = read_plist_string(&info_plist, key) {
            let direct = resources_dir.join(&icon_name);
            if direct.is_file() {
                return Some(direct);
            }
            if !icon_name.ends_with(".icns") {
                let with_ext = resources_dir.join(format!("{icon_name}.icns"));
                if with_ext.is_file() {
                    return Some(with_ext);
                }
            }
        }
    }

    // 2. Match exact bundle name (e.g. Cursor.app -> Cursor.icns) or standard AppIcon names
    let mut candidates = Vec::new();
    if let Some(stem) = bundle_path.file_stem().and_then(|s| s.to_str()) {
        candidates.push(format!("{stem}.icns"));
    }
    candidates.extend(
        ["AppIcon.icns", "appicon.icns", "app.icns", "Electron.icns"]
            .into_iter()
            .map(ToString::to_string),
    );
    for name in candidates {
        let p = resources_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn extract_via_nsworkspace(bundle_path: &str, target_png: &Path) -> bool {
    const JXA_SCRIPT: &str = r#"
ObjC.import("AppKit");
ObjC.import("Foundation");
const env = $.NSProcessInfo.processInfo.environment;
const src = ObjC.unwrap(env.objectForKey("PICO_ICON_SRC"));
const dst = ObjC.unwrap(env.objectForKey("PICO_ICON_DST"));
if (src && dst) {
  const img = $.NSWorkspace.sharedWorkspace.iconForFile(src);
  if (img) {
    img.setSize($.NSMakeSize(128, 128));
    const rep = $.NSBitmapImageRep.alloc.initWithData(img.TIFFRepresentation);
    if (rep) {
      const png = rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $.NSDictionary.dictionary);
      if (png) { png.writeToFileAtomically(dst, true); }
    }
  }
}
"#;
    let status = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", JXA_SCRIPT])
        .env("PICO_ICON_SRC", bundle_path)
        .env("PICO_ICON_DST", target_png)
        .output();
    if !matches!(status, Ok(out) if out.status.success()) || !target_png.is_file() {
        return false;
    }
    let _ = Command::new("/usr/bin/sips")
        .args(["-s", "format", "png", "-Z", "64"])
        .arg(target_png)
        .arg("--out")
        .arg(target_png)
        .output();
    target_png.is_file()
}

#[cfg(target_os = "macos")]
pub fn extract_app_icon_sync(bundle_path: &str, icons_dir: &Path) -> Option<String> {
    let cache_name = fnv1a_hex(bundle_path);
    let target_png = icons_dir.join(&cache_name);
    if target_png.exists() {
        return Some(cache_name);
    }

    let bundle = Path::new(bundle_path);
    if !bundle.exists() {
        return None;
    }

    let _ = fs::create_dir_all(icons_dir);

    if let Some(icns) = find_bundle_icns(bundle) {
        let status = Command::new("/usr/bin/sips")
            .args(["-s", "format", "png", "-Z", "64"])
            .arg(&icns)
            .arg("--out")
            .arg(&target_png)
            .output();
        if matches!(status, Ok(out) if out.status.success()) && target_png.exists() {
            return Some(cache_name);
        }
    }

    // Fallback for modern macOS apps whose icons live inside Assets.car (e.g. Safari, Notes)
    if extract_via_nsworkspace(bundle_path, &target_png) {
        Some(cache_name)
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
pub fn extract_app_icon_sync(_bundle_path: &str, _icons_dir: &Path) -> Option<String> {
    None
}

/// Pure in-memory host app path resolution (zero disk I/O).
/// Icon extraction is performed asynchronously in a background blocking task only once per new bundle.
pub fn resolve_host_app_meta(process: &str, process_path: &str) -> ResolvedApp {
    let proc_trimmed = process.trim();
    let path_trimmed = process_path.trim();

    if let Some((bundle_path, bundle_name)) = find_outermost_app_bundle(path_trimmed) {
        return ResolvedApp {
            app_key: bundle_path.to_string(),
            display_name: bundle_name.to_string(),
            bundle_id: None,
            bundle_path: Some(bundle_path.to_string()),
        };
    }

    let raw_name = if !proc_trimmed.is_empty() {
        proc_trimmed
    } else if !path_trimmed.is_empty() {
        Path::new(path_trimmed)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown")
    } else {
        "System / Unknown"
    };

    if let Some((daemon_key, friendly)) = map_macos_daemon(raw_name) {
        let mapped_bundle = if daemon_key == "macos.webkit" {
            Some("/Applications/Safari.app".to_string())
        } else if path_trimmed.is_empty() {
            None
        } else {
            Some(path_trimmed.to_string())
        };
        return ResolvedApp {
            app_key: daemon_key.to_string(),
            display_name: friendly.to_string(),
            bundle_id: None,
            bundle_path: mapped_bundle,
        };
    }

    ResolvedApp {
        app_key: raw_name.to_ascii_lowercase(),
        display_name: raw_name.to_string(),
        bundle_id: None,
        bundle_path: if path_trimmed.is_empty() {
            None
        } else {
            Some(path_trimmed.to_string())
        },
    }
}
