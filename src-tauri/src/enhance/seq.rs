use serde::Deserialize;
use serde_yaml::{Mapping, Sequence, Value};
use std::collections::HashSet;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SeqMap {
    #[serde(default)]
    pub prepend: Sequence,
    #[serde(default)]
    pub append: Sequence,
    #[serde(default)]
    pub delete: Vec<String>,
}

fn proxy_name(proxy: &Value) -> Option<&str> {
    match proxy {
        Value::Mapping(proxy) => proxy.get("name").and_then(Value::as_str),
        Value::String(name) => Some(name),
        _ => None,
    }
}

fn is_selector_group(group_map: &Mapping) -> bool {
    group_map
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|value| {
            let value = value.to_ascii_lowercase();
            value == "select" || value == "selector"
        })
}

pub fn use_seq(seq: SeqMap, mut config: Mapping, field: &str) -> Mapping {
    let SeqMap {
        prepend,
        append,
        delete,
    } = seq;
    let added_proxy_names = if field == "proxies" {
        prepend
            .iter()
            .chain(&append)
            .filter_map(proxy_name)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    let mut updated_items = match config.remove(field) {
        Some(Value::Sequence(items)) => items,
        _ => Sequence::new(),
    };
    if !delete.is_empty() {
        updated_items.retain(|item| {
            let name = match item {
                Value::String(name) => Some(name.as_str()),
                Value::Mapping(mapping) => mapping.get("name").and_then(Value::as_str),
                _ => None,
            };
            name.is_none_or(|name| !delete.iter().any(|item| item == name))
        });
    }
    updated_items.splice(..0, prepend);
    updated_items.extend(append);
    config.insert(Value::String(field.into()), Value::Sequence(updated_items));

    if field != "proxies" {
        return config;
    }

    let Some(proxy_groups_value) = config.remove("proxy-groups") else {
        return config;
    };
    let Value::Sequence(mut proxy_groups) = proxy_groups_value else {
        config.insert(Value::String("proxy-groups".into()), proxy_groups_value);
        return config;
    };

    let mut appended_to_selector = false;
    for group in &mut proxy_groups {
        let Value::Mapping(group_map) = group else {
            continue;
        };
        let mut group_proxies = match group_map.remove("proxies") {
            Some(Value::Sequence(mut proxies)) => {
                if !delete.is_empty() {
                    proxies.retain(
                        |member| !matches!(member, Value::String(name) if delete.iter().any(|item| item == name)),
                    );
                }
                Some(proxies)
            }
            Some(value) => {
                group_map.insert(Value::String("proxies".into()), value);
                None
            }
            None => None,
        };

        if !appended_to_selector && !added_proxy_names.is_empty() && is_selector_group(group_map) {
            let base_group_proxies = group_proxies.unwrap_or_default();
            let mut merged_proxies = Sequence::new();
            let mut seen_proxy_names = HashSet::new();
            for name in &added_proxy_names {
                if seen_proxy_names.insert(name.clone()) {
                    merged_proxies.push(Value::String(name.clone()));
                }
            }
            for value in base_group_proxies {
                if let Value::String(name) = &value {
                    if !seen_proxy_names.insert(name.clone()) {
                        continue;
                    }
                }
                merged_proxies.push(value);
            }
            group_proxies = Some(merged_proxies);
            appended_to_selector = true;
        }

        if let Some(group_proxies) = group_proxies {
            group_map.insert(
                Value::String("proxies".into()),
                Value::Sequence(group_proxies),
            );
        }
    }
    config.insert(
        Value::String("proxy-groups".into()),
        Value::Sequence(proxy_groups),
    );
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_delete_prepend_and_append_keep_order() {
        let config: Mapping =
            serde_yaml::from_str("rules:\n- DOMAIN,a,DIRECT\n- DOMAIN,b,DIRECT\n- MATCH,PROXY\n")
                .unwrap();
        let seq = SeqMap {
            prepend: serde_yaml::from_str("- DOMAIN,pre,DIRECT\n").unwrap(),
            append: serde_yaml::from_str("- DOMAIN,post,DIRECT\n").unwrap(),
            delete: vec!["DOMAIN,a,DIRECT".into()],
        };
        let result = use_seq(seq, config, "rules");
        let rules: Vec<&str> = result["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            rules,
            [
                "DOMAIN,pre,DIRECT",
                "DOMAIN,b,DIRECT",
                "MATCH,PROXY",
                "DOMAIN,post,DIRECT"
            ]
        );
    }
}
