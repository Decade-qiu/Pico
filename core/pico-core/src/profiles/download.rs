use super::{DownloadPolicy, Result};
use crate::core_manager::profile::{decode_subscription, LIMIT};
use crate::mihomo::models::SubscriptionInfoDto;
use reqwest::header::HeaderMap;
use std::time::Duration;
use url::Url;

#[derive(Clone, Debug, Default)]
pub struct DownloadMeta {
    pub bytes: Vec<u8>,
    pub quota: Option<SubscriptionInfoDto>,
    pub suggested_name: Option<String>,
    pub server_interval_min: Option<u32>,
}

#[derive(Clone)]
pub enum ProxyRoute {
    Direct,
    Http(Url),
}

pub fn hours_to_minutes(hours: u64) -> Option<u32> {
    if hours == 0 || hours > 24 * 30 {
        return None;
    }
    u32::try_from(hours.checked_mul(60)?).ok()
}

pub fn parse_update_interval_header(raw: &str) -> Option<u32> {
    hours_to_minutes(raw.trim().parse().ok()?)
}

fn filename_from_disposition(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let marker = if lower.contains("filename*=") {
        "filename*="
    } else if lower.contains("filename=") {
        "filename="
    } else {
        return None;
    };
    let start = lower.find(marker)? + marker.len();
    let tail = raw[start..].trim_start();
    let mut value = if let Some(quoted) = tail.strip_prefix('"') {
        quoted.split('"').next()?.to_owned()
    } else {
        tail.split(';').next()?.trim().to_owned()
    };
    if let Some(rest) = value
        .strip_prefix("UTF-8''")
        .or_else(|| value.strip_prefix("utf-8''"))
    {
        value = urlencoding_decode(rest);
    }
    let name = value
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&value)
        .trim()
        .trim_end_matches(".yaml")
        .trim_end_matches(".yml")
        .to_owned();
    (!name.is_empty() && name.len() <= 128).then_some(name)
}

fn urlencoding_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(v) = input
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(any(target_os = "macos", test))]
fn parse_scutil_proxy(text: &str) -> Option<(String, u16)> {
    let mut http_on = false;
    let mut https_on = false;
    let mut host = None;
    let mut port = None;
    let mut https_host = None;
    let mut https_port = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "HTTPEnable" => http_on = value == "1",
            "HTTPSEnable" => https_on = value == "1",
            "HTTPProxy" => host = Some(value.to_owned()),
            "HTTPPort" => port = value.parse().ok(),
            "HTTPSProxy" => https_host = Some(value.to_owned()),
            "HTTPSPort" => https_port = value.parse().ok(),
            _ => {}
        }
    }
    if http_on {
        if let (Some(host), Some(port)) = (host, port) {
            if !host.is_empty() && port > 0 {
                return Some((host, port));
            }
        }
    }
    if https_on {
        if let (Some(host), Some(port)) = (https_host, https_port) {
            if !host.is_empty() && port > 0 {
                return Some((host, port));
            }
        }
    }
    None
}

fn proxy_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host() && url.port() != Some(0))
        .then_some(url)
}

fn env_http_proxy() -> Option<Url> {
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        let Ok(raw) = std::env::var(key) else {
            continue;
        };
        if let Some(url) = proxy_url(&raw) {
            return Some(url);
        }
    }
    None
}

async fn read_system_proxy() -> Result<Url> {
    if let Some(found) = env_http_proxy() {
        return Ok(found);
    }
    #[cfg(target_os = "macos")]
    {
        let output = tokio::process::Command::new("/usr/sbin/scutil")
            .arg("--proxy")
            .output()
            .await
            .map_err(|_| "system_proxy_unavailable")?;
        if output.status.success() {
            if let Some((host, port)) = parse_scutil_proxy(&String::from_utf8_lossy(&output.stdout))
            {
                let mut url =
                    Url::parse("http://localhost").map_err(|_| "system_proxy_unavailable")?;
                url.set_host(Some(&host))
                    .map_err(|_| "system_proxy_unavailable")?;
                url.set_port(Some(port))
                    .map_err(|_| "system_proxy_unavailable")?;
                return Ok(url);
            }
        }
    }
    Err("system_proxy_unavailable".into())
}

pub async fn resolve_route(policy: DownloadPolicy, pico_port: Option<u16>) -> Result<ProxyRoute> {
    match policy {
        DownloadPolicy::Direct => Ok(ProxyRoute::Direct),
        DownloadPolicy::Pico => {
            let port = pico_port
                .filter(|p| *p > 0)
                .ok_or("pico_proxy_unavailable")?;
            proxy_url(&format!("http://127.0.0.1:{port}"))
                .map(ProxyRoute::Http)
                .ok_or_else(|| "pico_proxy_unavailable".into())
        }
        DownloadPolicy::System => read_system_proxy().await.map(ProxyRoute::Http),
    }
}

fn client(route: &ProxyRoute) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .user_agent("clash.meta")
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let next = attempt.url();
            let downgrade = attempt
                .previous()
                .last()
                .is_some_and(|prev| prev.scheme() == "https" && next.scheme() != "https");
            if attempt.previous().len() > 3
                || downgrade
                || !next.username().is_empty()
                || next.password().is_some()
            {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }));
    builder = match route {
        ProxyRoute::Direct => builder.no_proxy(),
        ProxyRoute::Http(url) => {
            let proxy = reqwest::Proxy::all(url.clone()).map_err(|_| "download")?;
            builder.proxy(proxy)
        }
    };
    builder.build().map_err(|_| "download".into())
}

fn header_by_suffix<'a>(headers: &'a HeaderMap, suffix: &str) -> Option<&'a str> {
    headers
        .get(suffix)
        .or_else(|| headers.get(format!("x-amz-meta-{suffix}")))?
        .to_str()
        .ok()
}

pub async fn fetch(url: &str, route: ProxyRoute) -> Result<DownloadMeta> {
    let url = Url::parse(url.trim()).map_err(|_| "invalid_url")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("invalid_url".into());
    }
    let client = client(&route)?;
    let mut resp = client.get(url).send().await.map_err(|_| match route {
        ProxyRoute::Direct => "download",
        ProxyRoute::Http(_) => "proxy_download",
    })?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n > LIMIT as u64) {
        return Err("download".into());
    }
    let quota = header_by_suffix(resp.headers(), "subscription-userinfo")
        .and_then(parse_subscription_userinfo_header);
    let server_interval_min = header_by_suffix(resp.headers(), "profile-update-interval")
        .and_then(parse_update_interval_header);
    let suggested_name = header_by_suffix(resp.headers(), "content-disposition")
        .and_then(filename_from_disposition)
        .or_else(|| {
            header_by_suffix(resp.headers(), "profile-title")
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .map(str::to_owned)
        });
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "download")? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err("too_large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let bytes = decode_subscription(&bytes)?;
    Ok(DownloadMeta {
        bytes,
        quota,
        suggested_name,
        server_interval_min,
    })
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

#[cfg(test)]
mod tests {
    use super::*;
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
    fn profile_update_interval_hours_become_minutes() {
        assert_eq!(parse_update_interval_header("2"), Some(120));
        assert_eq!(parse_update_interval_header("0"), None);
        assert_eq!(parse_update_interval_header("9999"), None);
    }

    #[test]
    fn explicit_proxy_keeps_https_and_user_information() {
        let raw = "https://example@proxy.test";
        assert_eq!(proxy_url(raw).unwrap().as_str(), format!("{raw}/"));
        assert!(proxy_url("http://proxy.test:0").is_none());
        assert!(proxy_url("file:///proxy").is_none());
        assert_eq!(urlencoding_decode("%中%20test"), "%中 test");
    }

    #[test]
    fn scutil_proxy_requires_enabled_http_or_https() {
        let text = "HTTPEnable : 1\nHTTPProxy : 127.0.0.1\nHTTPPort : 7890\nHTTPSEnable : 0\n";
        assert_eq!(parse_scutil_proxy(text), Some(("127.0.0.1".into(), 7890)));
        assert_eq!(
            parse_scutil_proxy("HTTPEnable : 0\nHTTPSEnable : 0\n"),
            None
        );
    }

    #[test]
    fn download_urls_must_be_direct_http() {
        for raw in [
            "clash://install-config?url=https%3A%2F%2Fexample.test%2Fsub",
            "sub://install?url=https://example.test/sub",
            "file:///tmp/sub.yaml",
        ] {
            let parsed = Url::parse(raw).unwrap();
            assert!(!matches!(parsed.scheme(), "http" | "https") || !parsed.has_host());
        }
        assert!(Url::parse("https://example.test/sub").unwrap().has_host());
    }

    #[test]
    fn only_recognized_headers_control_the_schedule_and_name() {
        let mut headers = HeaderMap::new();
        headers.insert("unrelated-profile-update-interval", "30".parse().unwrap());
        assert_eq!(header_by_suffix(&headers, "profile-update-interval"), None);
        headers.insert("x-amz-meta-profile-update-interval", "5".parse().unwrap());
        headers.insert("profile-update-interval", "2".parse().unwrap());
        assert_eq!(
            header_by_suffix(&headers, "profile-update-interval"),
            Some("2")
        );
        assert_eq!(
            filename_from_disposition("attachment; filename=demo.yaml; size=42").as_deref(),
            Some("demo")
        );
        assert_eq!(
            filename_from_disposition("attachment; filename*=UTF-8''Demo%20Profile.yaml")
                .as_deref(),
            Some("Demo Profile")
        );
    }
}
