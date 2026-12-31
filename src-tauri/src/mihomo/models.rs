use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsSnapshot<'a> {
    #[serde(borrow, default)]
    pub connections: Option<Vec<ConnectionEntry<'a>>>,
    #[serde(default)]
    pub memory: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionEntry<'a> {
    #[serde(borrow)]
    pub id: Cow<'a, str>,
    #[serde(borrow, default)]
    pub metadata: Option<&'a RawValue>,
    #[serde(default)]
    pub upload: u64,
    #[serde(default)]
    pub download: u64,
    #[serde(borrow, default)]
    pub chains: Option<&'a RawValue>,
    #[serde(borrow, default)]
    pub rule: Cow<'a, str>,
    #[serde(borrow, default)]
    pub rule_payload: Cow<'a, str>,
}

impl ConnectionEntry<'_> {
    pub fn parse_metadata(&self) -> ConnectionMeta {
        self.metadata
            .and_then(|raw| serde_json::from_str(raw.get()).ok())
            .unwrap_or_default()
    }

    pub fn parse_chains(&self) -> Vec<String> {
        self.chains
            .and_then(|raw| serde_json::from_str(raw.get()).ok())
            .unwrap_or_default()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionMeta {
    #[serde(default)]
    pub network: String,
    #[serde(default, rename = "sourceIP")]
    pub source_ip: String,
    #[serde(default)]
    pub source_port: String,
    #[serde(default, rename = "inboundIP")]
    pub inbound_ip: String,
    #[serde(default)]
    pub inbound_port: String,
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

#[cfg(test)]
mod tests {
    use super::ConnectionsSnapshot;
    use std::borrow::Cow;

    #[test]
    fn lazy_connections_snapshot_borrows_and_parses_on_demand() {
        let raw = br#"{
            "memory": 42000000,
            "connections": [
                {
                    "id": "conn-1",
                    "metadata": {
                        "network": "tcp",
                        "sourceIP": "127.0.0.1",
                        "destinationIP": "1.1.1.1",
                        "host": "example.com",
                        "sniffHost": "api.example.com",
                        "process": "Chrome",
                        "processPath": "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
                    },
                    "upload": 1200,
                    "download": 9800,
                    "chains": ["HK-01", "Proxy"],
                    "rule": "DomainSuffix",
                    "rulePayload": "example.com"
                },
                {
                    "id": "conn-\"escaped\"",
                    "metadata": null,
                    "upload": 10,
                    "download": 20,
                    "chains": null,
                    "rule": "Match",
                    "rulePayload": "line\\nval"
                }
            ]
        }"#;

        let snap: ConnectionsSnapshot<'_> = serde_json::from_slice(raw).expect("valid snapshot");
        assert_eq!(snap.memory, Some(42_000_000));
        let conns = snap.connections.expect("connections present");
        assert_eq!(conns.len(), 2);

        assert!(matches!(conns[0].id, Cow::Borrowed("conn-1")));
        assert!(matches!(conns[0].rule, Cow::Borrowed("DomainSuffix")));
        assert_eq!(conns[0].upload, 1200);
        assert_eq!(conns[0].download, 9800);

        let meta = conns[0].parse_metadata();
        assert_eq!(meta.network, "tcp");
        assert_eq!(meta.sniff_host, "api.example.com");
        assert_eq!(meta.process, "Chrome");
        assert_eq!(conns[0].parse_chains(), vec!["HK-01", "Proxy"]);

        assert_eq!(conns[1].id.as_ref(), "conn-\"escaped\"");
        assert_eq!(conns[1].parse_metadata().host, "");
        assert!(conns[1].parse_chains().is_empty());
        assert_eq!(conns[1].rule_payload.as_ref(), "line\\nval");
    }

    #[test]
    fn handles_null_connections_array() {
        let raw = br#"{"memory": 1024, "connections": null}"#;
        let snap: ConnectionsSnapshot<'_> = serde_json::from_slice(raw).expect("valid snapshot");
        assert_eq!(snap.memory, Some(1024));
        assert!(snap.connections.is_none());
    }
}
