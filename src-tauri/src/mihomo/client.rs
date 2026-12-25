use super::models::MihomoConfigResp;
use futures_util::stream::{self, StreamExt};
use std::time::Duration;

#[derive(Clone)]
pub struct MihomoRestClient {
    http: reqwest::Client,
}

impl MihomoRestClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap_or_default();
        Self { http }
    }

    pub async fn fetch_version(&self, base_url: &str, secret: &str) -> Result<String, String> {
        let url = format!("{}/version", base_url.trim_end_matches('/'));
        let mut req = self.http.get(url);
        if !secret.is_empty() {
            req = req.bearer_auth(secret);
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let val: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        Ok(val
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("OK")
            .to_string())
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
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        resp.json::<MihomoConfigResp>()
            .await
            .map_err(|e| e.to_string())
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
                let resp = req.send().await.map_err(|e| e.to_string())?;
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
                        let url = format!("{base}/connections/{id}");
                        let secret = secret.clone();
                        async move {
                            let mut req = http.delete(url);
                            if !secret.is_empty() {
                                req = req.bearer_auth(&secret);
                            }
                            matches!(req.send().await, Ok(resp) if resp.status().is_success())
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
