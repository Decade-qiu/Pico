mod merge;
pub mod pico_rules;
mod script;
mod seq;

pub use pico_rules::{
    apply_pico_rules, detect_merge_array_replacements, diff_affected_groups, intersect_targets,
    valid_targets, validate_rule_syntax, PicoRule, PicoRulesReport, RuleDiagnostic,
    RuleDiagnosticKind, RulePlacement, BUILTIN_RULE_TARGETS,
};
pub use script::{is_identity, run_worker_stdio, ITEM_SCRIPT};
pub use seq::SeqMap;

#[cfg(test)]
pub use script::{reset_script_runs, script_runs};

use crate::core_manager::profile::parse;
use merge::use_merge;
use script::{execute_timed, lowercase};
use seq::use_seq;
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScriptPolicy {
    #[default]
    Execute,
    Skip,
}

#[derive(Clone, Debug, Default)]
pub struct RenderInput {
    pub original: Vec<u8>,
    pub profile_name: String,
    pub rules: Option<SeqMap>,
    pub proxies: Option<SeqMap>,
    pub groups: Option<SeqMap>,
    pub global_merge: Option<Mapping>,
    pub global_script: Option<String>,
    pub merge: Option<Mapping>,
    pub script: Option<String>,
    pub local_pico_rules: Vec<PicoRule>,
    pub global_pico_rules: Vec<PicoRule>,
    pub dns_override: Option<Mapping>,
    pub enable_builtin: bool,
    pub script_policy: ScriptPolicy,
}

#[derive(Clone, Debug, Default)]
pub struct RenderReport {
    pub config: Mapping,
    pub pico_rules: PicoRulesReport,
    pub valid_targets: Vec<String>,
    pub merge_array_replacements: Vec<String>,
    pub affected_groups: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingView {
    pub rules: Vec<String>,
    pub proxies: Vec<String>,
    pub groups: Vec<GroupView>,
    pub dns: Value,
    pub hosts: Value,
    pub mode: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    pub name: String,
    pub kind: String,
    pub members: Vec<String>,
}

fn mapping(value: Value) -> Result<Mapping> {
    value.as_mapping().cloned().ok_or_else(|| "yaml".into())
}

fn parse_mapping(bytes: &[u8]) -> Result<Mapping> {
    mapping(parse(bytes)?)
}

pub fn parse_seq(bytes: &[u8]) -> Result<SeqMap> {
    if bytes.split(|b| *b == b'\n').all(|line| {
        let trimmed = line.trim_ascii_start();
        trimmed.is_empty() || trimmed.starts_with(b"#")
    }) {
        return Ok(SeqMap::default());
    }
    serde_yaml::from_value(parse(bytes)?).map_err(|_| "yaml".into())
}

pub fn parse_merge(bytes: &[u8]) -> Result<Mapping> {
    if bytes.split(|b| *b == b'\n').all(|line| {
        let trimmed = line.trim_ascii_start();
        trimmed.is_empty() || trimmed.starts_with(b"#")
    }) {
        return Ok(Mapping::new());
    }
    parse_mapping(bytes)
}

fn apply_builtin(mut config: Mapping, enable: bool) -> Mapping {
    if !enable {
        return config;
    }
    config = lowercase(config);
    if let Some(Value::Sequence(proxies)) = config.get_mut("proxies") {
        for proxy in proxies.iter_mut() {
            let Some(proxy) = proxy.as_mapping_mut() else {
                continue;
            };
            let is_hysteria = proxy.get("type").and_then(Value::as_str) == Some("hysteria");
            if is_hysteria {
                if let Some(alpn) = proxy.get_mut("alpn") {
                    if let Value::String(text) = alpn {
                        let text = std::mem::take(text);
                        *alpn = Value::Sequence(vec![Value::String(text)]);
                    }
                }
            }
        }
    }
    config
}

fn merge_dns(mut config: Mapping, dns_config: Mapping) -> Mapping {
    let mut dns = config
        .remove("dns")
        .and_then(|value| value.as_mapping().cloned())
        .unwrap_or_default();
    for (key, value) in dns_config {
        if !value.is_null() {
            dns.insert(key, value);
        }
    }
    config.insert("dns".into(), dns.into());
    config
}

async fn apply_script(
    config: Mapping,
    script: Option<&str>,
    name: &str,
    policy: ScriptPolicy,
) -> Result<Mapping> {
    if policy == ScriptPolicy::Skip {
        return Ok(config);
    }
    match script {
        Some(script) if !is_identity(script) => {
            let output = execute_timed(script.to_owned(), config.clone(), name.to_owned()).await?;
            check_script_output(&config, &output)?;
            Ok(output)
        }
        Some(_) => Ok(lowercase(config)),
        None => Ok(config),
    }
}

// Check each script against its actual input. A later override must not
// conceal changes to host integration or to provider file destinations.
fn check_script_output(before: &Mapping, after: &Mapping) -> Result<()> {
    for (key, value) in after {
        let name = key.as_str().ok_or("yaml_key")?;
        if (matches!(
            name,
            "listeners" | "tunnels" | "tun" | "iptables" | "tuic-server" | "secret"
        ) || name.starts_with("external-"))
            && before.get(key) != Some(value)
        {
            return Err("host_access".into());
        }
    }
    for kind in ["proxy-providers", "rule-providers"] {
        if let Some(providers) = after.get(kind).and_then(Value::as_mapping) {
            for (key, provider) in providers {
                if let Some(path) = provider.get("path") {
                    let previous = before
                        .get(kind)
                        .and_then(|v| v.get(key))
                        .and_then(|v| v.get("path"));
                    if previous != Some(path) {
                        return Err("file_access".into());
                    }
                }
            }
        }
    }
    Ok(())
}

pub async fn render_with_report(input: RenderInput) -> Result<RenderReport> {
    let mut config = parse_mapping(&input.original)?;
    let before_seq = config.clone();
    if let Some(rules) = input.rules {
        config = use_seq(rules, config, "rules");
    }
    if let Some(proxies) = input.proxies {
        config = use_seq(proxies, config, "proxies");
    }
    if let Some(groups) = input.groups {
        config = use_seq(groups, config, "proxy-groups");
    }
    config = apply_builtin(config, input.enable_builtin);
    if let Some(dns) = input.dns_override {
        config = merge_dns(config, dns);
    }
    let mut merge_array_replacements = Vec::new();
    if let Some(merge) = input.global_merge {
        merge_array_replacements.extend(detect_merge_array_replacements(&config, &merge));
        config = use_merge(merge, config);
    }
    config = apply_script(
        config,
        input.global_script.as_deref(),
        &input.profile_name,
        input.script_policy,
    )
    .await?;
    if let Some(merge) = input.merge {
        merge_array_replacements.extend(detect_merge_array_replacements(&config, &merge));
        config = use_merge(merge, config);
    }
    merge_array_replacements.sort();
    merge_array_replacements.dedup();
    config = apply_script(
        config,
        input.script.as_deref(),
        &input.profile_name,
        input.script_policy,
    )
    .await?;
    config = cleanup_proxy_groups(config);
    let affected_groups = diff_affected_groups(&before_seq, &config);
    if let Some(rules) = config.get("rules") {
        if !rules.is_null()
            && !rules
                .as_sequence()
                .is_some_and(|list| list.iter().all(Value::is_string))
        {
            return Err("invalid_rule".into());
        }
    }
    let targets = valid_targets(&config);
    let (config, pico_rules) =
        apply_pico_rules(config, &input.local_pico_rules, &input.global_pico_rules);
    Ok(RenderReport {
        config,
        pico_rules,
        valid_targets: targets,
        merge_array_replacements,
        affected_groups,
    })
}

#[cfg(test)]
pub async fn render(input: RenderInput) -> Result<Mapping> {
    render_with_report(input).await.map(|report| report.config)
}

fn cleanup_proxy_groups(mut config: Mapping) -> Mapping {
    const BUILTIN: &[&str] = &["DIRECT", "REJECT", "REJECT-DROP", "PASS", "PASS-RULE"];
    let mut allowed = std::collections::HashSet::new();
    if let Some(Value::Sequence(proxies)) = config.get("proxies") {
        for item in proxies {
            if let Some(name) = item
                .as_mapping()
                .and_then(|map| map.get("name"))
                .and_then(Value::as_str)
                .or_else(|| item.as_str())
            {
                allowed.insert(name.to_owned());
            }
        }
    }
    if let Some(Value::Sequence(groups)) = config.get("proxy-groups") {
        for item in groups {
            if let Some(name) = item
                .as_mapping()
                .and_then(|map| map.get("name"))
                .and_then(Value::as_str)
            {
                allowed.insert(name.to_owned());
            }
        }
    }
    let providers = config
        .get("proxy-providers")
        .and_then(Value::as_mapping)
        .map(|map| {
            map.keys()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    allowed.extend(providers.iter().cloned());
    allowed.extend(BUILTIN.iter().map(|name| (*name).to_owned()));
    let Some(Value::Sequence(groups)) = config.get_mut("proxy-groups") else {
        return config;
    };
    for group in groups.iter_mut().filter_map(Value::as_mapping_mut) {
        let mut has_provider = false;
        if let Some(Value::Sequence(uses)) = group.get_mut("use") {
            uses.retain(|provider| {
                let Some(name) = provider.as_str() else {
                    return false;
                };
                let exists = providers.contains(name);
                has_provider |= exists;
                exists
            });
        }
        if let Some(Value::Sequence(proxies)) = group.get_mut("proxies") {
            proxies.retain(|proxy| match proxy {
                Value::String(name) => allowed.contains(name) || has_provider,
                _ => true,
            });
        }
    }
    config
}

pub fn to_yaml(config: &Mapping) -> Result<Vec<u8>> {
    serde_yaml::to_string(config)
        .map(|text| text.into_bytes())
        .map_err(|_| "yaml".into())
}

fn names(value: &Value) -> Vec<String> {
    value
        .as_sequence()
        .into_iter()
        .flatten()
        .filter_map(|item| match item {
            Value::String(name) => Some(name.clone()),
            Value::Mapping(map) => map.get("name").and_then(Value::as_str).map(str::to_owned),
            _ => None,
        })
        .collect()
}

pub fn routing_view(config: &Mapping) -> RoutingView {
    let mut dns = config
        .get("dns")
        .cloned()
        .unwrap_or(Value::Mapping(Mapping::new()));
    if let Some(map) = dns.as_mapping_mut() {
        map.remove("listen");
    }
    RoutingView {
        rules: config.get("rules").map(names).unwrap_or_default(),
        proxies: config.get("proxies").map(names).unwrap_or_default(),
        groups: config
            .get("proxy-groups")
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let map = item.as_mapping()?;
                Some(GroupView {
                    name: map.get("name")?.as_str()?.to_owned(),
                    kind: map
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase(),
                    members: map.get("proxies").map(names).unwrap_or_default(),
                })
            })
            .collect(),
        dns,
        hosts: config.get("hosts").cloned().unwrap_or(Value::Null),
        mode: config
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("rule")
            .to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enhance::pico_rules::RulePosition;

    #[tokio::test]
    async fn render_replays_rule_delete_and_global_script() {
        let original = br#"
mode: rule
proxies:
- {name: n1, type: ss, server: 127.0.0.1, port: 1, cipher: aes-128-gcm, password: x}
proxy-groups:
- {name: G, type: select, proxies: [n1]}
rules:
- DOMAIN-SUFFIX,drop.test,REJECT
- DOMAIN-SUFFIX,keep.test,DIRECT
- MATCH,G
"#;
        let rendered = render(RenderInput {
            original: original.to_vec(),
            profile_name: "demo".into(),
            rules: Some(SeqMap {
                delete: vec!["DOMAIN-SUFFIX,drop.test,REJECT".into()],
                ..SeqMap::default()
            }),
            global_script: Some(
                "function main(config, profileName) {\n  config.rules = [\"DOMAIN-KEYWORD,front,DIRECT\", ...(config.rules || [])];\n  return config;\n}\n"
                    .into(),
            ),
            enable_builtin: true,
            ..RenderInput::default()
        })
        .await
        .unwrap();
        let view = routing_view(&rendered);
        assert_eq!(
            view.rules,
            [
                "DOMAIN-KEYWORD,front,DIRECT",
                "DOMAIN-SUFFIX,keep.test,DIRECT",
                "MATCH,G"
            ]
        );
    }

    #[tokio::test]
    async fn merge_conflict_keeps_profile_rules_last() {
        let rendered = render(RenderInput {
            original: b"mode: rule\nrules: ['MATCH,DIRECT']\nproxies: []\nproxy-groups: []\n"
                .to_vec(),
            profile_name: "demo".into(),
            global_merge: Some(serde_yaml::from_str("rules: ['MATCH,DIRECT']").unwrap()),
            merge: Some(serde_yaml::from_str("rules: ['MATCH,REJECT']").unwrap()),
            ..RenderInput::default()
        })
        .await
        .unwrap();
        assert_eq!(routing_view(&rendered).rules, ["MATCH,REJECT"]);
    }

    #[tokio::test]
    async fn unauthorized_preview_does_not_run_scripts() {
        reset_script_runs();
        let rendered = render(RenderInput {
            original: b"mode: rule\nrules: ['MATCH,DIRECT']\nproxies: []\nproxy-groups: []\n"
                .to_vec(),
            profile_name: "demo".into(),
            global_script: Some(
                "function main(config, profileName) {\n  config.rules = [\"DOMAIN-KEYWORD,front,DIRECT\", ...(config.rules || [])];\n  return config;\n}\n"
                    .into(),
            ),
            script_policy: ScriptPolicy::Skip,
            ..RenderInput::default()
        })
        .await
        .unwrap();
        assert_eq!(script_runs(), 0);
        assert_eq!(routing_view(&rendered).rules, ["MATCH,DIRECT"]);
    }

    #[tokio::test]
    async fn listeners_injection_is_rejected_after_script() {
        let err = render(RenderInput {
            original: b"mode: rule\nrules: ['MATCH,DIRECT']\nproxies: []\nproxy-groups: []\n"
                .to_vec(),
            profile_name: "demo".into(),
            global_script: Some(
                "function main(config, profileName) {\n  config.listeners = [{name: 'mixed-in', type: 'mixed', port: 7890}];\n  return config;\n}\n"
                    .into(),
            ),
            ..RenderInput::default()
        })
        .await
        .unwrap_err();
        assert_eq!(err, "host_access");
    }

    #[tokio::test]
    async fn pico_rules_run_after_enhancements_and_preserve_legacy_append() {
        let original = br#"
mode: rule
proxies:
- {name: n1, type: ss, server: 127.0.0.1, port: 1, cipher: aes-128-gcm, password: x}
proxy-groups:
- {name: G, type: select, proxies: [n1]}
rules:
- DOMAIN,a.test,DIRECT
- MATCH,G
"#;
        let report = render_with_report(RenderInput {
            original: original.to_vec(),
            profile_name: "demo".into(),
            rules: Some(SeqMap {
                prepend: vec![],
                append: vec![Value::String("DOMAIN,legacy-tail.test,REJECT".into())],
                delete: vec![],
            }),
            local_pico_rules: vec![PicoRule {
                id: "l1".into(),
                position: RulePosition::Top,
                rule_type: "DOMAIN".into(),
                value: "local.test".into(),
                target: "DIRECT".into(),
                no_resolve: false,
                enabled: true,
            }],
            global_pico_rules: vec![
                PicoRule {
                    id: "g1".into(),
                    position: RulePosition::Top,
                    rule_type: "DOMAIN".into(),
                    value: "global.test".into(),
                    target: "DIRECT".into(),
                    no_resolve: false,
                    enabled: true,
                },
                PicoRule {
                    id: "g2".into(),
                    position: RulePosition::BeforeMatch,
                    rule_type: "DOMAIN-SUFFIX".into(),
                    value: "before.test".into(),
                    target: "G".into(),
                    no_resolve: false,
                    enabled: true,
                },
            ],
            enable_builtin: true,
            ..RenderInput::default()
        })
        .await
        .unwrap();
        let view = routing_view(&report.config);
        assert_eq!(
            view.rules,
            [
                "DOMAIN,local.test,DIRECT",
                "DOMAIN,global.test,DIRECT",
                "DOMAIN,a.test,DIRECT",
                "DOMAIN-SUFFIX,before.test,G",
                "MATCH,G",
                "DOMAIN,legacy-tail.test,REJECT",
            ]
        );
        assert!(!report.pico_rules.has_errors());
        assert!(report
            .pico_rules
            .diagnostics
            .iter()
            .any(|d| d.kind == RuleDiagnosticKind::ShadowedByMatch));
    }

    #[tokio::test]
    async fn each_script_is_checked_before_any_following_override() {
        for (body, code) in [
            (
                "config['external-controller-unix'] = 'custom'",
                "host_access",
            ),
            ("config.tun = {enable: true}", "host_access"),
            (
                "config['rule-providers'] = {p:{path:'custom'}}",
                "file_access",
            ),
            ("throw Error('test')", "script"),
            ("config.rules = [42, 'MATCH,DIRECT']", "invalid_rule"),
        ] {
            let result = render(RenderInput {
                original: b"rules: ['MATCH,DIRECT']".to_vec(),
                global_script: Some(format!(
                    "function main(config) {{ {body}; return config; }}"
                )),
                merge: Some(parse_merge(b"tun: {enable: false}").unwrap()),
                ..RenderInput::default()
            })
            .await;
            assert_eq!(result.unwrap_err(), code);
        }
    }

    #[tokio::test]
    async fn large_profile_preserves_dns_and_rule_order_after_enhancement() {
        let mut original = String::from(
            "mode: Rule\ndns: {enhanced-mode: fake-ip, respect-rules: true}\nrules:\n",
        );
        for n in 0..13000 {
            original.push_str(&format!("- DOMAIN,site{n}.test,DIRECT\n"));
        }
        original.push_str("- MATCH,REJECT\n");
        let output = render(RenderInput {
            original: original.into_bytes(),
            rules: Some(SeqMap {
                delete: (0..4).map(|n| format!("DOMAIN,site{n}.test,DIRECT")).collect(),
                ..Default::default()
            }),
            global_script: Some("function main(c) { for (let n = 6; n >= 0; --n) c.rules.unshift('DOMAIN,front'+n+'.test,DIRECT'); return c; }".into()),
            ..Default::default()
        }).await.unwrap();
        let view = routing_view(&output);
        assert_eq!(view.mode, "rule");
        assert_eq!(view.dns["respect-rules"], true);
        assert_eq!(view.rules.len(), 13004);
        assert_eq!(view.rules[0], "DOMAIN,front0.test,DIRECT");
        assert_eq!(view.rules[6], "DOMAIN,front6.test,DIRECT");
        assert_eq!(view.rules[7], "DOMAIN,site4.test,DIRECT");
        assert_eq!(view.rules.last().unwrap(), "MATCH,REJECT");
    }
}
