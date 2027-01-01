use super::{
    process::Running,
    storage::{unique_id, Version},
    Result,
};
use crate::mihomo::{
    models::RawProxiesResp,
    transport::{Endpoint, LOCAL},
};
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, TcpListener, UdpSocket},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub fn available(port: u16) -> Result<u16> {
    if port == 0 {
        // Prefer an unassigned port outside the OS ephemeral range so reboots
        // rarely collide with transient client sockets; fall back to port 0.
        let mut seed = [0u8; 16];
        if getrandom::fill(&mut seed).is_ok() {
            for &[a, b] in seed.as_chunks::<2>().0 {
                let candidate = 18000 + (u16::from_le_bytes([a, b]) % 20000);
                if let Ok(_listener) = TcpListener::bind((HOST, candidate)) {
                    if UdpSocket::bind((HOST, candidate)).is_ok() {
                        return Ok(candidate);
                    }
                }
            }
        }
    }
    for _ in 0..8 {
        let listener = TcpListener::bind((HOST, port)).map_err(|_| "tcp_conflict")?;
        let assigned = listener.local_addr().map_err(|_| "tcp_conflict")?.port();
        if UdpSocket::bind((HOST, assigned)).is_ok() {
            return Ok(assigned);
        }
        if port != 0 {
            break;
        }
    }
    Err("udp_conflict".into())
}

// A listening port and a successful GET /configs are insufficient. Require
// BOTH bound sockets to be held by the live process we spawned.
#[cfg(target_os = "macos")]
fn owns(pid: u32, port: u16) -> bool {
    let Ok(out) = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-a", "-p", &pid.to_string(), "-i", "-FpnP"])
        .output()
    else {
        return false;
    };
    let expected = format!("n127.0.0.1:{port}");
    let (mut tcp, mut udp, mut protocol) = (false, false, "");
    let output = String::from_utf8_lossy(&out.stdout);
    for line in output.lines() {
        if line.starts_with('P') {
            protocol = line;
        }
        if line == expected {
            tcp |= protocol == "PTCP";
            udp |= protocol == "PUDP";
        }
    }
    tcp && udp
}

#[cfg(target_os = "linux")]
fn owns(pid: u32, port: u16) -> bool {
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    let sockets: std::collections::HashSet<_> = fds
        .flatten()
        .filter_map(|f| std::fs::read_link(f.path()).ok())
        .collect();
    ["tcp", "udp"].iter().all(|kind| {
        let Ok(table) = std::fs::read_to_string(format!("/proc/{pid}/net/{kind}")) else {
            return false;
        };
        table.lines().any(|s| {
            let fields: Vec<_> = s.split_whitespace().collect();
            fields.len() > 9
                && fields[1] == format!("0100007F:{port:04X}")
                && (*kind != "tcp" || fields[3] == "0A")
                && sockets.contains(std::path::Path::new(&format!("socket:[{}]", fields[9])))
        })
    })
}

#[cfg(windows)]
fn owns(pid: u32, port: u16) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let Ok(out) =
        std::process::Command::new(std::path::PathBuf::from(root).join("System32/netstat.exe"))
            .args(["-ano"])
            .creation_flags(0x08000000)
            .output()
    else {
        return false;
    };
    let output = String::from_utf8_lossy(&out.stdout);
    ["TCP", "UDP"].iter().all(|kind| {
        output.lines().any(|line| {
            let cols: Vec<_> = line.split_whitespace().collect();
            let listening = if *kind == "TCP" {
                cols.len() >= 5 && cols[2] == "0.0.0.0:0"
            } else {
                cols.len() >= 4
            };
            listening
                && cols[0] == *kind
                && cols[1] == format!("127.0.0.1:{port}")
                && cols.last().and_then(|s| s.parse::<u32>().ok()) == Some(pid)
        })
    })
}

async fn socks(port: u16) -> std::io::Result<TcpStream> {
    let mut conn = TcpStream::connect((HOST, port)).await?;
    conn.write_all(&[5, 1, 0]).await?;
    let mut reply = [0u8; 2];
    conn.read_exact(&mut reply).await?;
    if reply != [5, 0] {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(conn)
}

fn ipv4_cidr_contains_loopback(cidr: &str) -> Option<bool> {
    let (addr, prefix) = cidr.split_once('/')?;
    let ip: Ipv4Addr = addr.trim().parse().ok()?;
    let prefix: u8 = prefix.trim().parse().ok()?;
    if prefix > 32 {
        return None;
    }
    let mask = if prefix == 0 {
        0u32
    } else {
        !0u32 << (32 - prefix)
    };
    Some((u32::from(ip) & mask) == (u32::from(HOST) & mask))
}

fn dst_port_matches(spec: &str, port: u16) -> Option<bool> {
    let mut matched = false;
    for part in spec.split('/').map(str::trim) {
        if part.is_empty() {
            return None;
        }
        if let Some((start, end)) = part.split_once('-') {
            let lo: u16 = start.trim().parse().ok()?;
            let hi: u16 = end.trim().parse().ok()?;
            if lo > hi {
                return None;
            }
            // Port 0 is the pre-bind sentinel; never assume a range cannot cover
            // the ephemeral listener we will bind later.
            if port == 0 {
                return None;
            }
            if (lo..=hi).contains(&port) {
                matched = true;
            }
        } else {
            let p: u16 = part.parse().ok()?;
            if port != 0 && p == port {
                matched = true;
            }
        }
    }
    Some(matched)
}

fn policy_resolves_to_direct(
    doc: &serde_yaml::Value,
    policy: &str,
    selected: Option<&std::collections::BTreeMap<String, String>>,
) -> bool {
    let mut current = policy.trim();
    let mut visited = std::collections::HashSet::new();
    for _ in 0..8 {
        if current.eq_ignore_ascii_case("DIRECT") {
            return true;
        }
        if !visited.insert(current) {
            return false;
        }
        let Some(groups) = doc["proxy-groups"].as_sequence() else {
            return false;
        };
        let Some(group) = groups
            .iter()
            .find(|g| g["name"].as_str().is_some_and(|n| n == current))
        else {
            return false;
        };
        let Some(kind) = group["type"].as_str() else {
            return false;
        };
        if !kind.eq_ignore_ascii_case("select") {
            return false;
        }
        if !group["use"].is_null()
            || group["include-all"].as_bool().unwrap_or(false)
            || group["include-all-proxies"].as_bool().unwrap_or(false)
            || group["include-all-providers"].as_bool().unwrap_or(false)
        {
            return false;
        }
        let next = selected
            .and_then(|map| map.get(current).map(String::as_str))
            .or_else(|| group["default-selected"].as_str())
            .or_else(|| {
                group["proxies"]
                    .as_sequence()
                    .and_then(|list| list.first())
                    .and_then(serde_yaml::Value::as_str)
            })
            .map(str::trim);
        match next {
            Some(target) => current = target,
            None => return false,
        }
    }
    false
}

// Only send a nonce to our own TCP IPv4 loopback listener when the effective
// rule is provably DIRECT. The probe uses SOCKS5 ATYP=IPv4 (empty Host) with a
// random hex payload, so domain-only, IPv6-only, and UDP-only rules cannot
// match it. Any ambiguous rule (e.g. classical/ipcidr RULE-SET, PROCESS-NAME,
// or unknown GEOIP) conservatively returns false.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn allows_loopback(doc: &serde_yaml::Value, mode: &str, port: u16) -> bool {
    allows_loopback_with_selected(doc, mode, port, None)
}

pub(super) fn allows_loopback_with_selected(
    doc: &serde_yaml::Value,
    mode: &str,
    port: u16,
    selected: Option<&std::collections::BTreeMap<String, String>>,
) -> bool {
    if !mode.eq_ignore_ascii_case("rule") {
        return mode.eq_ignore_ascii_case("direct");
    }
    for rule in doc["rules"].as_sequence().into_iter().flatten() {
        let mut fields = rule.as_str().unwrap_or("").split(',').map(str::trim);
        let Some(kind) = fields.next() else {
            return false;
        };
        let kind = kind.to_ascii_uppercase();
        match kind.as_str() {
            "DOMAIN" | "DOMAIN-SUFFIX" | "DOMAIN-KEYWORD" | "DOMAIN-REGEX" | "DOMAIN-WILDCARD"
            | "GEOSITE" | "IP-CIDR6" | "SRC-IP-CIDR6" => continue,
            "RULE-SET" => {
                let Some(name) = fields.next() else {
                    return false;
                };
                if doc["rule-providers"][name]["behavior"]
                    .as_str()
                    .is_some_and(|b| b.eq_ignore_ascii_case("domain"))
                {
                    continue;
                }
                return false;
            }
            "NETWORK" => match (fields.next(), fields.next()) {
                (Some(net), _) if net.eq_ignore_ascii_case("udp") => continue,
                (Some(net), Some(policy)) if net.eq_ignore_ascii_case("tcp") => {
                    return policy_resolves_to_direct(doc, policy, selected)
                }
                _ => return false,
            },
            "DST-PORT" => match (fields.next(), fields.next()) {
                (Some(dst), Some(policy)) => match dst_port_matches(dst, port) {
                    Some(false) => continue,
                    Some(true) => return policy_resolves_to_direct(doc, policy, selected),
                    None => return false,
                },
                _ => return false,
            },
            "IP-CIDR" | "SRC-IP-CIDR" => match (fields.next(), fields.next()) {
                (Some(cidr), Some(policy)) => match ipv4_cidr_contains_loopback(cidr) {
                    Some(false) => continue,
                    Some(true) => return policy_resolves_to_direct(doc, policy, selected),
                    None => return false,
                },
                _ => return false,
            },
            "GEOIP" => match (fields.next(), fields.next()) {
                // Mihomo's GEOIP,LAN and GEOIP,PRIVATE check private + loopback IPs.
                (Some(code), Some(policy))
                    if code.eq_ignore_ascii_case("LAN") || code.eq_ignore_ascii_case("PRIVATE") =>
                {
                    return policy_resolves_to_direct(doc, policy, selected)
                }
                // Two-letter ISO country codes (e.g. CN, US) never contain 127.0.0.1.
                (Some(code), Some(_))
                    if code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()) =>
                {
                    continue
                }
                _ => return false,
            },
            "MATCH" | "FINAL" => {
                return fields
                    .next()
                    .is_some_and(|policy| policy_resolves_to_direct(doc, policy, selected));
            }
            _ => return false,
        }
    }
    false
}

async fn loopback(mut conn: TcpStream, server: tokio::net::TcpListener) -> std::io::Result<()> {
    let [a, b] = server.local_addr()?.port().to_be_bytes();
    conn.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, a, b]).await?;
    let mut response = [0u8; 10];
    conn.read_exact(&mut response).await?;
    if response[1] != 0 {
        return Err(std::io::ErrorKind::ConnectionRefused.into());
    }
    let token = unique_id();
    conn.write_all(token.as_bytes()).await?;
    let (mut peer, _) = server.accept().await?;
    let mut received = [0; 64];
    peer.read_exact(&mut received).await?;
    if token.as_bytes() != received {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub fn member(raw: &RawProxiesResp, group: &str, node: &str) -> Result<String> {
    let g = raw.proxies.get(group).ok_or("missing_group")?;
    if !g.node_type.eq_ignore_ascii_case("selector")
        || node == "COMPATIBLE"
        || !g
            .all
            .as_ref()
            .is_some_and(|members| members.iter().any(|n| n == node))
    {
        return Err("missing_member".into());
    }
    g.now.clone().ok_or("missing_member".into())
}

// A new profile revision may drop members. Restarts and rollbacks, in contrast,
// must reproduce every selection in their already verified runtime snapshot.
#[derive(Default)]
pub(super) struct ProfileSelections {
    pub saved: BTreeMap<String, String>,
    live: BTreeMap<String, String>,
    pub partial: bool,
}

impl ProfileSelections {
    pub async fn capture(&mut self, e: &Endpoint) -> Result<()> {
        let raw = e
            .client
            .fetch_proxies(LOCAL, "")
            .await
            .map_err(|_| "ipc_unavailable")?;
        for (name, group) in &raw.proxies {
            if let Some(node) = &group.now {
                if member(&raw, name, node).is_ok() {
                    self.live.insert(name.clone(), node.clone());
                }
            }
        }
        Ok(())
    }

    fn resolve(&mut self, raw: &RawProxiesResp) -> &BTreeMap<String, String> {
        // Prefer the actual manual selector when refreshing the same source.
        // Do not turn unchanged defaults into explicit choices or pin URLTest.
        for (group, node) in std::mem::take(&mut self.live) {
            if let Ok(default) = member(raw, &group, &node) {
                if node != default || self.saved.contains_key(&group) {
                    self.saved.insert(group, node);
                }
            }
        }
        let count = self.saved.len();
        self.saved
            .retain(|group, node| member(raw, group, node).is_ok());
        self.partial = self.saved.len() != count;
        &self.saved
    }
}

pub async fn set_member(e: &Endpoint, group: &str, node: &str) -> Result<()> {
    e.client
        .select_proxy(&e.url, &e.secret, group, node)
        .await
        .map_err(|_| "select")?;
    let raw = e
        .client
        .fetch_proxies(&e.url, &e.secret)
        .await
        .map_err(|_| "ipc_unavailable")?;
    if member(&raw, group, node)? != node {
        return Err("select".into());
    }
    Ok(())
}
pub async fn set_mode(e: &Endpoint, mode: &str) -> Result<()> {
    e.client
        .set_proxy_mode(&e.url, &e.secret, mode)
        .await
        .map_err(|_| "mode")?;
    let cfg = e
        .client
        .fetch_configs(&e.url, &e.secret)
        .await
        .map_err(|_| "ipc_unavailable")?;
    if !cfg.mode.eq_ignore_ascii_case(mode) {
        return Err("mode".into());
    }
    Ok(())
}

pub async fn providers(e: &Endpoint, v: &Version) -> Result<()> {
    for (kind, resource) in [
        ("proxy-providers", "providers/proxies"),
        ("rule-providers", "providers/rules"),
    ] {
        if !v.caches.iter().any(|c| c.kind == kind) {
            continue;
        }
        let resp = e.client.local_json(resource).await?;
        for c in v.caches.iter().filter(|c| c.kind == kind) {
            let p = &resp["providers"][&c.name];
            if if kind == "proxy-providers" {
                p["proxies"].as_array().is_none_or(Vec::is_empty)
            } else {
                p["ruleCount"].as_u64().unwrap_or_default() == 0
            } {
                return Err("empty_provider".into());
            }
        }
    }
    Ok(())
}

pub async fn providers_and_groups(e: &Endpoint, v: &Version, yaml: &[u8]) -> Result<()> {
    providers(e, v).await?;
    let raw = e
        .client
        .fetch_proxies(LOCAL, "")
        .await
        .map_err(|_| "ipc_unavailable")?;
    let doc: serde_yaml::Value = serde_yaml::from_slice(yaml).map_err(|_| "yaml")?;
    for group in doc["proxy-groups"].as_sequence().into_iter().flatten() {
        let name = group["name"].as_str().ok_or("missing_group")?;
        let actual = raw.proxies.get(name).ok_or("missing_group")?;
        if actual
            .all
            .as_ref()
            .is_none_or(|nodes| nodes.iter().all(|n| n == "COMPATIBLE"))
            || actual.now.as_deref() == Some("COMPATIBLE")
        {
            return Err("empty_group".into());
        }
        if let Some(expected) = group["default-selected"].as_str() {
            if !v.selected.contains_key(name) && actual.now.as_deref() != Some(expected) {
                return Err("missing_member".into());
            }
        }
    }
    for (group, node) in &v.selected {
        member(&raw, group, node)?;
    }
    Ok(())
}

pub(super) async fn running(
    child: &Running,
    v: &Version,
    yaml: &[u8],
    choices: Option<&mut ProfileSelections>,
) -> Result<bool> {
    let e = &child.endpoint;
    let c = &e.client;
    let pid = child.pid;
    let port = v.port;
    for _ in 0..100 {
        if !child.alive() {
            return Err("child_exited".into());
        }
        if c.fetch_configs(LOCAL, "")
            .await
            .is_ok_and(|cfg| cfg.mixed_port == port)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if c.fetch_version(LOCAL, "")
        .await
        .map_err(|_| "ipc_unavailable")?
        != include_version()
    {
        return Err("binary".into());
    }
    if !tokio::task::spawn_blocking(move || owns(pid, port))
        .await
        .unwrap_or(false)
        || !child.alive()
    {
        return Err("port_owner".into());
    }
    let cfg = c
        .fetch_configs(LOCAL, "")
        .await
        .map_err(|_| "ipc_unavailable")?;
    if cfg.mixed_port != port || cfg.port != 0 {
        return Err("port_owner".into());
    }
    // Mihomo binds Mixed before its provider initialization completes.
    // Wait only during activation. Steady-state checks remain on demand.
    for attempt in 0..=6 {
        match providers(e, v).await {
            Ok(()) => break,
            Err(reason) if reason == "empty_provider" && attempt < 6 => {
                tokio::time::sleep(Duration::from_millis(50 << attempt.min(3))).await;
            }
            Err(reason) => return Err(reason),
        }
    }
    let raw = c
        .fetch_proxies(LOCAL, "")
        .await
        .map_err(|_| "ipc_unavailable")?;
    let selected = match choices {
        Some(choices) => choices.resolve(&raw),
        None => &v.selected,
    };
    let doc: serde_yaml::Value = serde_yaml::from_slice(yaml).map_err(|_| "yaml")?;
    if v.mode == "rule" {
        let rules = c.local_rules().await?;
        if rules.len() != v.draft.rules || rules.is_empty() {
            return Err("rules_mismatch".into());
        }
        for (configured, loaded) in doc["rules"].as_sequence().into_iter().flatten().zip(&rules) {
            let spec = configured.as_str().ok_or("rules_mismatch")?;
            let mut parts = spec.split(',').map(str::trim);
            let kind = parts.next().map(str::to_ascii_uppercase);
            let expected = match kind.as_deref() {
                Some("MATCH") => parts.next(),
                Some("DST-PORT" | "IP-CIDR" | "DOMAIN" | "DOMAIN-SUFFIX" | "RULE-SET") => {
                    parts.nth(1)
                }
                _ => continue,
            };
            if expected != Some(loaded.proxy.as_str()) {
                return Err("rules_mismatch".into());
            }
        }
    }
    for group in doc["proxy-groups"].as_sequence().into_iter().flatten() {
        let name = group["name"].as_str().ok_or("missing_group")?;
        let actual = raw.proxies.get(name).ok_or("missing_group")?;
        if actual
            .all
            .as_ref()
            .is_none_or(|nodes| nodes.iter().all(|n| n == "COMPATIBLE"))
            || actual.now.as_deref() == Some("COMPATIBLE")
        {
            return Err("empty_group".into());
        }
        if let Some(expected) = group["default-selected"].as_str() {
            if !selected.contains_key(name) && actual.now.as_deref() != Some(expected) {
                return Err("missing_member".into());
            }
        }
    }
    for (group, node) in selected {
        if member(&raw, group, node)? != *node {
            set_member(e, group, node).await?
        }
    }
    if !cfg.mode.eq_ignore_ascii_case(&v.mode) {
        set_mode(e, &v.mode).await?
    }
    let server = tokio::net::TcpListener::bind((HOST, 0))
        .await
        .map_err(|_| "probe_failed")?;
    let direct = allows_loopback_with_selected(
        &doc,
        &v.mode,
        server.local_addr().map_err(|_| "probe_failed")?.port(),
        Some(selected),
    );
    // Never send a self-test through an unknown proxy to its own localhost.
    // Report the limited scope if the user's policy cannot prove a local path.
    tokio::time::timeout(Duration::from_secs(3), async {
        let stream = socks(port).await?;
        if direct {
            loopback(stream, server).await?
        }
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(|_| "probe_timeout")?
    .map_err(|_| "probe_failed")?;
    if !child.alive() {
        return Err("child_exited".into());
    }
    Ok(direct)
}

pub fn include_version() -> String {
    serde_json::from_str::<serde_json::Value>(include_str!("../../core-assets.json")).unwrap()
        ["version"]
        .as_str()
        .unwrap()
        .to_string()
}
