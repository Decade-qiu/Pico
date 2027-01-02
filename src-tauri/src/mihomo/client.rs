use super::models::{MihomoConfigResp, RawProvidersResp, RawProxiesResp, RawProxyDelayResp};
use futures_util::stream::{self, StreamExt};
use reqwest::StatusCode;
use serde_json::json;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;
use url::Url;

pub fn normalize_proxy_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rule" => Some("rule"),
        "global" => Some("global"),
        "direct" => Some("direct"),
        _ => None,
    }
}

pub fn format_display_mode(mode: &str) -> String {
    match mode.trim().to_ascii_lowercase().as_str() {
        "global" => "Global".to_string(),
        "direct" => "Direct".to_string(),
        _ => "Rule".to_string(),
    }
}

/// RFC 3986 strict path-segment percent encoding.
/// Ensures node/group/provider names containing CJK, flag emojis, spaces, `/`, `|`, `%`, `#`, `?`
/// are safely encoded in Mihomo REST paths.
pub fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(*byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[derive(Clone)]
pub struct MihomoRestClient {
    #[cfg(target_os = "macos")]
    pub(crate) service: Option<std::sync::Arc<crate::core_manager::service::Session>>,
    http: reqwest::Client,
    action_http: reqwest::Client,
    geo_http: reqwest::Client,
}

#[derive(serde::Deserialize)]
pub struct RuleTarget {
    pub proxy: String,
}

impl MihomoRestClient {
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, String> {
        #[cfg(target_os = "macos")]
        if let Some(session) = &self.service {
            return super::transport::service_request(session, request).await;
        }
        request.send().await.map_err(|e| {
            if e.is_timeout() {
                "connection_timeout".into()
            } else {
                e.to_string()
            }
        })
    }

    pub async fn local_rules(&self) -> Result<Vec<RuleTarget>, String> {
        #[derive(serde::Deserialize)]
        struct Response {
            rules: Vec<RuleTarget>,
        }
        self.send(self.http.get("http://localhost/rules"))
            .await
            .and_then(|r| r.error_for_status().map_err(|e| e.to_string()))
            .map_err(|_| "ipc_unavailable")?
            .json::<Response>()
            .await
            .map(|v| v.rules)
            .map_err(|_| "ipc_response".into())
    }

    pub fn new(ipc: Option<&std::path::Path>) -> Result<Self, String> {
        let build = |timeout| {
            let mut builder = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(timeout));
            if let Some(path) = ipc {
                #[cfg(unix)]
                {
                    builder = builder.unix_socket(path);
                }
                #[cfg(windows)]
                {
                    builder = builder.windows_named_pipe(path.as_os_str());
                }
            }
            builder.build().map_err(|_| "controller_client".to_string())
        };
        Ok(Self {
            #[cfg(target_os = "macos")]
            service: None,
            http: build(3)?,
            action_http: build(18)?,
            geo_http: build(120)?,
        })
    }

    pub async fn update_geo(&self) -> Result<(), String> {
        self.send(self.geo_http.post("http://localhost/configs/geo"))
            .await
            .map_err(|_| "geo_update")?
            .error_for_status()
            .map_err(|_| "geo_update")?;
        Ok(())
    }

    pub async fn reload(&self, path: &std::path::Path) -> Result<(), String> {
        self.reload_config(json!({"path": path})).await
    }

    #[cfg(target_os = "macos")]
    pub async fn reload_payload(&self, payload: String) -> Result<(), String> {
        self.reload_config(json!({"payload": payload})).await
    }

    async fn reload_config(&self, body: serde_json::Value) -> Result<(), String> {
        self.send(
            self.action_http
                .put("http://localhost/configs?force=true")
                .json(&body),
        )
        .await
        .map_err(|_| "reload_unknown")?
        .error_for_status()
        .map_err(|_| "reload_rejected")?;
        Ok(())
    }

    pub async fn local_json(&self, resource: &str) -> Result<serde_json::Value, String> {
        self.send(self.http.get(format!("http://localhost/{resource}")))
            .await
            .map_err(|_| "ipc_unavailable")?
            .error_for_status()
            .map_err(|_| "ipc_error")?
            .json()
            .await
            .map_err(|_| "ipc_response".into())
    }

    pub async fn fetch_version(&self, base_url: &str, secret: &str) -> Result<String, String> {
        let url = format!("{}/version", base_url.trim_end_matches('/'));
        let mut req = self.http.get(url);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let val: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        val.get("version")
            .and_then(|v| v.as_str())
            .filter(|v| !v.trim().is_empty())
            .map(String::from)
            .ok_or_else(|| "invalid_version".into())
    }

    pub async fn fetch_configs(
        &self,
        base_url: &str,
        secret: &str,
    ) -> Result<MihomoConfigResp, String> {
        let url = format!("{}/configs", base_url.trim_end_matches('/'));
        let mut req = self.http.get(url);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        resp.json::<MihomoConfigResp>()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn set_proxy_mode(
        &self,
        base_url: &str,
        secret: &str,
        mode: &str,
    ) -> Result<(), String> {
        let canonical =
            normalize_proxy_mode(mode).ok_or_else(|| format!("unsupported proxy mode: {mode}"))?;
        let url = format!("{}/configs", base_url.trim_end_matches('/'));
        let mut req = self.http.patch(url).json(&json!({ "mode": canonical }));
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            let status = resp.status();
            return Err(format!("HTTP {status}"));
        }
        Ok(())
    }

    pub async fn fetch_proxies(
        &self,
        base_url: &str,
        secret: &str,
    ) -> Result<RawProxiesResp, String> {
        let url = format!("{}/proxies", base_url.trim_end_matches('/'));
        let mut req = self.http.get(url);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        resp.json::<RawProxiesResp>()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn select_proxy(
        &self,
        base_url: &str,
        secret: &str,
        group: &str,
        node: &str,
    ) -> Result<(), String> {
        let encoded_group = encode_path_segment(group);
        let url = format!(
            "{}/proxies/{}",
            base_url.trim_end_matches('/'),
            encoded_group
        );
        let mut req = self.http.put(url).json(&json!({ "name": node }));
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            let status = resp.status();
            return Err(format!("HTTP {status}"));
        }
        Ok(())
    }

    pub async fn test_proxy_delay(
        &self,
        base_url: &str,
        secret: &str,
        node: &str,
        test_url: &str,
        timeout_ms: u32,
    ) -> Result<Option<u32>, String> {
        let encoded_node = encode_path_segment(node);
        let endpoint = format!(
            "{}/proxies/{}/delay",
            base_url.trim_end_matches('/'),
            encoded_node
        );
        let timeout_str = timeout_ms.to_string();
        let url = Url::parse_with_params(
            &endpoint,
            &[("url", test_url), ("timeout", timeout_str.as_str())],
        )
        .map_err(|e| e.to_string())?;

        let req_timeout = Duration::from_millis(u64::from(timeout_ms).saturating_add(3000));
        let mut req = self.action_http.get(url).timeout(req_timeout);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = match self.send(req).await {
            Ok(r) => r,
            Err(e) if e == "connection_timeout" => return Ok(None),
            Err(e) => return Err(e),
        };

        let status = resp.status();
        if status.is_success() {
            let parsed = resp
                .json::<RawProxyDelayResp>()
                .await
                .map_err(|e| e.to_string())?;
            return Ok((parsed.delay > 0).then_some(parsed.delay));
        }

        if matches!(
            status,
            StatusCode::REQUEST_TIMEOUT
                | StatusCode::SERVICE_UNAVAILABLE
                | StatusCode::GATEWAY_TIMEOUT
        ) {
            return Ok(None);
        }

        Err(format!("HTTP {status}"))
    }

    pub async fn test_group_delay(
        &self,
        base_url: &str,
        secret: &str,
        group: &str,
        test_url: &str,
        timeout_ms: u32,
    ) -> Result<HashMap<String, u32>, String> {
        let encoded_group = encode_path_segment(group);
        let endpoint = format!(
            "{}/group/{}/delay",
            base_url.trim_end_matches('/'),
            encoded_group
        );
        let timeout_str = timeout_ms.to_string();
        let url = Url::parse_with_params(
            &endpoint,
            &[("url", test_url), ("timeout", timeout_str.as_str())],
        )
        .map_err(|e| e.to_string())?;

        let req_timeout = Duration::from_millis(u64::from(timeout_ms).saturating_add(5000));
        let mut req = self.action_http.get(url).timeout(req_timeout);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }

        let resp = match self.send(req).await {
            Ok(r) => r,
            Err(e) if e == "connection_timeout" => return Ok(HashMap::new()),
            Err(e) => return Err(e),
        };

        let status = resp.status();
        if status.is_success() {
            let parsed = resp
                .json::<HashMap<String, u32>>()
                .await
                .map_err(|e| e.to_string())?;
            return Ok(parsed.into_iter().filter(|(_, d)| *d > 0).collect());
        }

        if matches!(
            status,
            StatusCode::REQUEST_TIMEOUT
                | StatusCode::SERVICE_UNAVAILABLE
                | StatusCode::GATEWAY_TIMEOUT
        ) {
            return Ok(HashMap::new());
        }

        // Legacy cores without `/group/:name/delay` return 404: fall back to 8-way concurrent single-node tests.
        if status == StatusCode::NOT_FOUND {
            let proxies = self.fetch_proxies(base_url, secret).await?;
            let members = proxies
                .proxies
                .get(group)
                .and_then(|g| g.all.clone())
                .unwrap_or_default();
            let client = self.clone();
            let base = base_url.to_string();
            let secret = secret.to_string();
            let test_url = test_url.to_string();

            let pairs: Vec<(String, u32)> = stream::iter(members)
                .filter(|name| {
                    let upper = name.to_ascii_uppercase();
                    let skip = matches!(
                        upper.as_str(),
                        "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE"
                    );
                    async move { !skip }
                })
                .map(|node_name| {
                    let client = client.clone();
                    let base = base.clone();
                    let secret = secret.clone();
                    let test_url = test_url.clone();
                    async move {
                        match client
                            .test_proxy_delay(&base, &secret, &node_name, &test_url, timeout_ms)
                            .await
                        {
                            Ok(Some(delay)) => Some((node_name, delay)),
                            _ => None,
                        }
                    }
                })
                .buffer_unordered(8)
                .filter_map(|opt| async move { opt })
                .collect()
                .await;

            return Ok(pairs.into_iter().collect());
        }

        Err(format!("HTTP {status}"))
    }

    pub async fn fetch_proxy_providers(
        &self,
        base_url: &str,
        secret: &str,
    ) -> Result<RawProvidersResp, String> {
        let url = format!("{}/providers/proxies", base_url.trim_end_matches('/'));
        let mut req = self.http.get(url);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        resp.json::<RawProvidersResp>()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_proxy_provider(
        &self,
        base_url: &str,
        secret: &str,
        provider_name: &str,
    ) -> Result<(), String> {
        let encoded_name = encode_path_segment(provider_name);
        let url = format!(
            "{}/providers/proxies/{}",
            base_url.trim_end_matches('/'),
            encoded_name
        );
        let mut req = self.action_http.put(url);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = self.send(req).await?;
        if !resp.status().is_success() {
            let status = resp.status();
            return Err(format!("HTTP {status}"));
        }
        Ok(())
    }

    pub async fn close_connections(
        &self,
        base_url: &str,
        secret: &str,
        ids: Option<Vec<String>>,
    ) -> Result<u32, String> {
        let base = base_url.trim_end_matches('/');
        match ids {
            None => {
                let url = format!("{base}/connections");
                let mut req = self.http.delete(url);
                if !secret.is_empty() {
                    req = req.bearer_auth(secret);
                }
                let resp = self.send(req).await?;
                if !resp.status().is_success() {
                    return Err(format!("HTTP {}", resp.status()));
                }
                Ok(1)
            }
            Some(list) => {
                let http = self.http.clone();
                let base = base.to_string();
                let secret = secret.to_string();
                let count = stream::iter(list)
                    .map(|id| {
                        let http = http.clone();
                        let encoded_id = encode_path_segment(&id);
                        let url = format!("{base}/connections/{encoded_id}");
                        let secret = secret.clone();
                        async move {
                            let mut req = http.delete(url);
                            if !secret.is_empty() {
                                req = req.bearer_auth(&secret);
                            }
                            matches!(self.send(req).await, Ok(resp) if resp.status().is_success())
                        }
                    })
                    .buffer_unordered(8)
                    .fold(0u32, |acc, ok| async move { acc + u32::from(ok) })
                    .await;
                Ok(count)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{encode_path_segment, format_display_mode, normalize_proxy_mode};

    #[test]
    fn encodes_special_proxy_names() {
        assert_eq!(
            encode_path_segment("HK-01_test.node~1"),
            "HK-01_test.node~1"
        );
        assert_eq!(
            encode_path_segment("🇭🇰 香港 | IPLC/01 %20"),
            "%F0%9F%87%AD%F0%9F%87%B0%20%E9%A6%99%E6%B8%AF%20%7C%20IPLC%2F01%20%2520"
        );
    }

    #[test]
    fn normalizes_and_formats_proxy_modes() {
        assert_eq!(normalize_proxy_mode("Rule"), Some("rule"));
        assert_eq!(normalize_proxy_mode("  DIRECT "), Some("direct"));
        assert_eq!(normalize_proxy_mode("global"), Some("global"));
        assert_eq!(normalize_proxy_mode("script"), None);
        assert_eq!(normalize_proxy_mode(""), None);

        assert_eq!(format_display_mode("rule"), "Rule");
        assert_eq!(format_display_mode("DIRECT"), "Direct");
        assert_eq!(format_display_mode("Global"), "Global");
        assert_eq!(format_display_mode("unknown"), "Rule");
    }
}
