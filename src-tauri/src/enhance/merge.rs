use serde_yaml::{Mapping, Value};

fn deep_merge(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Mapping(base_map), Value::Mapping(overlay_map)) => {
            for (key, value) in overlay_map {
                if let Some(existing) = base_map.get_mut(&key) {
                    deep_merge(existing, value);
                } else {
                    base_map.insert(key, value);
                }
            }
        }
        (base, overlay) => *base = overlay,
    }
}

fn lowercase_keys(merge: Mapping) -> Mapping {
    let mut lowercased = Mapping::new();
    for (key, value) in merge {
        let mut key = match key {
            serde_yaml::Value::String(key) => key,
            key => {
                let Some(key) = key.as_str() else {
                    continue;
                };
                key.to_owned()
            }
        };
        key.make_ascii_lowercase();
        lowercased.insert(serde_yaml::Value::String(key), value);
    }
    lowercased
}

pub fn use_merge(merge: Mapping, mut config: Mapping) -> Mapping {
    for (key, value) in lowercase_keys(merge) {
        match (config.get_mut(&key), value) {
            (Some(Value::Mapping(existing)), Value::Mapping(overlay))
                if key.as_str() == Some("dns") =>
            {
                existing.extend(overlay);
            }
            (Some(existing), value) if key.as_str() != Some("hosts") => {
                deep_merge(existing, value);
            }
            (_, value) => {
                config.insert(key, value);
            }
        }
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_replaces_arrays_extends_dns_and_replaces_hosts() {
        let merge: Mapping = serde_yaml::from_str(
            r#"
rules: [replace]
dns:
  enable: true
  nameserver-policy:
    new.example: 1.1.1.1
hosts:
  new.example: 192.0.2.2
tun:
  enable: true
"#,
        )
        .unwrap();
        let config: Mapping = serde_yaml::from_str(
            r#"
rules: [original]
dns:
  nameserver: [9.9.9.9]
  nameserver-policy:
    old.example: 8.8.8.8
hosts:
  old.example: 192.0.2.1
tun:
  mtu: 1500
"#,
        )
        .unwrap();
        let result = use_merge(merge, config);
        assert_eq!(result["rules"][0], "replace");
        assert_eq!(result["dns"]["nameserver"][0], "9.9.9.9");
        assert_eq!(result["dns"]["nameserver-policy"]["new.example"], "1.1.1.1");
        assert!(result["dns"]["nameserver-policy"]["old.example"].is_null());
        assert_eq!(result["hosts"]["new.example"], "192.0.2.2");
        assert!(result["hosts"]["old.example"].is_null());
        assert_eq!(result["tun"]["mtu"], 1500);
        assert_eq!(result["tun"]["enable"], true);
    }
}
