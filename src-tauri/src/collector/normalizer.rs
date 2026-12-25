use crate::mihomo::models::ConnectionMeta;
use std::net::IpAddr;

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

    let lower = candidate.trim_end_matches('.').to_ascii_lowercase();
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
/// proxy_type: 0 = DIRECT/PASS, 1 = PROXY (non-Direct billable), 2 = REJECT.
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

    let proxy_type =
        if exit_node.eq_ignore_ascii_case("DIRECT") || exit_node.eq_ignore_ascii_case("PASS") {
            0
        } else if exit_node.eq_ignore_ascii_case("REJECT")
            || exit_node.eq_ignore_ascii_case("REJECT-DROP")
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
