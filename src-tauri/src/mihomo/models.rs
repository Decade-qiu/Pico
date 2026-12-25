use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsSnapshot {
    #[serde(default)]
    pub connections: Option<Vec<ConnectionEntry>>,
    #[serde(default)]
    pub memory: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionEntry {
    pub id: String,
    pub metadata: ConnectionMeta,
    #[serde(default)]
    pub upload: u64,
    #[serde(default)]
    pub download: u64,
    #[serde(default)]
    pub chains: Vec<String>,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub rule_payload: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionMeta {
    #[serde(default)]
    pub network: String,
    #[serde(default, rename = "sourceIP")]
    pub source_ip: String,
    #[serde(default, rename = "destinationIP")]
    pub destination_ip: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub sniff_host: String,
    #[serde(default)]
    pub process: String,
    #[serde(default)]
    pub process_path: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MihomoConfigResp {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub find_process_mode: String,
    #[serde(default)]
    pub mixed_port: u16,
    #[serde(default)]
    pub port: u16,
}

// --- Proxies & Providers Raw Mihomo Responses ---

#[derive(Debug, Default, Deserialize)]
pub struct RawProxiesResp {
    #[serde(default)]
    pub proxies: HashMap<String, RawProxyEntry>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawProxyHistoryItem {
    #[serde(default)]
    pub delay: u32,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawProxyEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "type")]
    pub node_type: String,
    #[serde(default)]
    pub now: Option<String>,
    #[serde(default)]
    pub all: Option<Vec<String>>,
    #[serde(default)]
    pub udp: Option<bool>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub history: Option<Vec<RawProxyHistoryItem>>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawProxyDelayResp {
    #[serde(default)]
    pub delay: u32,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawProvidersResp {
    #[serde(default)]
    pub providers: HashMap<String, RawProxyProvider>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawProxyProvider {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub vehicle_type: String,
    #[serde(default)]
    pub proxies: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub subscription_info: Option<RawSubscriptionInfo>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawSubscriptionInfo {
    #[serde(default, alias = "Upload")]
    pub upload: u64,
    #[serde(default, alias = "Download")]
    pub download: u64,
    #[serde(default, alias = "Total")]
    pub total: u64,
    #[serde(default, alias = "Expire")]
    pub expire: i64,
}

// --- Frontend IPC DTOs ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyNodeDto {
    pub name: String,
    pub node_type: String,
    pub now: Option<String>,
    pub all: Vec<String>,
    pub udp: bool,
    pub delay: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionInfoDto {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionCardDto {
    pub id: String,
    pub name: String,
    pub source: String,
    pub is_active: bool,
    pub can_native_update: bool,
    pub updated_at: Option<i64>,
    pub node_count: Option<u32>,
    pub subscription_info: Option<SubscriptionInfoDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxiesSnapshotDto {
    pub mode: String,
    pub groups: Vec<ProxyNodeDto>,
    pub nodes: HashMap<String, ProxyNodeDto>,
    pub subscriptions: Vec<SubscriptionCardDto>,
    pub client_app_detected: Option<String>,
}
