use crate::mihomo::models::{SubscriptionCardDto, SubscriptionInfoDto};
use serde::Deserialize;
use std::env;
use std::fs;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use url::Url;

const CLASH_VERGE_BUNDLE_DIR: &str = "io.github.clash-verge-rev.clash-verge-rev";

#[derive(Debug, Default, Deserialize)]
struct RawProfilesFile {
    #[serde(default)]
    current: Option<String>,
    #[serde(default)]
    items: Vec<RawProfileItem>,
}

#[derive(Debug, Default, Deserialize)]
struct RawProfileItem {
    #[serde(default)]
    uid: String,
    #[serde(default, rename = "type")]
    item_type: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    updated: Option<i64>,
    #[serde(default)]
    extra: Option<RawProfileExtra>,
    #[serde(default)]
    option: Option<RawProfileOption>,
}

#[derive(Debug, Default, Deserialize)]
struct RawProfileExtra {
    #[serde(default)]
    upload: u64,
    #[serde(default)]
    download: u64,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    expire: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct RawProfileOption {
    #[serde(default)]
    with_proxy: Option<bool>,
    #[serde(default)]
    self_proxy: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct LocalRemoteProfile {
    pub card: SubscriptionCardDto,
    pub url: String,
    pub prefer_proxy: bool,
}

fn clash_verge_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = env::var("HOME").ok()?;
        Some(
            PathBuf::from(home)
                .join("Library/Application Support")
                .join(CLASH_VERGE_BUNDLE_DIR),
        )
    }

    #[cfg(target_os = "windows")]
    {
        let appdata = env::var("APPDATA").ok()?;
        Some(PathBuf::from(appdata).join(CLASH_VERGE_BUNDLE_DIR))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return Some(PathBuf::from(xdg).join(CLASH_VERGE_BUNDLE_DIR));
            }
        }
        let home = env::var("HOME").ok()?;
        Some(
            PathBuf::from(home)
                .join(".local/share")
                .join(CLASH_VERGE_BUNDLE_DIR),
        )
    }
}

pub fn clash_verge_profiles_path() -> Option<PathBuf> {
    clash_verge_data_dir().map(|dir| dir.join("profiles.yaml"))
}

pub fn detect_clash_client_app() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if Path::new("/Applications/Clash Verge.app").exists()
            || Path::new("/Applications/Clash Verge Rev.app").exists()
            || clash_verge_data_dir().is_some_and(|p| p.exists())
        {
            return Some("Clash Verge".to_string());
        }
        if Path::new("/Applications/Mihomo Party.app").exists()
            || Path::new("/Applications/Clash Party.app").exists()
        {
            return Some("Clash Party".to_string());
        }
        if Path::new("/Applications/FlClash.app").exists() {
            return Some("FlClash".to_string());
        }
        if Path::new("/Applications/Stash.app").exists() {
            return Some("Stash".to_string());
        }
        None
    }

    #[cfg(not(target_os = "macos"))]
    {
        if clash_verge_data_dir().is_some_and(|p| p.exists()) {
            return Some("Clash Verge".to_string());
        }
        None
    }
}

pub fn read_clash_verge_remote_profiles() -> Vec<LocalRemoteProfile> {
    let Some(path) = clash_verge_profiles_path() else {
        return Vec::new();
    };
    let Ok(content) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_clash_verge_profiles_yaml(&content)
}

pub fn parse_clash_verge_profiles_yaml(content: &str) -> Vec<LocalRemoteProfile> {
    let Ok(parsed) = serde_yaml::from_str::<RawProfilesFile>(content) else {
        return Vec::new();
    };
    let current_uid = parsed.current.as_deref();

    let mut profiles: Vec<LocalRemoteProfile> = parsed
        .items
        .into_iter()
        .filter(|item| {
            item.item_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("remote"))
                && !item.uid.trim().is_empty()
        })
        .map(|item| {
            let is_active = current_uid.is_some_and(|cur| cur == item.uid);
            let name = item
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| item.uid.clone());
            let updated_at = item.updated.filter(|&ts| ts > 0);
            let subscription_info = item.extra.and_then(|ex| {
                let expire = ex.expire.filter(|&ts| ts > 0);
                if ex.total == 0 && ex.upload == 0 && ex.download == 0 && expire.is_none() {
                    None
                } else {
                    Some(SubscriptionInfoDto {
                        upload: ex.upload,
                        download: ex.download,
                        total: ex.total,
                        expire,
                    })
                }
            });
            let prefer_proxy = item.option.as_ref().is_some_and(|opt| {
                opt.with_proxy.unwrap_or(false) || opt.self_proxy.unwrap_or(false)
            });

            LocalRemoteProfile {
                card: SubscriptionCardDto {
                    id: item.uid,
                    name,
                    source: "clash_verge_profile".to_string(),
                    is_active,
                    can_native_update: false,
                    updated_at,
                    node_count: None,
                    subscription_info,
                },
                url: item.url.unwrap_or_default(),
                prefer_proxy,
            }
        })
        .collect();

    // Always place the currently active subscription first
    profiles.sort_by_key(|p| std::cmp::Reverse(p.card.is_active));
    profiles
}

pub fn parse_subscription_userinfo_header(raw: &str) -> Option<SubscriptionInfoDto> {
    let mut upload = 0u64;
    let mut download = 0u64;
    let mut total = 0u64;
    let mut expire: Option<i64> = None;
    let mut matched_any = false;

    for part in raw.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val_str = v.trim();
        let parse_u64 = |s: &str| -> Option<u64> {
            s.parse::<u64>().ok().or_else(|| {
                s.parse::<f64>()
                    .ok()
                    .filter(|f| *f >= 0.0)
                    .map(|f| f as u64)
            })
        };
        let parse_i64 = |s: &str| -> Option<i64> {
            s.parse::<i64>()
                .ok()
                .or_else(|| s.parse::<f64>().ok().map(|f| f as i64))
        };

        match key.as_str() {
            "upload" => {
                if let Some(n) = parse_u64(val_str) {
                    upload = n;
                    matched_any = true;
                }
            }
            "download" => {
                if let Some(n) = parse_u64(val_str) {
                    download = n;
                    matched_any = true;
                }
            }
            "total" => {
                if let Some(n) = parse_u64(val_str) {
                    total = n;
                    matched_any = true;
                }
            }
            "expire" => {
                if let Some(n) = parse_i64(val_str) {
                    expire = (n > 0).then_some(n);
                    matched_any = true;
                }
            }
            _ => {}
        }
    }

    matched_any.then_some(SubscriptionInfoDto {
        upload,
        download,
        total,
        expire,
    })
}

async fn probe_userinfo_once(
    url: &str,
    proxy_port: Option<u16>,
) -> Result<Option<SubscriptionInfoDto>, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("clash.meta");

    builder = match proxy_port {
        Some(port) => {
            let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))
                .map_err(|e| e.to_string())?;
            builder.proxy(proxy)
        }
        None => builder.no_proxy(),
    };

    let client = builder.build().map_err(|e| e.to_string())?;
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }

    let info = resp
        .headers()
        .get("subscription-userinfo")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_subscription_userinfo_header);

    // Drop response immediately without downloading the YAML payload body
    drop(resp);
    Ok(info)
}

pub async fn fetch_subscription_userinfo(
    raw_url: &str,
    prefer_proxy: bool,
    local_proxy_port: Option<u16>,
) -> Result<Option<SubscriptionInfoDto>, String> {
    let trimmed = raw_url.trim();
    let parsed = Url::parse(trimmed).map_err(|_| "无效的订阅链接".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("订阅链接必须为 http:// 或 https://".to_string());
    }

    let attempts: Vec<Option<u16>> = match (prefer_proxy, local_proxy_port.filter(|&p| p > 0)) {
        (true, Some(port)) => vec![Some(port), None],
        (false, Some(port)) => vec![None, Some(port)],
        (_, None) => vec![None],
    };

    let mut last_err: Option<String> = None;
    let mut saw_ok_without_header = false;
    for proxy_opt in attempts {
        match probe_userinfo_once(trimmed, proxy_opt).await {
            Ok(Some(info)) => return Ok(Some(info)),
            Ok(None) => {
                // Direct fetch may hit an ISP/CDN error page returning HTTP 200 without
                // subscription-userinfo; continue trying remaining proxy fallback attempts.
                saw_ok_without_header = true;
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    if saw_ok_without_header {
        return Ok(None);
    }

    Err(last_err.unwrap_or_else(|| "无法获取订阅流量信息".to_string()))
}

pub fn launch_clash_client(client_name: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;

        let candidates: &[&str] = match client_name.trim() {
            "Clash Verge" | "Clash Verge Rev" => &["Clash Verge", "Clash Verge Rev"],
            "Clash Party" | "Mihomo Party" => &["Clash Party", "Mihomo Party"],
            "FlClash" => &["FlClash"],
            "Stash" => &["Stash"],
            _ => return Err("不支持的客户端名称".to_string()),
        };

        for app_name in candidates {
            let app_bundle = format!("/Applications/{app_name}.app");
            if Path::new(&app_bundle).exists() {
                Command::new("open")
                    .args(["-a", app_name])
                    .spawn()
                    .map_err(|e| format!("无法打开 {app_name}: {e}"))?;
                return Ok(());
            }
        }

        // Fall back to LaunchServices lookup for apps installed outside /Applications
        let primary = candidates[0];
        Command::new("open")
            .args(["-a", primary])
            .spawn()
            .map_err(|e| format!("无法打开 {primary}: {e}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = client_name;
        Err("当前平台暂不支持快捷唤起桌面客户端".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_clash_verge_profiles_yaml, parse_subscription_userinfo_header};

    #[test]
    fn parses_subscription_userinfo_header() {
        let info = parse_subscription_userinfo_header(
            "upload=1024; download=2048; total=1048576; expire=1800000000",
        )
        .expect("should parse header");
        assert_eq!(info.upload, 1024);
        assert_eq!(info.download, 2048);
        assert_eq!(info.total, 1048576);
        assert_eq!(info.expire, Some(1800000000));

        let unlimited =
            parse_subscription_userinfo_header("upload=0; download=500; total=1000; expire=0")
                .expect("should parse unlimited");
        assert_eq!(unlimited.expire, None);
    }

    #[test]
    fn parses_clash_verge_profiles_yaml() {
        let yaml = r#"
current: R2
items:
  - uid: Merge
    type: merge
    name: Global Merge
  - uid: R1
    type: remote
    name: Backup Sub
    url: https://example.com/sub1
    updated: 1700000000
    extra:
      upload: 100
      download: 200
      total: 1000
      expire: 0
  - uid: R2
    type: remote
    name: Primary Sub
    url: https://example.com/sub2
    updated: 1710000000
    extra:
      upload: 500
      download: 1500
      total: 10000
      expire: 1900000000
    option:
      with_proxy: true
"#;
        let profiles = parse_clash_verge_profiles_yaml(yaml);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].card.id, "R2");
        assert!(profiles[0].card.is_active);
        assert!(profiles[0].prefer_proxy);
        assert_eq!(
            profiles[0]
                .card
                .subscription_info
                .as_ref()
                .and_then(|s| s.expire),
            Some(1900000000)
        );
        assert_eq!(profiles[1].card.id, "R1");
        assert!(!profiles[1].card.is_active);
        assert_eq!(
            profiles[1]
                .card
                .subscription_info
                .as_ref()
                .and_then(|s| s.expire),
            None
        );
    }
}
