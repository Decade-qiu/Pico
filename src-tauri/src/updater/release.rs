//! Only the official, public "latest" redirect can nominate a release. Never
//! follow a URL supplied by a WebView, or fall back to a different target.
use super::{Error, Result};
use reqwest::{redirect::Policy, Client, StatusCode};
use semver::Version;
use serde_json::Value;
use std::time::Duration;
use url::Url;

pub const RELEASES: &str = "https://github.com/Decade-qiu/Pico/releases";
pub const MANIFEST: &str =
    "https://github.com/Decade-qiu/Pico/releases/latest/download/latest.json";
const MAX_MANIFEST: u64 = 256 * 1024;
const MAX_PACKAGE: u64 = 192 * 1024 * 1024;

pub fn stable(version: &str) -> Option<Version> {
    Version::parse(version)
        .ok()
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
}

fn github(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && match url.host_str() {
            Some("github.com") => url
                .path()
                .starts_with("/Decade-qiu/Pico/releases/download/"),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com") => true,
            _ => false,
        }
}

pub fn client() -> Result<Client> {
    Client::builder()
        .user_agent(concat!("Pico/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .no_gzip()
        .no_deflate()
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() <= 4 && github(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| Error::Network)
}

pub async fn fetch(
    client: &Client,
    url: &str,
    size: Option<u64>,
    mut progress: impl FnMut(u64),
) -> Result<Vec<u8>> {
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(if size.is_some() { 600 } else { 20 }))
        .send()
        .await
        .map_err(|_| Error::Network)?;
    match response.status() {
        StatusCode::OK => (),
        status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
            return Err(Error::Network)
        }
        _ => return Err(Error::Manifest),
    }
    let bound = size.unwrap_or(MAX_MANIFEST);
    if response
        .content_length()
        .is_some_and(|n| n > bound || size.is_some_and(|s| s != n))
    {
        return Err(Error::Manifest);
    }
    let mut bytes = Vec::with_capacity(bound as usize);
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Network)? {
        if bytes.len() + chunk.len() > bound as usize {
            return Err(Error::Manifest);
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64);
    }
    if size.is_some_and(|s| s != bytes.len() as u64) {
        return Err(Error::Network);
    }
    Ok(bytes)
}

pub struct Release {
    pub version: String,
    pub notes: String,
    #[cfg(target_os = "macos")]
    pub manifest: Value,
}

pub fn select(bytes: &[u8], current: &Version) -> Result<Option<Release>> {
    let manifest: Value = serde_json::from_slice(bytes).map_err(|_| Error::Manifest)?;
    let version = manifest["version"]
        .as_str()
        .and_then(stable)
        .ok_or(Error::Manifest)?;
    for flag in ["draft", "prerelease"] {
        if manifest.get(flag).is_some_and(|v| v != false) {
            return Err(Error::Manifest);
        }
    }
    if version <= *current {
        return Ok(None);
    }
    // Validate the complete signed release set, including the other Mac.
    for (target, suffix) in [
        ("darwin-aarch64", "aarch64.app.tar.gz"),
        ("darwin-x86_64", "x86_64.app.tar.gz"),
        ("windows-x86_64", "x64-setup.exe"),
        ("linux-x86_64", "amd64.AppImage"),
    ] {
        let asset = &manifest["platforms"][target];
        let expected = format!("{RELEASES}/download/v{version}/Pico_{version}_{suffix}");
        if asset["url"] != expected || !matches!(asset["size"].as_u64(), Some(1..=MAX_PACKAGE)) {
            return Err(Error::Manifest);
        }
        if !asset["signature"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty() && s.len() <= 2048)
        {
            return Err(Error::Signature);
        }
    }
    let notes = manifest["notes"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(8192)
        .collect();
    Ok(Some(Release {
        version: version.to_string(),
        notes,
        #[cfg(target_os = "macos")]
        manifest,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        let mut manifest = json!({"version":"27.101.10","notes":"test","platforms":{}});
        for (target, suffix) in [
            ("darwin-aarch64", "aarch64.app.tar.gz"),
            ("darwin-x86_64", "x86_64.app.tar.gz"),
            ("windows-x86_64", "x64-setup.exe"),
            ("linux-x86_64", "amd64.AppImage"),
        ] {
            manifest["platforms"][target] = json!({
                "url": format!("{RELEASES}/download/v27.101.10/Pico_27.101.10_{suffix}"),
                "signature":"signed", "size": 42,
            });
        }
        manifest
    }

    #[test]
    fn only_newer_complete_official_stable_releases() {
        let parse = |m: &Value, current: &str| {
            select(&serde_json::to_vec(m).unwrap(), &stable(current).unwrap())
        };
        let valid = sample();
        let release = parse(&valid, "27.101.9").unwrap().unwrap();
        assert_eq!(release.version, "27.101.10");
        assert_eq!(release.notes, "test");
        for current in ["27.101.10", "27.101.11", "28.1.1"] {
            assert!(parse(&valid, current).unwrap().is_none());
        }
        for (pointer, bad) in [
            ("/version", json!("27.101.10-rc.1")),
            ("/version", json!("27.101.10+draft")),
            ("/platforms/darwin-x86_64", Value::Null),
            ("/platforms/linux-x86_64/size", json!(MAX_PACKAGE + 1)),
            (
                "/platforms/darwin-aarch64/url",
                valid["platforms"]["darwin-x86_64"]["url"].clone(),
            ),
            (
                "/platforms/windows-x86_64/url",
                json!("https://github.com/other/Pico/download/Pico.exe"),
            ),
            ("/platforms/darwin-aarch64/signature", json!(" ")),
        ] {
            let mut changed = valid.clone();
            *changed.pointer_mut(pointer).unwrap() = bad;
            assert!(parse(&changed, "26.12.1").is_err());
        }
        for flag in ["draft", "prerelease"] {
            let mut changed = valid.clone();
            changed[flag] = true.into();
            assert!(parse(&changed, "26.12.1").is_err());
        }
    }

    #[test]
    fn redirects_stay_on_the_official_https_delivery_path() {
        for url in [
            "http://github.com/Decade-qiu/Pico/releases/download/v1.0.0/file",
            "https://github.com/someone/Pico/releases/download/v1.0.0/file",
            "https://github.com.evil.example/Decade-qiu/Pico/releases/download/",
            "https://user@release-assets.githubusercontent.com/file",
            "https://release-assets.githubusercontent.com:8000/file",
            "file:///tmp/latest.json",
        ] {
            assert!(!github(&url.parse().unwrap()));
        }
        assert!(github(
            &"https://release-assets.githubusercontent.com/path?token=abc"
                .parse()
                .unwrap()
        ));
    }

    #[tokio::test]
    async fn interrupted_download_never_returns_partial_bytes() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\n\r\npartial")
                .await
                .unwrap();
        });
        let local = Client::builder().no_proxy().build().unwrap();
        assert_eq!(
            fetch(&local, &url, Some(16), |_| {}).await,
            Err(Error::Network)
        );
        assert_eq!(
            fetch(&client().unwrap(), &url, None, |_| {}).await,
            Err(Error::Network)
        );
    }
}
