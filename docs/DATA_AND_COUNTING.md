# Data Model & Counting Semantics

This document covers Pico's local SQLite tiered schema, retention/rollup policies, and traffic counting semantics.

---

## 1. Local Data Directory

Default storage locations:
- **macOS**: `~/Library/Application Support/com.qzj.pico/`
- **Windows**: `%APPDATA%\com.qzj.pico\`
- **Linux**: `~/.local/share/com.qzj.pico/`

Override at runtime with `PICO_DATA_DIR`. Contents:
- `data/local.db` (`-wal` / `-shm`): SQLite traffic statistics database
- `icons/`: Extracted application icon cache (`v2_*.png`)
- `settings.json`: Controller endpoint, secret, language, refresh cadence, retention policy, and proxy latency/list preferences

---

## 2. Tiered SQLite Schema

All fact tables use `WITHOUT ROWID` composite primary keys to keep disk footprint minimal:

| Table | Granularity | Dimensions / Purpose | Retention |
| :--- | :--- | :--- | :--- |
| `stats_minute` | 1 minute | `(bucket_ts, app, domain, proxy, rule, client, protocol)` with full subdomains | Default 7 days (configurable 1–30d) |
| `stats_hour` | 1 hour | Same dimensions with subdomains collapsed to root domain `root_id` | Default 90 days (configurable 7–365d) |
| `stats_day` | Local calendar day | Aligned to local timezone midnight for long-term history | Permanent |
| `stats_app_process_minute` / `_hour` | 1 min / 1 hour | Per-process breakdown `(app_id, process_id, proxy_type)` under each host app | Follows minute/hour retention |
| `stats_process_minute` / `_hour` | 1 min / 1 hour | Full-dimension process fact table enabling cross-filtering by individual child process | Follows minute/hour retention |
| `dim_apps`, `dim_processes`, `dim_domains`, `dim_proxies`, `dim_rules`, `dim_clients` | Dimension dictionaries | Integer-encoded lookup tables avoiding repeated string storage | Orphan temporary subdomains GC'd after minute expiry |

Automatic rollup and pruning run every 30 minutes in the background. You can also inspect footprint, run `Checkpoint + VACUUM`, reveal the folder in Finder/Explorer, or rebuild the icon cache from **Settings → Data & Storage**.

---

## 3. Counting Semantics & Common Questions

### 3.1 Capture Scope (System Proxy vs. TUN)
Pico observes traffic strictly through Mihomo's `/connections` endpoint:
- **System proxy mode (e.g., `:7890`)**: Only traffic routed through the Clash proxy port is visible to Mihomo and Pico. Connections going directly out a physical NIC without honoring system proxy settings are not seen by Mihomo.
- **TUN mode**: Enabling TUN in your Clash client routes system-wide TCP/UDP traffic through Mihomo, giving Pico complete machine-wide visibility.

### 3.2 Domain Attribution & TLS SNI Sniffing
Target hostname resolution uses the priority order: `metadata.sniffHost` → `metadata.host` → `metadata.destinationIP`.
- When an application (or a local forwarder such as ProxyBridge sending traffic to `:7890`) connects to a raw destination IP over TLS, Mihomo's domain sniffer extracts the hostname from the TLS SNI extension (e.g., `*.googleapis.com`). Pico attributes that traffic to the sniffed domain rather than the bare IP; connections without SNI remain recorded under their destination IP.
- Root domains are extracted via the Public Suffix List (`psl`, e.g., `api.chat.openai.com` → `openai.com`, `p204-imap.mail.icloud.com.cn` → `icloud.com.cn`).

### 3.3 Proxy / Direct Classification & 3-Way Scope
- Traffic is classified by the final exit node in the proxy chain: `DIRECT` → Direct, `REJECT` → Reject, all other exit nodes → Proxy.
- The Overview toolbar's **`All | Proxy | Direct`** scope selector (default: **`Proxy`**) applies uniformly to the trend curve, interval connection count, and all four dimensional rankings.

### 3.4 What Is the `MATCH` Rule?
`MATCH` is the final catch-all fallback rule in a Clash / Mihomo ruleset. Any connection that does not match an earlier explicit rule (`GeoSite`, `DOMAIN-SUFFIX`, `RULE-SET`, etc.) falls through to `MATCH` and routes to its configured fallback policy group.

### 3.5 Preventing Local Proxy Loops & Safe Subscription Probes
Because Clash system proxy often exports `HTTP_PROXY` pointing to `127.0.0.1:7890`, all internal HTTP clients querying the local Mihomo External Controller explicitly enforce `.no_proxy()` so discovery, version checks, proxy queries/switching, delay probes, provider updates, and connection close requests always connect directly to loopback.

For read-only Clash Verge Rev remote profile quota checks (`refresh_profile_userinfo`), Pico inspects only the remote `subscription-userinfo` HTTP response header (trying direct/local-proxy fallback and dropping the body immediately), caches fresher values in memory while Pico runs, and never modifies Clash Verge's `profiles.yaml` or overwrites Mihomo's `/configs`.
