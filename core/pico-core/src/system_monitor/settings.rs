use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

pub const METRICS: [&str; 5] = ["network", "cpu", "memory", "temperature", "disk"];
pub const TEMPS: [&str; 4] = ["cpuMax", "gpuMax", "ssd", "battery"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub source: String,
    pub mode: String,
    pub interface_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub version: u8,
    pub show_icon: bool,
    pub enabled: Vec<String>,
    pub order: Vec<String>,
    pub interval_sec: u64,
    pub network: Network,
    pub memory_mode: String,
    pub temperature_source: String,
    pub left_click: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorSettings {
    pub prefs: Preferences,
    future: Option<Value>,
}
impl std::ops::Deref for MonitorSettings {
    type Target = Preferences;
    fn deref(&self) -> &Preferences {
        &self.prefs
    }
}
impl Serialize for MonitorSettings {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.future {
            Some(raw) => raw.serialize(s),
            None => self.prefs.serialize(s),
        }
    }
}
impl<'de> Deserialize<'de> for MonitorSettings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::parse(Value::deserialize(d)?))
    }
}
impl Default for MonitorSettings {
    fn default() -> Self {
        Self::parse(Value::Null)
    }
}
fn choice(v: &Value, allowed: &[&str]) -> String {
    v.as_str()
        .filter(|s| allowed.contains(s))
        .unwrap_or(allowed[0])
        .to_owned()
}
fn metrics(v: &Value, complete: bool) -> Vec<String> {
    let mut out = Vec::new();
    for s in v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(METRICS.into_iter().filter(|_| complete))
    {
        if METRICS.contains(&s) && !out.iter().any(|item| item == s) {
            out.push(s.to_owned());
        }
    }
    out
}
impl MonitorSettings {
    pub fn display_interval(&self) -> u64 {
        if self.enabled.is_empty() {
            5
        } else {
            self.interval_sec
        }
    }
    pub fn has(&self, id: &str) -> bool {
        self.enabled.iter().any(|m| m == id)
    }
    pub fn mihomo(&self) -> bool {
        self.has("network") && self.network.source == "mihomo"
    }
    pub fn legacy() -> Self {
        Self::parse(
            serde_json::json!({"enabled":["network"],"network":{"source":"mihomo"},"intervalSec":1}),
        )
    }
    fn parse(raw: Value) -> Self {
        let future = raw.get("version").is_some_and(|v| v != 1);
        let v = if future { &Value::Null } else { &raw };
        let net = &v["network"];
        let prefs = Preferences {
            version: 1,
            show_icon: v["showIcon"].as_bool().unwrap_or(true),
            enabled: metrics(&v["enabled"], false),
            order: metrics(&v["order"], true),
            interval_sec: v["intervalSec"]
                .as_u64()
                .filter(|s| matches!(s, 1 | 2 | 3 | 5))
                .unwrap_or(2),
            network: Network {
                source: choice(&net["source"], &["mihomo", "physical", "interface"]),
                mode: choice(&net["mode"], &["downloadFirst", "dominant", "dual"]),
                interface_key: net["interfaceKey"]
                    .as_str()
                    .filter(|k| {
                        !k.is_empty()
                            && k.len() <= 64
                            && k.chars()
                                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
                    })
                    .map(str::to_owned),
            },
            memory_mode: choice(&v["memoryMode"], &["percent", "used"]),
            temperature_source: choice(&v["temperatureSource"], &TEMPS),
            left_click: choice(&v["leftClick"], &["showMain", "system", "popover"]),
        };
        Self {
            prefs,
            future: future.then_some(raw),
        }
    }
}
