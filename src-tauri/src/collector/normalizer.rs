use crate::mihomo::models::ConnectionMeta;
use std::net::IpAddr;

/// Strip IPv6 square brackets (e.g. `[2001:db8::1]:443`) and trailing `:port`
/// from hostnames or IPv4 addresses while leaving bare IPv6 addresses intact.
fn strip_host_port_and_brackets(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end_bracket) = rest.find(']') {
            return &rest[..end_bracket];
        }
    }
    if trimmed.parse::<IpAddr>().is_ok() {
        return trimmed;
    }
    if let Some((host, port)) = trimmed.rsplit_once(':') {
        if !host.is_empty()
            && !host.contains(':')
            && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
        {
            return host;
        }
    }
    trimmed
}

/// Extract target identifier with strict fallback: sniffHost > host > destinationIP
/// and resolve eTLD+1 root domain via Public Suffix List (PSL).
pub fn extract_target_and_root(meta: &ConnectionMeta) -> (String, String, bool) {
    let candidate = if !meta.sniff_host.trim().is_empty() {
        meta.sniff_host.trim()
    } else if !meta.host.trim().is_empty() {
        meta.host.trim()
    } else if !meta.destination_ip.trim().is_empty() {
        meta.destination_ip.trim()
    } else {
        "unknown"
    };

    let stripped = strip_host_port_and_brackets(candidate);
    let lower = stripped.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty() {
        return ("unknown".to_string(), "unknown".to_string(), false);
    }
    if lower.parse::<IpAddr>().is_ok() {
        return (lower.clone(), lower, true);
    }

    let root = psl::domain_str(&lower)
        .map(ToString::to_string)
        .unwrap_or_else(|| lower.clone());

    (lower, root, false)
}

/// Parse Mihomo reverse `chains` array:
/// `chains[0]` = actual exit_node, `chains[last]` = top-level entry_group.
/// proxy_type: 0 = DIRECT/PASS/COMPATIBLE, 1 = PROXY (non-Direct billable), 2 = REJECT*.
pub fn classify_proxy_chains(chains: &[String]) -> (String, String, String, u8) {
    if chains.is_empty() {
        return (
            "DIRECT".to_string(),
            "DIRECT".to_string(),
            "DIRECT".to_string(),
            0,
        );
    }

    let exit_node = chains[0].trim();
    let exit_node = if exit_node.is_empty() {
        "DIRECT"
    } else {
        exit_node
    };
    let entry_group = chains
        .last()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(exit_node);

    let proxy_type = if exit_node.eq_ignore_ascii_case("DIRECT")
        || exit_node.eq_ignore_ascii_case("PASS")
        || exit_node.eq_ignore_ascii_case("COMPATIBLE")
    {
        0
    } else if exit_node.eq_ignore_ascii_case("REJECT")
        || exit_node.eq_ignore_ascii_case("REJECT-DROP")
        || exit_node.eq_ignore_ascii_case("REJECT-TINYGIF")
        || exit_node.eq_ignore_ascii_case("REJECT-NO-DROP")
    {
        2
    } else {
        1
    };

    let mut forward: Vec<&str> = chains.iter().rev().map(|s| s.trim()).collect();
    forward.dedup();
    let chain_full = forward.join(" > ");

    (
        exit_node.to_string(),
        entry_group.to_string(),
        chain_full,
        proxy_type,
    )
}

pub fn normalize_rule(rule_type: &str, rule_payload: &str) -> (String, String, String) {
    let rtype = if rule_type.trim().is_empty() {
        "MATCH"
    } else {
        rule_type.trim()
    };
    let payload = rule_payload.trim();
    let full = if payload.is_empty() {
        rtype.to_string()
    } else {
        format!("{rtype},{payload}")
    };
    (full, rtype.to_string(), payload.to_string())
}

pub fn encode_protocol(network: &str) -> u8 {
    if network.eq_ignore_ascii_case("tcp") {
        1
    } else if network.eq_ignore_ascii_case("udp") {
        2
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_proxy_chains, extract_target_and_root};
    use crate::mihomo::models::ConnectionMeta;

    fn meta_with_host(host: &str) -> ConnectionMeta {
        ConnectionMeta {
            host: host.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn normalizes_ports_and_ipv6_brackets() {
        assert_eq!(
            extract_target_and_root(&meta_with_host("api.example.com:8443")),
            (
                "api.example.com".to_string(),
                "example.com".to_string(),
                false
            )
        );
        assert_eq!(
            extract_target_and_root(&meta_with_host("API.Example.COM.:443")),
            (
                "api.example.com".to_string(),
                "example.com".to_string(),
                false
            )
        );
        assert_eq!(
            extract_target_and_root(&meta_with_host("[2001:db8::1]:443")),
            ("2001:db8::1".to_string(), "2001:db8::1".to_string(), true)
        );
        assert_eq!(
            extract_target_and_root(&meta_with_host("[2001:DB8::1]")),
            ("2001:db8::1".to_string(), "2001:db8::1".to_string(), true)
        );
        assert_eq!(
            extract_target_and_root(&meta_with_host("2001:db8::1")),
            ("2001:db8::1".to_string(), "2001:db8::1".to_string(), true)
        );
        assert_eq!(
            extract_target_and_root(&meta_with_host("1.1.1.1:443")),
            ("1.1.1.1".to_string(), "1.1.1.1".to_string(), true)
        );
    }

    #[test]
    fn classifies_mihomo_builtin_direct_and_reject_outbounds() {
        assert_eq!(classify_proxy_chains(&["DIRECT".into()]).3, 0);
        assert_eq!(classify_proxy_chains(&["PASS".into()]).3, 0);
        assert_eq!(
            classify_proxy_chains(&["COMPATIBLE".into(), "Proxy".into()]).3,
            0
        );
        assert_eq!(classify_proxy_chains(&["REJECT".into()]).3, 2);
        assert_eq!(classify_proxy_chains(&["REJECT-DROP".into()]).3, 2);
        assert_eq!(
            classify_proxy_chains(&["REJECT-TINYGIF".into(), "Ads".into()]).3,
            2
        );
        assert_eq!(classify_proxy_chains(&["REJECT-NO-DROP".into()]).3, 2);
        assert_eq!(
            classify_proxy_chains(&["HK-01".into(), "Proxy".into()]).3,
            1
        );
    }
}
