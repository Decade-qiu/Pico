use std::path::Path;

#[cfg(target_os = "macos")]
use std::{fs, path::PathBuf, process::Command};

#[derive(Debug, Clone)]
pub struct ResolvedApp {
    pub app_key: String,
    pub display_name: String,
    pub bundle_id: Option<String>,
    pub bundle_path: Option<String>,
}

#[cfg(target_os = "macos")]
fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("v2_{hash:016x}.png")
}

/// Map common macOS system networking daemons to clear user-facing labels.
fn map_macos_daemon(proc_name: &str) -> Option<(&'static str, &'static str)> {
    match proc_name {
        "com.apple.WebKit.Networking" => Some(("macos.webkit", "Safari / WebKit")),
        "nsurlsessiond" => Some(("macos.nsurlsessiond", "macOS 系统后台传输")),
        "cloudd" => Some(("macos.icloud", "iCloud 同步服务")),
        "apsd" => Some(("macos.apns", "Apple 推送服务 (APNs)")),
        "softwareupdated" => Some(("macos.softwareupdate", "macOS 软件更新")),
        "mDNSResponder" => Some(("macos.mdns", "macOS DNS / Bonjour")),
        "trustd" => Some(("macos.trustd", "macOS 证书校验 (trustd)")),
        _ => None,
    }
}

/// Locate the OUTERMOST `.app` bundle from a process path so helper processes
/// (e.g. `.../Google Chrome.app/.../Helpers/Google Chrome Helper.app/...`)
/// collapse cleanly into the host application (`/Applications/Google Chrome.app`).
fn find_outermost_app_bundle(process_path: &str) -> Option<(&str, &str)> {
    let idx = process_path.find(".app/")?;
    let bundle_path = &process_path[..idx + 4];
    let file_stem = Path::new(bundle_path)
        .file_stem()
        .and_then(|s| s.to_str())?;
    Some((bundle_path, file_stem))
}

/// Locate a macOS `.systemextension` bundle from a process path (e.g.
/// `/Library/SystemExtensions/<UUID>/com.vendor.Product.extension.systemextension/Contents/MacOS/...`)
/// and return `(bundle_path, bundle_stem)`.
fn find_system_extension_bundle(process_path: &str) -> Option<(&str, &str)> {
    const SUFFIX: &str = ".systemextension/";
    let idx = process_path.find(SUFFIX)?;
    let bundle_path = &process_path[..idx + ".systemextension".len()];
    let file_stem = Path::new(bundle_path)
        .file_stem()
        .and_then(|s| s.to_str())?;
    if file_stem.is_empty() {
        return None;
    }
    Some((bundle_path, file_stem))
}

/// Format a reverse-DNS `.systemextension` bundle identifier into a concise display label.
fn format_system_extension_name(bundle_stem: &str) -> String {
    const TLDS: &[&str] = &[
        "com", "org", "net", "io", "app", "dev", "co", "at", "de", "cn", "jp", "uk", "me", "ai",
        "gg", "us", "edu", "gov", "ch", "fr", "nl", "ca", "au", "eu",
    ];
    const GENERIC_SUFFIXES: &[&str] = &[
        "extension",
        "systemextension",
        "networkextension",
        "network-extension",
        "sysext",
        "ne",
        "endpointsecurity",
        "es",
        "driver",
        "dext",
        "macos",
        "macsys",
        "mac",
        "osx",
        "daemon",
        "helper",
        "agent",
    ];

    let mut parts: Vec<&str> = bundle_stem
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return bundle_stem.to_string();
    }
    if parts.len() >= 2 && TLDS.iter().any(|t| parts[0].eq_ignore_ascii_case(t)) {
        parts.remove(0);
    }
    while parts.len() > 1
        && GENERIC_SUFFIXES.iter().any(|s| {
            parts
                .last()
                .is_some_and(|last| last.eq_ignore_ascii_case(s))
        })
    {
        parts.pop();
    }
    if parts.len() == 1 {
        return parts[0].to_string();
    }
    if let Some(&product) = parts.iter().skip(1).find(|seg| {
        seg.chars().any(|c| c.is_ascii_uppercase())
            || (seg.len() > 3 && !seg.chars().all(|c| c.is_ascii_digit()))
    }) {
        return product.to_string();
    }
    parts.join(".")
}

#[cfg(target_os = "macos")]
fn read_plist_string(plist_path: &Path, key: &str) -> Option<String> {
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(plist_path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(target_os = "macos")]
fn find_bundle_icns(bundle_path: &Path) -> Option<PathBuf> {
    let resources_dir = bundle_path.join("Contents").join("Resources");
    let info_plist = bundle_path.join("Contents").join("Info.plist");

    // 1. Official Info.plist keys: CFBundleIconFile / CFBundleIconName
    for key in ["CFBundleIconFile", "CFBundleIconName"] {
        if let Some(icon_name) = read_plist_string(&info_plist, key) {
            let direct = resources_dir.join(&icon_name);
            if direct.is_file() {
                return Some(direct);
            }
            if !icon_name.ends_with(".icns") {
                let with_ext = resources_dir.join(format!("{icon_name}.icns"));
                if with_ext.is_file() {
                    return Some(with_ext);
                }
            }
        }
    }

    // 2. Match exact bundle name (e.g. Cursor.app -> Cursor.icns) or standard AppIcon names
    let mut candidates = Vec::new();
    if let Some(stem) = bundle_path.file_stem().and_then(|s| s.to_str()) {
        candidates.push(format!("{stem}.icns"));
    }
    candidates.extend(
        ["AppIcon.icns", "appicon.icns", "app.icns", "Electron.icns"]
            .into_iter()
            .map(ToString::to_string),
    );
    for name in candidates {
        let p = resources_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn extract_via_nsworkspace(bundle_path: &str, target_png: &Path) -> bool {
    const JXA_SCRIPT: &str = r#"
ObjC.import("AppKit");
ObjC.import("Foundation");
const env = $.NSProcessInfo.processInfo.environment;
const src = ObjC.unwrap(env.objectForKey("PICO_ICON_SRC"));
const dst = ObjC.unwrap(env.objectForKey("PICO_ICON_DST"));
if (src && dst) {
  const img = $.NSWorkspace.sharedWorkspace.iconForFile(src);
  if (img) {
    img.setSize($.NSMakeSize(128, 128));
    const rep = $.NSBitmapImageRep.alloc.initWithData(img.TIFFRepresentation);
    if (rep) {
      const png = rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $.NSDictionary.dictionary);
      if (png) { png.writeToFileAtomically(dst, true); }
    }
  }
}
"#;
    let status = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", JXA_SCRIPT])
        .env("PICO_ICON_SRC", bundle_path)
        .env("PICO_ICON_DST", target_png)
        .output();
    if !matches!(status, Ok(out) if out.status.success()) || !target_png.is_file() {
        return false;
    }
    let _ = Command::new("/usr/bin/sips")
        .args(["-s", "format", "png", "-Z", "64"])
        .arg(target_png)
        .arg("--out")
        .arg(target_png)
        .output();
    target_png.is_file()
}

#[cfg(target_os = "macos")]
pub fn extract_app_icon_sync(bundle_path: &str, icons_dir: &Path) -> Option<String> {
    let cache_name = fnv1a_hex(bundle_path);
    let target_png = icons_dir.join(&cache_name);
    if target_png.exists() {
        return Some(cache_name);
    }

    let bundle = Path::new(bundle_path);
    if !bundle.exists() {
        return None;
    }

    let _ = fs::create_dir_all(icons_dir);

    if let Some(icns) = find_bundle_icns(bundle) {
        let status = Command::new("/usr/bin/sips")
            .args(["-s", "format", "png", "-Z", "64"])
            .arg(&icns)
            .arg("--out")
            .arg(&target_png)
            .output();
        if matches!(status, Ok(out) if out.status.success()) && target_png.exists() {
            return Some(cache_name);
        }
    }

    // Fallback for modern macOS apps whose icons live inside Assets.car (e.g. Safari, Notes)
    if extract_via_nsworkspace(bundle_path, &target_png) {
        Some(cache_name)
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
pub fn extract_app_icon_sync(_bundle_path: &str, _icons_dir: &Path) -> Option<String> {
    None
}

/// Pure in-memory host app path resolution (zero disk I/O).
/// Icon extraction is performed asynchronously in a background blocking task only once per new bundle.
pub fn resolve_host_app_meta(process: &str, process_path: &str) -> ResolvedApp {
    let proc_trimmed = process.trim();
    let path_trimmed = process_path.trim();

    if let Some((bundle_path, bundle_name)) = find_outermost_app_bundle(path_trimmed) {
        return ResolvedApp {
            app_key: bundle_path.to_string(),
            display_name: bundle_name.to_string(),
            bundle_id: None,
            bundle_path: Some(bundle_path.to_string()),
        };
    }

    if let Some((bundle_path, bundle_stem)) = find_system_extension_bundle(path_trimmed) {
        return ResolvedApp {
            app_key: format!("sysext:{}", bundle_stem.to_ascii_lowercase()),
            display_name: format_system_extension_name(bundle_stem),
            bundle_id: Some(bundle_stem.to_string()),
            bundle_path: Some(bundle_path.to_string()),
        };
    }

    let raw_name = if !proc_trimmed.is_empty() {
        proc_trimmed
    } else if !path_trimmed.is_empty() {
        Path::new(path_trimmed)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown")
    } else {
        "System / Unknown"
    };

    if let Some((daemon_key, friendly)) = map_macos_daemon(raw_name) {
        let mapped_bundle = if daemon_key == "macos.webkit" {
            Some("/Applications/Safari.app".to_string())
        } else if path_trimmed.is_empty() {
            None
        } else {
            Some(path_trimmed.to_string())
        };
        return ResolvedApp {
            app_key: daemon_key.to_string(),
            display_name: friendly.to_string(),
            bundle_id: None,
            bundle_path: mapped_bundle,
        };
    }

    ResolvedApp {
        app_key: raw_name.to_ascii_lowercase(),
        display_name: raw_name.to_string(),
        bundle_id: None,
        bundle_path: if path_trimmed.is_empty() {
            None
        } else {
            Some(path_trimmed.to_string())
        },
    }
}

fn normalize_ip_addr(raw: &str) -> Option<std::net::IpAddr> {
    let trimmed = raw.trim().trim_start_matches('[').trim_end_matches(']');
    let ip = trimmed.parse::<std::net::IpAddr>().ok()?;
    Some(match ip {
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                std::net::IpAddr::V4(v4)
            } else {
                std::net::IpAddr::V6(v6)
            }
        }
        v4 => v4,
    })
}

pub fn is_tun_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        // RFC 2544 benchmark range (198.18.0.0/15), including Pico's 198.18.0.1 TUN address.
        std::net::IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 198 && (b & 0xfe) == 18
        }
        // Pico's IPv6 TUN prefix fdfe:dcba:9876::/126.
        std::net::IpAddr::V6(v6) => {
            const PREFIX: [u8; 15] = [
                0xfd, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            let o = v6.octets();
            o[..15] == PREFIX && (o[15] & 0xfc) == 0
        }
    }
}

pub fn normalize_loopback_ip(raw: &str) -> Option<std::net::IpAddr> {
    normalize_ip_addr(raw).filter(std::net::IpAddr::is_loopback)
}

pub fn normalize_tun_ip(raw: &str) -> Option<std::net::IpAddr> {
    normalize_ip_addr(raw).filter(|ip| is_tun_ip(*ip))
}

#[cfg(any(target_os = "macos", test))]
fn normalize_local_socket_ip(raw: &str) -> Option<std::net::IpAddr> {
    normalize_ip_addr(raw).filter(|ip| ip.is_loopback() || is_tun_ip(*ip))
}

pub fn is_loopback_source_ip(raw: &str) -> bool {
    normalize_loopback_ip(raw).is_some()
}

pub fn is_tun_source_ip(raw: &str) -> bool {
    normalize_tun_ip(raw).is_some()
}

pub fn is_local_socket_source_ip(raw: &str) -> bool {
    normalize_ip_addr(raw).is_some_and(|ip| ip.is_loopback() || is_tun_ip(ip))
}

/// Returns `true` only when the controller URL targets the local host (`localhost`, `127.0.0.0/8`, `::1`).
pub fn is_local_controller_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host.eq_ignore_ascii_case("localhost") || is_loopback_source_ip(host)
}

#[cfg(any(target_os = "macos", test))]
fn parse_optional_peer_ip(
    raw: Option<&str>,
    require_loopback: bool,
) -> Result<Option<std::net::IpAddr>, ()> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let Some(ip) = normalize_ip_addr(raw) else {
        return Err(());
    };
    if ip.is_unspecified() {
        return Ok(None);
    }
    if require_loopback && !ip.is_loopback() {
        return Err(());
    }
    Ok(Some(ip))
}

#[cfg(any(target_os = "macos", test))]
mod socket_matcher {
    use super::is_tun_ip;
    use rustc_hash::FxHashMap;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct PicoSocketEntry {
        pub pid: i32,
        pub lport: u16,
        pub fport: u16,
        pub family: u8,
        pub is_udp: u8,
        pub laddr_any: u8,
        pub faddr_any: u8,
        pub laddr: [u8; 16],
        pub faddr: [u8; 16],
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum PidMatch {
        Unique(i32),
        Ambiguous,
    }

    fn record_pid<K: std::hash::Hash + Eq>(map: &mut FxHashMap<K, PidMatch>, key: K, pid: i32) {
        map.entry(key)
            .and_modify(|existing| {
                if *existing != PidMatch::Unique(pid) {
                    *existing = PidMatch::Ambiguous;
                }
            })
            .or_insert(PidMatch::Unique(pid));
    }

    fn merge_match(acc: Option<PidMatch>, next: Option<PidMatch>) -> Option<PidMatch> {
        match (acc, next) {
            (None, other) | (other, None) => other,
            (Some(PidMatch::Unique(a)), Some(PidMatch::Unique(b))) if a == b => {
                Some(PidMatch::Unique(a))
            }
            _ => Some(PidMatch::Ambiguous),
        }
    }

    fn normalize_raw_ip(family: u8, raw: &[u8; 16]) -> Option<IpAddr> {
        match family {
            4 => Some(IpAddr::V4(Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]))),
            6 => {
                let v6 = Ipv6Addr::from(*raw);
                if let Some(v4) = v6.to_ipv4_mapped() {
                    Some(IpAddr::V4(v4))
                } else {
                    Some(IpAddr::V6(v6))
                }
            }
            _ => None,
        }
    }

    pub struct SocketMatcher {
        /// Connected loopback / TUN sockets keyed by exact 5-tuple:
        /// (is_udp, normalized_laddr, lport, normalized_faddr, fport) -> Unique(pid) | Ambiguous
        exact_5tuple: FxHashMap<(bool, IpAddr, u16, IpAddr, u16), PidMatch>,
        /// Fallback 4-tuple index used when the controller omits peer IP or when TUN Fake-IP
        /// causes the OS socket peer IP (198.18.x.x) to differ from Mihomo's resolved destinationIP:
        /// (is_udp, normalized_laddr, lport, fport) -> Unique(pid) | Ambiguous
        exact_4tuple: FxHashMap<(bool, IpAddr, u16, u16), PidMatch>,
        /// Connected loopback / TUN UDP sockets keyed by source tuple only, used as an ambiguity
        /// guard when `peer_port == 0` so an unknown peer port cannot misattribute across PIDs.
        udp_connected_src: FxHashMap<(IpAddr, u16), PidMatch>,
        /// Unconnected UDP sockets bound to a specific loopback or TUN address: (normalized_laddr, lport) -> PidMatch
        udp_unconnected_addr: FxHashMap<(IpAddr, u16), PidMatch>,
        /// Unconnected UDP sockets bound to wildcard (`0.0.0.0` or `::`): (is_v6, lport) -> PidMatch
        udp_unconnected_any: FxHashMap<(bool, u16), PidMatch>,
    }

    impl SocketMatcher {
        pub fn from_entries(entries: &[PicoSocketEntry]) -> Self {
            let mut exact_5tuple = FxHashMap::default();
            let mut exact_4tuple = FxHashMap::default();
            let mut udp_connected_src = FxHashMap::default();
            let mut udp_unconnected_addr = FxHashMap::default();
            let mut udp_unconnected_any = FxHashMap::default();

            for entry in entries {
                if entry.pid <= 0 || entry.lport == 0 {
                    continue;
                }
                let is_udp = entry.is_udp != 0;
                if !is_udp {
                    if entry.fport == 0 {
                        continue;
                    }
                    let Some(laddr) = normalize_raw_ip(entry.family, &entry.laddr) else {
                        continue;
                    };
                    let Some(faddr) = normalize_raw_ip(entry.family, &entry.faddr) else {
                        continue;
                    };
                    if laddr.is_ipv4() != faddr.is_ipv4() {
                        continue;
                    }
                    if !((laddr.is_loopback() && faddr.is_loopback()) || is_tun_ip(laddr)) {
                        continue;
                    }
                    record_pid(
                        &mut exact_5tuple,
                        (false, laddr, entry.lport, faddr, entry.fport),
                        entry.pid,
                    );
                    record_pid(
                        &mut exact_4tuple,
                        (false, laddr, entry.lport, entry.fport),
                        entry.pid,
                    );
                } else if entry.fport != 0 {
                    // Connected UDP socket: only match exact peer + port (or TUN 4-tuple), NEVER local-port fallback.
                    let Some(laddr) = normalize_raw_ip(entry.family, &entry.laddr) else {
                        continue;
                    };
                    let Some(faddr) = normalize_raw_ip(entry.family, &entry.faddr) else {
                        continue;
                    };
                    if laddr.is_ipv4() != faddr.is_ipv4() {
                        continue;
                    }
                    if !((laddr.is_loopback() && faddr.is_loopback()) || is_tun_ip(laddr)) {
                        continue;
                    }
                    record_pid(
                        &mut exact_5tuple,
                        (true, laddr, entry.lport, faddr, entry.fport),
                        entry.pid,
                    );
                    record_pid(
                        &mut exact_4tuple,
                        (true, laddr, entry.lport, entry.fport),
                        entry.pid,
                    );
                    record_pid(&mut udp_connected_src, (laddr, entry.lport), entry.pid);
                } else if entry.faddr_any != 0 {
                    // Unconnected UDP socket: safe for unambiguous local-port fallback.
                    if entry.laddr_any != 0 {
                        record_pid(
                            &mut udp_unconnected_any,
                            (entry.family == 6, entry.lport),
                            entry.pid,
                        );
                    } else if let Some(laddr) = normalize_raw_ip(entry.family, &entry.laddr) {
                        if laddr.is_loopback() || is_tun_ip(laddr) {
                            record_pid(&mut udp_unconnected_addr, (laddr, entry.lport), entry.pid);
                        }
                    }
                }
            }

            Self {
                exact_5tuple,
                exact_4tuple,
                udp_connected_src,
                udp_unconnected_addr,
                udp_unconnected_any,
            }
        }

        fn lookup_connected(
            &self,
            is_udp: bool,
            src_ip: IpAddr,
            src_port: u16,
            peer_ip: Option<IpAddr>,
            peer_port: u16,
            is_tun: bool,
        ) -> Option<PidMatch> {
            if peer_port == 0 {
                return None;
            }
            if is_tun {
                if let Some(p_ip) = peer_ip.filter(|p| p.is_ipv4() == src_ip.is_ipv4()) {
                    if let Some(m) = self
                        .exact_5tuple
                        .get(&(is_udp, src_ip, src_port, p_ip, peer_port))
                        .copied()
                    {
                        return Some(m);
                    }
                }
                // Under TUN Fake-IP, the macOS socket's peer IP is 198.18.x.x while Mihomo's
                // metadata.destinationIP is the resolved real IP (or empty/IPv6). Fall back to
                // the ambiguity-guarded 4-tuple (is_udp, tun_src_ip, src_port, dst_port).
                return self
                    .exact_4tuple
                    .get(&(is_udp, src_ip, src_port, peer_port))
                    .copied();
            }
            match peer_ip {
                Some(p_ip) => self
                    .exact_5tuple
                    .get(&(is_udp, src_ip, src_port, p_ip, peer_port))
                    .copied(),
                None => self
                    .exact_4tuple
                    .get(&(is_udp, src_ip, src_port, peer_port))
                    .copied(),
            }
        }

        pub fn lookup_pid(
            &self,
            is_udp: bool,
            src_ip: IpAddr,
            src_port: u16,
            peer_ip: Option<IpAddr>,
            peer_port: u16,
        ) -> Option<i32> {
            if src_port == 0 {
                return None;
            }
            let is_tun = is_tun_ip(src_ip);
            if !is_tun {
                if let Some(p_ip) = peer_ip {
                    if p_ip.is_ipv4() != src_ip.is_ipv4() {
                        return None;
                    }
                }
            }
            if !is_udp {
                return match self
                    .lookup_connected(false, src_ip, src_port, peer_ip, peer_port, is_tun)
                {
                    Some(PidMatch::Unique(pid)) => Some(pid),
                    _ => None,
                };
            }

            // UDP: ALWAYS merge matching connected UDP sockets AND matching unconnected UDP
            // sockets on the same source tuple so a connected socket cannot mask an ambiguous
            // unconnected socket (or vice versa) sharing the same local port.
            let connected =
                self.lookup_connected(true, src_ip, src_port, peer_ip, peer_port, is_tun);

            let mut candidate = merge_match(
                connected,
                self.udp_unconnected_addr.get(&(src_ip, src_port)).copied(),
            );
            match src_ip {
                IpAddr::V4(_) => {
                    candidate = merge_match(
                        candidate,
                        self.udp_unconnected_any.get(&(false, src_port)).copied(),
                    );
                    candidate = merge_match(
                        candidate,
                        self.udp_unconnected_any.get(&(true, src_port)).copied(),
                    );
                }
                IpAddr::V6(_) => {
                    candidate = merge_match(
                        candidate,
                        self.udp_unconnected_any.get(&(true, src_port)).copied(),
                    );
                }
            }
            if peer_port == 0 && candidate.is_some() {
                candidate = merge_match(
                    candidate,
                    self.udp_connected_src.get(&(src_ip, src_port)).copied(),
                );
            }
            match candidate {
                Some(PidMatch::Unique(pid)) => Some(pid),
                _ => None,
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_sockets {
    use super::socket_matcher::{PicoSocketEntry, SocketMatcher};
    use super::{is_tun_ip, normalize_local_socket_ip, parse_optional_peer_ip};
    use rustc_hash::FxHashMap;
    use std::ffi::CStr;
    use std::os::raw::c_char;
    use std::path::Path;

    extern "C" {
        fn pico_list_local_sockets(out: *mut PicoSocketEntry, cap: i32) -> i32;
        fn pico_pid_process_info(
            pid: i32,
            path_buf: *mut c_char,
            path_cap: i32,
            name_buf: *mut c_char,
            name_cap: i32,
        ) -> i32;
        fn pico_is_macos27_unprivileged() -> i32;
    }

    /// Returns `true` on macOS 27+ when running without root privileges, where
    /// `sysctl("net.inet.tcp.pcblist_n")` is truncated and Mihomo's built-in
    /// Darwin process lookup always fails with `process not found`.
    pub fn should_disable_managed_find_process() -> bool {
        static DISABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        !crate::core_manager::service::required()
            && *DISABLE.get_or_init(|| unsafe { pico_is_macos27_unprivileged() != 0 })
    }

    pub struct LocalSocketTable {
        matcher: SocketMatcher,
        pid_info: FxHashMap<i32, Option<(String, String)>>,
    }

    impl LocalSocketTable {
        pub fn snapshot() -> Self {
            const MAX_ENTRIES: usize = 8192;
            let mut buf = vec![PicoSocketEntry::default(); MAX_ENTRIES];
            // SAFETY: buf has MAX_ENTRIES writable elements and pico_list_local_sockets bounds by cap.
            let count = unsafe { pico_list_local_sockets(buf.as_mut_ptr(), MAX_ENTRIES as i32) }
                .clamp(0, MAX_ENTRIES as i32) as usize;

            Self {
                matcher: SocketMatcher::from_entries(&buf[..count]),
                pid_info: FxHashMap::default(),
            }
        }

        pub fn lookup(
            &mut self,
            is_udp: bool,
            src_ip: &str,
            src_port: u16,
            peer_ip: Option<&str>,
            peer_port: u16,
        ) -> Option<(String, String)> {
            let ip = normalize_local_socket_ip(src_ip)?;
            let require_loopback_peer = !is_tun_ip(ip);
            let peer_ip = parse_optional_peer_ip(peer_ip, require_loopback_peer).ok()?;
            let pid = self
                .matcher
                .lookup_pid(is_udp, ip, src_port, peer_ip, peer_port)?;

            if let Some(cached) = self.pid_info.get(&pid) {
                return cached.clone();
            }

            let mut path_buf = [0i8; 4096];
            let mut name_buf = [0i8; 256];
            // SAFETY: both buffers are valid writable NUL-terminated arrays bounded by their lengths.
            let ok = unsafe {
                pico_pid_process_info(
                    pid,
                    path_buf.as_mut_ptr().cast::<c_char>(),
                    path_buf.len() as i32,
                    name_buf.as_mut_ptr().cast::<c_char>(),
                    name_buf.len() as i32,
                )
            };
            let resolved = if ok != 0 {
                let path = unsafe { CStr::from_ptr(path_buf.as_ptr().cast::<c_char>()) }
                    .to_string_lossy()
                    .trim()
                    .to_string();
                let proc_short_name = unsafe { CStr::from_ptr(name_buf.as_ptr().cast::<c_char>()) }
                    .to_string_lossy()
                    .trim()
                    .to_string();
                // Prefer the full executable filename from proc_pidpath over proc_name, which macOS
                // truncates at 31 bytes (breaking long helper/daemon binary names).
                let name = if !path.is_empty() {
                    Path::new(&path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .unwrap_or(proc_short_name)
                } else {
                    proc_short_name
                };
                if name.is_empty() && path.is_empty() {
                    None
                } else {
                    Some((name, path))
                }
            } else {
                None
            };
            self.pid_info.insert(pid, resolved.clone());
            resolved
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod macos_sockets {
    pub fn should_disable_managed_find_process() -> bool {
        false
    }

    pub struct LocalSocketTable;

    impl LocalSocketTable {
        pub fn snapshot() -> Self {
            Self
        }

        pub fn lookup(
            &mut self,
            _is_udp: bool,
            _src_ip: &str,
            _src_port: u16,
            _inbound_ip: Option<&str>,
            _inbound_port: u16,
        ) -> Option<(String, String)> {
            None
        }
    }
}

pub use macos_sockets::{should_disable_managed_find_process, LocalSocketTable};

#[cfg(test)]
mod tests {
    use super::socket_matcher::{PicoSocketEntry, SocketMatcher};
    use super::{
        is_local_controller_url, is_local_socket_source_ip, is_tun_source_ip,
        normalize_loopback_ip, normalize_tun_ip, parse_optional_peer_ip, resolve_host_app_meta,
    };
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    fn v4_bytes(a: u8, b: u8, c: u8, d: u8) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0] = a;
        out[1] = b;
        out[2] = c;
        out[3] = d;
        out
    }

    #[test]
    fn socket_matcher_checks_addresses_families_and_ambiguity() {
        let lo4 = v4_bytes(127, 0, 0, 1);
        let lo4_alt = v4_bytes(127, 0, 0, 2);
        let lan4 = v4_bytes(192, 168, 1, 50);
        let lo6 = Ipv6Addr::LOCALHOST.octets();
        let mapped_lo4 = Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets();

        let entries = vec![
            // Non-loopback TCP on same ports must be ignored
            PicoSocketEntry {
                pid: 100,
                lport: 50000,
                fport: 7890,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lan4,
                faddr: lan4,
            },
            // Real IPv4 loopback TCP
            PicoSocketEntry {
                pid: 200,
                lport: 50000,
                fport: 7890,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4,
            },
            // Two loopback TCP connections sharing (laddr, lport, fport) to distinct loopback peers
            PicoSocketEntry {
                pid: 201,
                lport: 50005,
                fport: 7890,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4,
            },
            PicoSocketEntry {
                pid: 202,
                lport: 50005,
                fport: 7890,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4_alt,
            },
            // Single loopback TCP to 127.0.0.2 must NOT match query for inbound_ip 127.0.0.1
            PicoSocketEntry {
                pid: 203,
                lport: 50006,
                fport: 7890,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4_alt,
            },
            // Distinct IPv6 loopback TCP on same port pair
            PicoSocketEntry {
                pid: 300,
                lport: 50000,
                fport: 7890,
                family: 6,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo6,
                faddr: lo6,
            },
            // Dual-stack IPv4-mapped loopback TCP
            PicoSocketEntry {
                pid: 400,
                lport: 50001,
                fport: 7890,
                family: 6,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: mapped_lo4,
                faddr: mapped_lo4,
            },
            // Connected UDP to a DIFFERENT peer port must NOT match local-port fallback
            PicoSocketEntry {
                pid: 500,
                lport: 60000,
                fport: 9999,
                family: 4,
                is_udp: 1,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4,
            },
            // Connected UDP + unconnected UDP from DIFFERENT PIDs on same source tuple -> Ambiguous (None)
            PicoSocketEntry {
                pid: 510,
                lport: 60010,
                fport: 7890,
                family: 4,
                is_udp: 1,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4,
            },
            PicoSocketEntry {
                pid: 511,
                lport: 60010,
                fport: 0,
                family: 4,
                is_udp: 1,
                laddr_any: 1,
                faddr_any: 1,
                laddr: [0; 16],
                faddr: [0; 16],
            },
            // Connected UDP + unconnected UDP from the SAME PID on same source tuple -> Unique
            PicoSocketEntry {
                pid: 512,
                lport: 60011,
                fport: 7890,
                family: 4,
                is_udp: 1,
                laddr_any: 0,
                faddr_any: 0,
                laddr: lo4,
                faddr: lo4,
            },
            PicoSocketEntry {
                pid: 512,
                lport: 60011,
                fport: 0,
                family: 4,
                is_udp: 1,
                laddr_any: 1,
                faddr_any: 1,
                laddr: [0; 16],
                faddr: [0; 16],
            },
            // Ambiguous unconnected UDP shared by two different PIDs must return None
            PicoSocketEntry {
                pid: 601,
                lport: 60001,
                fport: 0,
                family: 4,
                is_udp: 1,
                laddr_any: 1,
                faddr_any: 1,
                laddr: [0; 16],
                faddr: [0; 16],
            },
            PicoSocketEntry {
                pid: 602,
                lport: 60001,
                fport: 0,
                family: 4,
                is_udp: 1,
                laddr_any: 1,
                faddr_any: 1,
                laddr: [0; 16],
                faddr: [0; 16],
            },
            // Unique unconnected UDP matches cleanly
            PicoSocketEntry {
                pid: 700,
                lport: 60002,
                fport: 0,
                family: 4,
                is_udp: 1,
                laddr_any: 1,
                faddr_any: 1,
                laddr: [0; 16],
                faddr: [0; 16],
            },
        ];

        let matcher = SocketMatcher::from_entries(&entries);
        let ip4 = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let ip4_alt = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
        let ip6 = IpAddr::V6(Ipv6Addr::LOCALHOST);

        assert_eq!(
            matcher.lookup_pid(false, ip4, 50000, Some(ip4), 7890),
            Some(200)
        );
        assert_eq!(matcher.lookup_pid(false, ip4, 50000, None, 7890), Some(200));
        assert_eq!(
            matcher.lookup_pid(false, ip4, 50005, Some(ip4), 7890),
            Some(201)
        );
        assert_eq!(
            matcher.lookup_pid(false, ip4, 50005, Some(ip4_alt), 7890),
            Some(202)
        );
        assert_eq!(matcher.lookup_pid(false, ip4, 50005, None, 7890), None);
        assert_eq!(matcher.lookup_pid(false, ip4, 50006, Some(ip4), 7890), None);
        assert_eq!(
            matcher.lookup_pid(false, ip4, 50006, Some(ip4_alt), 7890),
            Some(203)
        );
        assert_eq!(
            matcher.lookup_pid(false, ip6, 50000, Some(ip6), 7890),
            Some(300)
        );
        assert_eq!(
            matcher.lookup_pid(false, ip4, 50001, Some(ip4), 7890),
            Some(400)
        );
        assert_eq!(matcher.lookup_pid(false, ip4, 50000, Some(ip4), 0), None);
        assert_eq!(matcher.lookup_pid(true, ip4, 60000, Some(ip4), 7890), None);
        assert_eq!(
            matcher.lookup_pid(true, ip4, 60000, Some(ip4_alt), 9999),
            None
        );
        assert_eq!(
            matcher.lookup_pid(true, ip4, 60000, Some(ip4), 9999),
            Some(500)
        );
        assert_eq!(matcher.lookup_pid(true, ip4, 60010, Some(ip4), 7890), None);
        assert_eq!(matcher.lookup_pid(true, ip4, 60010, None, 7890), None);
        assert_eq!(
            matcher.lookup_pid(true, ip4, 60011, Some(ip4), 7890),
            Some(512)
        );
        assert_eq!(matcher.lookup_pid(true, ip4, 60001, Some(ip4), 7890), None);
        assert_eq!(
            matcher.lookup_pid(true, ip4, 60002, Some(ip4), 7890),
            Some(700)
        );
        assert_eq!(matcher.lookup_pid(true, ip4, 60002, Some(ip6), 7890), None);

        assert_eq!(parse_optional_peer_ip(None, true), Ok(None));
        assert_eq!(parse_optional_peer_ip(Some(""), true), Ok(None));
        assert_eq!(parse_optional_peer_ip(Some("0.0.0.0"), true), Ok(None));
        assert_eq!(parse_optional_peer_ip(Some("::"), true), Ok(None));
        assert_eq!(
            parse_optional_peer_ip(Some("127.0.0.2"), true),
            Ok(Some(ip4_alt))
        );
        assert_eq!(parse_optional_peer_ip(Some("192.168.1.1"), true), Err(()));
        assert_eq!(
            parse_optional_peer_ip(Some("34.117.59.81"), false),
            Ok(Some(IpAddr::V4(Ipv4Addr::new(34, 117, 59, 81))))
        );

        assert_eq!(normalize_loopback_ip("::ffff:127.0.0.1"), Some(ip4));
        assert_eq!(normalize_loopback_ip("[::1]"), Some(ip6));
        assert_eq!(normalize_loopback_ip("192.168.1.1"), None);
        assert!(is_local_controller_url("http://127.0.0.1:9090"));
        assert!(is_local_controller_url("http://localhost:9090"));
        assert!(is_local_controller_url("http://[::1]:9090"));
        assert!(!is_local_controller_url("http://192.168.1.1:9090"));
    }

    #[test]
    fn socket_matcher_resolves_tun_real_ip_fake_ip_ipv6_and_udp() {
        let tun4 = v4_bytes(198, 18, 0, 1);
        let fake_peer = v4_bytes(198, 18, 0, 20);
        let real_peer = v4_bytes(1, 1, 1, 1);
        let real_peer_alt = v4_bytes(8, 8, 8, 8);
        let tun6: Ipv6Addr = "fdfe:dcba:9876::1".parse().unwrap();
        let remote6: Ipv6Addr = "2606:4700:4700::1111".parse().unwrap();

        let entries = vec![
            // TUN IPv4 TCP with Fake-IP peer (198.18.0.20:443)
            PicoSocketEntry {
                pid: 801,
                lport: 63631,
                fport: 443,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: tun4,
                faddr: fake_peer,
            },
            // TUN IPv4 TCP with real peer IP (1.1.1.1:443)
            PicoSocketEntry {
                pid: 802,
                lport: 63632,
                fport: 443,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: tun4,
                faddr: real_peer,
            },
            // Ambiguous TUN 4-tuple shared by two PIDs to distinct remote IPs
            PicoSocketEntry {
                pid: 803,
                lport: 63633,
                fport: 443,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: tun4,
                faddr: real_peer,
            },
            PicoSocketEntry {
                pid: 804,
                lport: 63633,
                fport: 443,
                family: 4,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: tun4,
                faddr: real_peer_alt,
            },
            // TUN IPv6 TCP
            PicoSocketEntry {
                pid: 805,
                lport: 63634,
                fport: 443,
                family: 6,
                is_udp: 0,
                laddr_any: 0,
                faddr_any: 0,
                laddr: tun6.octets(),
                faddr: remote6.octets(),
            },
            // TUN unconnected UDP (e.g. dig @1.1.1.1 or QUIC bound to 0.0.0.0)
            PicoSocketEntry {
                pid: 806,
                lport: 58297,
                fport: 0,
                family: 4,
                is_udp: 1,
                laddr_any: 1,
                faddr_any: 1,
                laddr: [0; 16],
                faddr: [0; 16],
            },
            // TUN connected UDP to Fake-IP
            PicoSocketEntry {
                pid: 807,
                lport: 58298,
                fport: 443,
                family: 4,
                is_udp: 1,
                laddr_any: 0,
                faddr_any: 0,
                laddr: tun4,
                faddr: fake_peer,
            },
        ];

        let matcher = SocketMatcher::from_entries(&entries);
        let tun4_ip = IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1));
        let tun6_ip = IpAddr::V6(tun6);
        let resolved_real = IpAddr::V4(Ipv4Addr::new(34, 117, 59, 81));
        let cf_ip = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
        let google_ip = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));
        let remote6_ip = IpAddr::V6(remote6);

        // Fake-IP: Mihomo reports resolved destinationIP 34.117.59.81 while OS socket peer is 198.18.0.20
        assert_eq!(
            matcher.lookup_pid(false, tun4_ip, 63631, Some(resolved_real), 443),
            Some(801)
        );
        // Fake-IP with IPv6 destinationIP reported by Mihomo still matches via 4-tuple
        assert_eq!(
            matcher.lookup_pid(false, tun4_ip, 63631, Some(remote6_ip), 443),
            Some(801)
        );
        // Exact 5-tuple match for real-IP TUN connection
        assert_eq!(
            matcher.lookup_pid(false, tun4_ip, 63632, Some(cf_ip), 443),
            Some(802)
        );
        // Ambiguous 4-tuple resolves via 5-tuple when peer IP matches, and rejects when mismatched
        assert_eq!(
            matcher.lookup_pid(false, tun4_ip, 63633, Some(cf_ip), 443),
            Some(803)
        );
        assert_eq!(
            matcher.lookup_pid(false, tun4_ip, 63633, Some(google_ip), 443),
            Some(804)
        );
        assert_eq!(
            matcher.lookup_pid(false, tun4_ip, 63633, Some(resolved_real), 443),
            None
        );
        // TUN IPv6 TCP
        assert_eq!(
            matcher.lookup_pid(false, tun6_ip, 63634, Some(remote6_ip), 443),
            Some(805)
        );
        // TUN unconnected UDP (DNS/QUIC)
        assert_eq!(
            matcher.lookup_pid(true, tun4_ip, 58297, Some(cf_ip), 53),
            Some(806)
        );
        // TUN connected UDP with Fake-IP
        assert_eq!(
            matcher.lookup_pid(true, tun4_ip, 58298, Some(resolved_real), 443),
            Some(807)
        );

        assert_eq!(normalize_tun_ip("198.18.0.1"), Some(tun4_ip));
        assert_eq!(normalize_tun_ip("::ffff:198.18.0.1"), Some(tun4_ip));
        assert_eq!(normalize_tun_ip("[fdfe:dcba:9876::1]"), Some(tun6_ip));
        assert_eq!(normalize_tun_ip("192.168.1.1"), None);
        assert!(is_tun_source_ip("198.18.0.1"));
        assert!(is_tun_source_ip("fdfe:dcba:9876::1"));
        assert!(!is_tun_source_ip("127.0.0.1"));
        assert!(is_local_socket_source_ip("127.0.0.1"));
        assert!(is_local_socket_source_ip("198.18.0.1"));
        assert!(!is_local_socket_source_ip("192.168.1.10"));
    }

    #[test]
    fn formats_macos_system_extension_bundles_cleanly() {
        let proxy_bridge = resolve_host_app_meta(
            "com.interceptsuite.ProxyBridge.extension",
            "/Library/SystemExtensions/6FC757A6-93D3-4B8D-B9B0-084C82378993/com.interceptsuite.ProxyBridge.extension.systemextension/Contents/MacOS/com.interceptsuite.ProxyBridge.extension",
        );
        assert_eq!(
            proxy_bridge.app_key,
            "sysext:com.interceptsuite.proxybridge.extension"
        );
        assert_eq!(proxy_bridge.display_name, "ProxyBridge");
        assert_eq!(
            proxy_bridge.bundle_id.as_deref(),
            Some("com.interceptsuite.ProxyBridge.extension")
        );

        let surge = resolve_host_app_meta(
            "com.nssurge.surge-mac.ne",
            "/Library/SystemExtensions/AAAA/com.nssurge.surge-mac.ne.systemextension/Contents/MacOS/com.nssurge.surge-mac.ne",
        );
        assert_eq!(surge.display_name, "surge-mac");

        let tailscale = resolve_host_app_meta(
            "com.tailscale.ipn.macsys.network-extension",
            "/Library/SystemExtensions/BBBB/com.tailscale.ipn.macsys.network-extension.systemextension/Contents/MacOS/com.tailscale.ipn.macsys.network-extension",
        );
        assert_eq!(tailscale.display_name, "tailscale.ipn");

        let wireguard = resolve_host_app_meta(
            "org.wireguard.macos.network-extension",
            "/Library/SystemExtensions/CCCC/org.wireguard.macos.network-extension.systemextension/Contents/MacOS/org.wireguard.macos.network-extension",
        );
        assert_eq!(wireguard.display_name, "wireguard");
    }
}
