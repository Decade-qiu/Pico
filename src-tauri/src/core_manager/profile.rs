use super::{digest::digest, storage::*, Result};
use crate::collector::app_resolver::should_disable_managed_find_process;
use crate::mihomo::client::normalize_proxy_mode;
use serde_yaml::{Mapping, Value};
use std::{path::Path, time::Duration};

pub const LIMIT: usize = 8 * 1024 * 1024;

// The path comes only from the native picker. Neither paths nor profile
// contents cross the WebView boundary. Bound the read even for a growing file.
pub fn read_profile(path: &Path) -> Result<String> {
    use std::io::Read;
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("unsafe_path".into());
    }
    let mut file = std::fs::File::options();
    file.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        file.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = file.open(path).map_err(|_| "missing_file")?;
    let info = file.metadata().map_err(|_| "missing_file")?;
    if !info.is_file() || info.len() > LIMIT as u64 {
        return Err("too_large".into());
    }
    let mut text = String::new();
    file.take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| "yaml")?;
    if text.len() > LIMIT {
        return Err("too_large".into());
    }
    Ok(text)
}

pub async fn download(url: &str) -> Result<Vec<u8>> {
    download_bounded(url, LIMIT).await
}

pub(super) async fn download_bounded(url: &str, limit: usize) -> Result<Vec<u8>> {
    let url = url::Url::parse(url.trim()).map_err(|_| "invalid_url")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("invalid_url".into());
    }
    let origin = url.origin();
    let client = reqwest::Client::builder()
        .no_proxy()
        .user_agent("clash.meta")
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() > 3
                || a.url().origin() != origin
                || !a.url().username().is_empty()
                || a.url().password().is_some()
            {
                a.stop()
            } else {
                a.follow()
            }
        }))
        .build()
        .map_err(|_| "download")?;
    let mut resp = client.get(url).send().await.map_err(|_| "download")?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n > limit as u64) {
        return Err("download".into());
    }
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "download")? {
        if data.len() + chunk.len() > limit {
            return Err("too_large".into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn inspect(v: &Value, depth: u8, budget: &mut usize, remaining: &mut usize) -> Result<()> {
    if depth > 48 || *budget == 0 {
        return Err("too_large".into());
    }
    *budget -= 1;
    match v {
        Value::Mapping(map) => {
            for (key, value) in map {
                let key = key.as_str().ok_or("yaml_key")?;
                *remaining = remaining.checked_sub(key.len()).ok_or("too_large")?;
                if key.contains('\0') {
                    return Err("yaml_key".into());
                }
                inspect(value, depth + 1, budget, remaining)?;
            }
        }
        Value::Sequence(seq) => {
            for value in seq {
                inspect(value, depth + 1, budget, remaining)?
            }
        }
        Value::String(s) => *remaining = remaining.checked_sub(s.len()).ok_or("too_large")?,
        Value::Tagged(_) => return Err("yaml_tag".into()),
        _ => {}
    }
    Ok(())
}
pub(crate) fn clash_mapping(value: &Value) -> bool {
    value["proxies"].is_sequence()
        || value["proxy-providers"].is_mapping()
        || value["rules"].is_sequence()
}

fn strip_bom_bytes(bytes: &[u8]) -> Result<Vec<u8>> {
    let body = std::str::from_utf8(bytes)
        .map_err(|_| "yaml")?
        .trim_start_matches('\u{feff}');
    Ok(body.as_bytes().to_vec())
}

fn inflate(bytes: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = flate2::read::GzDecoder::new(bytes).take(LIMIT as u64 + 1);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).map_err(|_| "yaml")?;
        if out.len() > LIMIT {
            return Err("too_large".into());
        }
        return Ok(out);
    }
    if bytes.len() >= 2 && bytes[0] == 0x78 && matches!(bytes[1], 0x01 | 0x9c | 0xda) {
        let mut decoder = flate2::read::ZlibDecoder::new(bytes).take(LIMIT as u64 + 1);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).map_err(|_| "yaml")?;
        if out.len() > LIMIT {
            return Err("too_large".into());
        }
        return Ok(out);
    }
    Ok(bytes.to_vec())
}

fn decode_base64_text(bytes: &[u8]) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes).map_err(|_| "yaml")?.trim();
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return Err("yaml".into());
    }
    let decoded = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &compact)
        .or_else(|_| base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE, &compact))
        .or_else(|_| {
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD_NO_PAD, &compact)
        })
        .or_else(|_| {
            base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &compact)
        })
        .map_err(|_| "yaml")?;
    if decoded.len() > LIMIT {
        return Err("too_large".into());
    }
    Ok(decoded)
}

pub fn decode_subscription(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() > LIMIT {
        return Err("too_large".into());
    }
    let mut current = inflate(bytes)?;
    for _ in 0..4 {
        if let Ok(parsed) = parse(&current) {
            if clash_mapping(&parsed) {
                return strip_bom_bytes(&current);
            }
        }
        if let Ok(decoded) = decode_base64_text(&current) {
            current = inflate(&decoded)?;
            continue;
        }
        break;
    }
    Err("yaml".into())
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > LIMIT {
        return Err("too_large".into());
    }
    let body = std::str::from_utf8(bytes)
        .map_err(|_| "yaml")?
        .trim_start_matches('\u{feff}');
    if body.trim_start().starts_with('<') {
        return Err("yaml".into());
    }
    let mut v: Value = serde_yaml::from_str(body).map_err(|e| {
        e.location()
            .map_or("yaml".into(), |l| format!("yaml@{}", l.line()))
    })?;
    inspect(&v, 0, &mut 350000, &mut (2 * LIMIT))?;
    v.apply_merge().map_err(|_| "yaml_merge")?;
    inspect(&v, 0, &mut 350000, &mut (2 * LIMIT))?;
    if !v.is_mapping() {
        return Err("yaml".into());
    }
    Ok(v)
}

const OWNED: &[&str] = &[
    "port",
    "socks-port",
    "redir-port",
    "tproxy-port",
    "mixed-port",
    "bind-address",
    "allow-lan",
    "authentication",
    "skip-auth-prefixes",
    "lan-allowed-ips",
    "lan-disallowed-ips",
    "secret",
    "external-doh-server",
    "geox-url",
    "geo-auto-update",
    "tls",
    "tun",
    "iptables",
    "tuic-server",
    "listeners",
    "tunnels",
    "ss-config",
    "vmess-config",
];
fn managed(k: &str) -> bool {
    OWNED.contains(&k) || k.starts_with("external-")
}

fn uses_files(value: &Value, wireguard: bool) -> bool {
    match value {
        Value::Mapping(m) => m.iter().any(|(key, item)| {
            match key
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "certificate" | "state-dir" | "ca-file" | "listeners" | "client-cert"
                | "client-key" | "path-in-bundle" => true,
                "private-key" => !wireguard,
                _ => uses_files(item, false),
            }
        }),
        Value::Sequence(seq) => seq.iter().any(|item| uses_files(item, false)),
        _ => false,
    }
}

fn check_nodes(nodes: &Value) -> Result<()> {
    if nodes.is_null() {
        return Ok(());
    }
    for n in nodes.as_sequence().ok_or("yaml")? {
        let kind = n["type"].as_str().ok_or("yaml")?.to_ascii_lowercase();
        if matches!(
            kind.as_str(),
            "tailscale" | "zerotier" | "easytier" | "openvpn"
        ) || uses_files(n, kind == "wireguard")
        {
            return Err("file_access".into());
        }
    }
    Ok(())
}

fn validate(v: &Value) -> Result<()> {
    if ["tun", "iptables", "tuic-server"]
        .iter()
        .any(|k| !matches!(&v[*k]["enable"], Value::Null | Value::Bool(false)))
        || !matches!(
            v["ntp"]["write-to-system"],
            Value::Null | Value::Bool(false)
        )
        || ["listeners", "tunnels"]
            .iter()
            .any(|k| !v[*k].is_null() && !v[*k].as_sequence().is_some_and(Vec::is_empty))
        || ["ss-config", "vmess-config"]
            .iter()
            .any(|k| !v[*k].as_str().unwrap_or_default().is_empty())
        || !v["script"].is_null()
        || !v["proxy_chains"].is_null()
        || !v["tls"].is_null()
    {
        return Err("host_access".into());
    }
    if !v["proxies"].is_sequence()
        && !v["proxy-providers"].is_mapping()
        && !v["rules"].is_sequence()
    {
        return Err("no_rules".into());
    }
    check_nodes(&v["proxies"])?;
    let mode = normalize_proxy_mode(v["mode"].as_str().unwrap_or("rule")).ok_or("invalid_mode")?;
    if mode == "rule" && v["rules"].as_sequence().is_none_or(Vec::is_empty) {
        return Err("no_rules".into());
    }
    if mode == "global"
        && v["proxy-groups"].as_sequence().is_none_or(|groups| {
            !groups
                .iter()
                .any(|g| g["name"] == "GLOBAL" && g["default-selected"].is_string())
        })
    {
        return Err("global_target".into());
    }
    if let Some(groups) = v["proxy-groups"].as_sequence() {
        for group in groups {
            if group["proxies"].as_sequence().is_none_or(Vec::is_empty)
                && group["use"].as_sequence().is_none_or(Vec::is_empty)
                && ![
                    "include-all",
                    "include-all-proxies",
                    "include-all-providers",
                ]
                .iter()
                .any(|k| group[*k] == true)
                && !group["empty-fallback"].is_string()
            {
                return Err("empty_group".into());
            }
        }
    }
    for key in ["proxy-providers", "rule-providers"] {
        if v[key].is_null() {
            continue;
        }
        let map = v[key].as_mapping().ok_or("provider")?;
        if map.len() > 128 {
            return Err("too_large".into());
        }
        for item in map.values() {
            if !item["path-in-bundle"].is_null() || uses_files(&item["override"], false) {
                return Err("file_access".into());
            }
            match item["type"].as_str() {
                Some("inline") => {
                    if item["payload"].as_sequence().is_none_or(Vec::is_empty) {
                        return Err("empty_provider".into());
                    }
                    if key == "proxy-providers" {
                        check_nodes(&item["payload"])?
                    }
                }
                Some("http")
                    if item["url"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://")) =>
                {
                    if !item["proxy"].is_null() && item["proxy"] != "DIRECT"
                        || !item["header"].is_null()
                    {
                        return Err("provider_policy".into());
                    }
                }
                _ => return Err("file_access".into()),
            }
        }
    }
    Ok(())
}

pub fn preview(bytes: &[u8], source: &str, force_always: bool) -> Result<Draft> {
    let v = parse(bytes)?;
    let mut overrides = Vec::new();
    for key in v.as_mapping().unwrap().keys().filter_map(Value::as_str) {
        if OWNED.contains(&key) {
            overrides.push(key.to_string())
        } else if key.starts_with("external-") && !overrides.iter().any(|s| s == "external-*") {
            overrides.push("external-*".into())
        }
    }
    for (a, b) in [("dns", "listen"), ("profile", "store-selected")] {
        if !v[a][b].is_null() {
            overrides.push(format!("{a}.{b}"))
        }
    }
    if !v["rule-providers"].is_null() || !v["proxy-providers"].is_null() {
        overrides.push("providers.path".into())
    }
    let raw_process_mode = match v["find-process-mode"].as_str() {
        Some(m) if m.eq_ignore_ascii_case("off") => "off",
        Some(m) if m.eq_ignore_ascii_case("strict") => "strict",
        _ => "always",
    };
    let process_mode = if should_disable_managed_find_process() {
        if raw_process_mode != "off" {
            overrides.push("find-process-mode".into());
        }
        "off"
    } else if force_always {
        if raw_process_mode != "always" {
            overrides.push("find-process-mode".into());
        }
        "always"
    } else {
        raw_process_mode
    };
    let size = |k: &str| v[k].as_sequence().map_or(0, Vec::len);
    Ok(Draft {
        id: digest(bytes),
        source: source.into(),
        nodes: size("proxies"),
        groups: size("proxy-groups"),
        rules: size("rules"),
        providers: ["proxy-providers", "rule-providers"]
            .iter()
            .map(|k| v[*k].as_mapping().map_or(0, Mapping::len))
            .sum(),
        overrides,
        process_mode: process_mode.into(),
        issue: validate(&v).err(),
    })
}

pub fn store(root: &Path, d: &Draft, bytes: &[u8]) -> Result<()> {
    let dir = root.join("profiles").join(&d.id);
    private_dir(&dir)?;
    let path = dir.join("original.yaml");
    if path.exists() {
        checked_bytes(&path, &d.id)?;
    } else {
        atomic(&path, bytes)?
    }
    Ok(())
}

pub fn needs_process_mode_rerender(
    root: &Path,
    active: &Version,
    rendered_bytes: &[u8],
    force_always: bool,
) -> bool {
    let Ok(rendered) = serde_yaml::from_slice::<Value>(rendered_bytes) else {
        return false;
    };
    let current = rendered["find-process-mode"].as_str().unwrap_or("");
    if should_disable_managed_find_process() {
        return !current.eq_ignore_ascii_case("off");
    }
    if force_always {
        return !current.eq_ignore_ascii_case("always");
    }
    let raw_path = root
        .join("profiles")
        .join(&active.draft.id)
        .join("original.yaml");
    let Ok(raw_bytes) = checked_bytes(&raw_path, &active.draft.id) else {
        return false;
    };
    let Ok(orig) = parse(&raw_bytes) else {
        return false;
    };
    let expected = match orig["find-process-mode"].as_str() {
        Some(m) if m.eq_ignore_ascii_case("off") => "off",
        Some(m) if m.eq_ignore_ascii_case("strict") => "strict",
        _ => "always",
    };
    !current.eq_ignore_ascii_case(expected)
}

pub fn render(root: &Path, d: &Draft, port: u16, force_always: bool) -> Result<(Version, Vec<u8>)> {
    let dir = root.join("profiles").join(&d.id);
    check(&dir, true)?;
    let raw = checked_bytes(&dir.join("original.yaml"), &d.id)?;
    let mut v = parse(&raw)?;
    validate(&v)?;
    let id = unique_id();
    let mode = normalize_proxy_mode(v["mode"].as_str().unwrap_or("rule")).ok_or("invalid_mode")?;
    let map = v.as_mapping_mut().unwrap();
    map.retain(|k, _| !managed(k.as_str().unwrap_or("")));
    if let Some(dns) = map.get_mut("dns") {
        dns.as_mapping_mut().ok_or("yaml")?.remove("listen");
    }
    if should_disable_managed_find_process() {
        map.insert("find-process-mode".into(), "off".into());
    } else if force_always {
        map.insert("find-process-mode".into(), "always".into());
    } else {
        map.entry("find-process-mode".into())
            .or_insert("always".into());
    }
    // All subscriptions share Mihomo's cache.db. Its group-only keys would
    // leak choices between unrelated profiles, so Pico restores them by UID.
    map.entry("profile".into())
        .or_insert(Value::Mapping(Mapping::new()))
        .as_mapping_mut()
        .ok_or("yaml")?
        .insert("store-selected".into(), false.into());
    v["mixed-port"] = port.into();
    v["allow-lan"] = false.into();
    v["bind-address"] = "127.0.0.1".into();
    v["geo-auto-update"] = false.into();
    v["mode"] = mode.into();
    let mut caches = Vec::new();
    for kind in ["proxy-providers", "rule-providers"] {
        if let Some(providers) = v.get_mut(kind).and_then(Value::as_mapping_mut) {
            for (name, item) in providers {
                let name = name.as_str().ok_or("yaml_key")?;
                let key = digest(
                    format!(
                        "{}:{kind}:{name}:{}",
                        d.id,
                        serde_yaml::to_string(&item).map_err(|_| "yaml")?
                    )
                    .as_bytes(),
                );
                item.as_mapping_mut().ok_or("provider")?.remove("path");
                if item["type"] == "http" {
                    item["path"] = format!("providers/{id}/{key}").into();
                }
                caches.push(Cache {
                    key,
                    name: name.into(),
                    kind: kind.into(),
                    hash: String::new(),
                    prev_hash: None,
                });
            }
        }
    }
    validate(&v)?;
    let bytes = serde_yaml::to_string(&v).map_err(|_| "yaml")?.into_bytes();
    if bytes.len() > 2 * LIMIT {
        return Err("too_large".into());
    }
    Ok((
        Version {
            draft: d.clone(),
            id,
            yaml_hash: digest(&bytes),
            manifest: env!("PICO_MANIFEST_HASH").into(),
            port,
            mode: mode.into(),
            selected: Default::default(),
            caches,
        },
        bytes,
    ))
}

pub fn validate_provider_bytes(doc: &Value, c: &Cache, bytes: &[u8]) -> Result<()> {
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("too_large".into());
    }
    let provider = &doc[c.kind.as_str()][c.name.as_str()];
    if c.kind == "proxy-providers" {
        let pdoc = parse(bytes)?;
        if pdoc["proxies"].as_sequence().is_none_or(Vec::is_empty) {
            return Err("empty_provider".into());
        }
        check_nodes(&pdoc["proxies"])?;
    } else if bytes.is_empty()
        || (provider["format"] != "text"
            && provider["format"] != "mrs"
            && parse(bytes)?["payload"]
                .as_sequence()
                .is_none_or(Vec::is_empty))
    {
        return Err("empty_provider".into());
    }
    Ok(())
}

pub async fn prepare_cache(home: &Path, v: &mut Version, yaml: &[u8]) -> Result<()> {
    let doc = parse(yaml)?;
    let dir = home.join("providers").join(&v.id);
    private_dir(&dir)?;
    let mut total = 0;
    for c in &mut v.caches {
        let provider = &doc[c.kind.as_str()][c.name.as_str()];
        if provider["type"] != "http" {
            continue;
        }
        let bytes = download(provider["url"].as_str().ok_or("provider")?)
            .await
            .map_err(|_| "provider")?;
        total += bytes.len();
        if total > 32 * 1024 * 1024 {
            return Err("too_large".into());
        }
        validate_provider_bytes(&doc, c, &bytes)?;
        c.hash = digest(&bytes);
        atomic(&dir.join(&c.key), &bytes)?;
    }
    Ok(())
}

// Recheck persisted revisions at the privilege boundary. User-owned index
// hashes are useful for corruption detection, never authorization.
#[cfg(target_os = "macos")]
pub(super) fn service_config(v: &Version, bytes: &[u8]) -> Result<Value> {
    if v.port == 0 || !valid_id(&v.id) || digest(bytes) != v.yaml_hash {
        return Err("modified_file".into());
    }
    for cache in &v.caches {
        if !matches!(cache.kind.as_str(), "proxy-providers" | "rule-providers")
            || !valid_id(&cache.key)
            || (!cache.hash.is_empty() && !valid_id(&cache.hash))
        {
            return Err("provider".into());
        }
    }
    let mut doc = parse(bytes)?;
    validate(&doc)?;
    if !doc["tun"].is_null()
        || !doc["dns"]["listen"].is_null()
        || (!doc["dns"].is_null() && !doc["dns"].is_mapping())
    {
        return Err("host_access".into());
    }
    let map = doc.as_mapping_mut().ok_or("yaml")?;
    map.retain(|k, _| !managed(&k.as_str().unwrap_or_default().to_ascii_lowercase()));
    doc["mixed-port"] = v.port.into();
    doc["allow-lan"] = false.into();
    doc["bind-address"] = "127.0.0.1".into();
    doc["geo-auto-update"] = false.into();
    for kind in ["proxy-providers", "rule-providers"] {
        if let Some(providers) = doc.get_mut(kind).and_then(Value::as_mapping_mut) {
            for item in providers.values_mut() {
                item.as_mapping_mut().ok_or("provider")?.remove("path");
            }
        }
    }
    Ok(doc)
}
