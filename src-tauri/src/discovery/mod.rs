pub mod profiles;

use serde::Serialize;
use serde_yaml::Value;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredBackend {
    pub name: String,
    pub source: String,
    pub controller_url: String,
    pub socket_path: Option<String>,
    #[serde(skip)]
    pub secret: String,
    pub reachable: bool,
    pub unix_only: bool,
}

fn candidate_yaml_files() -> Vec<(&'static str, PathBuf)> {
    let mut list = Vec::new();
    let home = match env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
        Ok(h) => PathBuf::from(h),
        Err(_) => return list,
    };

    #[cfg(target_os = "macos")]
    {
        let app_sup = home.join("Library/Application Support");
        list.push((
            "Clash Verge Rev",
            app_sup.join("io.github.clash-verge-rev.clash-verge-rev/clash-verge.yaml"),
        ));
        list.push(("Clash Party", app_sup.join("mihomo-party/work/config.yaml")));
        list.push(("FlClash", app_sup.join("com.follow.clash/config.yaml")));
        list.push(("Stash", app_sup.join("ws.stash.app.mac/config.yaml")));
    }

    list.push(("Mihomo CLI", home.join(".config/mihomo/config.yaml")));
    list.push(("Clash Config", home.join(".config/clash/config.yaml")));
    list
}

fn normalize_controller_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(port) = trimmed.strip_prefix(':') {
        format!("http://127.0.0.1:{port}")
    } else if let Some(rest) = trimmed.strip_prefix("0.0.0.0:") {
        format!("http://127.0.0.1:{rest}")
    } else {
        format!("http://{trimmed}")
    }
}

async fn check_http_reachable(client: &reqwest::Client, base_url: &str, secret: &str) -> bool {
    if base_url.is_empty() {
        return false;
    }
    let url = format!("{}/version", base_url.trim_end_matches('/'));
    let mut req = client.get(url);
    if !secret.is_empty() {
        req = req.bearer_auth(secret);
    }
    matches!(req.send().await, Ok(resp) if resp.status().is_success())
}

pub async fn discover_local_backends() -> Result<Vec<DiscoveredBackend>, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(650))
        .build()
        .map_err(|_| "controller_client")?;

    let mut results = Vec::new();
    let mut seen_urls = Vec::new();

    for (client_name, path) in candidate_yaml_files() {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(yaml) = serde_yaml::from_str::<Value>(&content) else {
            continue;
        };

        let controller_raw = yaml
            .get("external-controller")
            .and_then(Value::as_str)
            .unwrap_or("");
        let unix_sock = yaml
            .get("external-controller-unix")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        let secret = yaml
            .get("secret")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let controller_url = normalize_controller_url(controller_raw);
        if controller_url.is_empty() && unix_sock.is_none() {
            continue;
        }

        let unix_only = controller_url.is_empty() && unix_sock.is_some();
        let reachable = if !controller_url.is_empty() {
            check_http_reachable(&client, &controller_url, &secret).await
        } else {
            false
        };

        if !controller_url.is_empty() {
            seen_urls.push(controller_url.clone());
        }

        results.push(DiscoveredBackend {
            name: client_name.to_string(),
            source: path.display().to_string(),
            controller_url,
            socket_path: unix_sock,
            secret,
            reachable,
            unix_only,
        });
    }

    for (label, port) in [("本地默认端口 9090", 9090), ("本地端口 9097", 9097)] {
        let url = format!("http://127.0.0.1:{port}");
        if seen_urls.contains(&url) {
            continue;
        }
        let reachable = check_http_reachable(&client, &url, "").await;
        if reachable {
            results.push(DiscoveredBackend {
                name: label.to_string(),
                source: "端口扫描".to_string(),
                controller_url: url,
                socket_path: None,
                secret: String::new(),
                reachable: true,
                unix_only: false,
            });
        }
    }

    Ok(results)
}
