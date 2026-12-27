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
- `settings.json`: Controller endpoint, secret, language, refresh cadence, retention policy, privacy mode, appearance preferences (`appearanceMode`, `themeId`, `accentId`, `chartPaletteId`, `vibrancy`), menu bar preferences (`monitor`), and proxy latency/favorite/recent-switch preferences (written atomically via temp-file rename)

---

## 2. Tiered SQLite Schema

All fact tables use `WITHOUT ROWID` composite primary keys to keep disk footprint minimal:

| Table | Granularity | Dimensions / Purpose | Retention |
| :--- | :--- | :--- | :--- |
| `stats_minute` | 1 minute | `(bucket_ts, app, domain, proxy, rule, client, protocol)` with full subdomains | Default 7 days (configurable 1–30d) |
| `stats_hour` | 1 hour | Same dimensions with subdomains collapsed to root domain `root_id` | Default 90 days (configurable 7–365d) |
| `stats_day` | Local calendar day | Aggregated per true local calendar day (`chrono::Local`, DST & half-hour TZ safe) | Permanent |
| `stats_app_process_minute` / `_hour` | 1 min / 1 hour | Per-process breakdown `(app_id, process_id, proxy_type)` under each host app | Follows minute/hour retention |
| `stats_process_minute` / `_hour` | 1 min / 1 hour | Full-dimension process fact table enabling cross-filtering by individual child process | Follows minute/hour retention |
| `dim_apps`, `dim_processes`, `dim_domains`, `dim_proxies`, `dim_rules`, `dim_clients` | Dimension dictionaries | Integer-encoded lookup tables avoiding repeated string storage (`dim_rules` indexed on `rule_type` in schema v4) | Orphan temporary subdomains GC'd safely after minute expiry |
| `saved_views` | User presets | Stable-key filter view definitions (`id`, `name`, `group_name`, `tags_json`, `config_json`) | Persistent |
| `meta_kv` | Metadata & watermarks | Tracks `schema_version` (`4`), rollup watermarks (`last_hourly_rollup_ts`, `last_daily_rollup_ts`), and `routing_semantics_v2_ts` cutoff | Persistent |

Automatic rollup and pruning run every 30 minutes in the background (with in-memory domain cache reload whenever orphan subdomains are deleted, while protecting any subdomain still referenced by active connections, unflushed buckets, `stats_minute`, or `stats_process_minute`). Daily rollup waits until every UTC hour preceding a local midnight has been rolled into `stats_hour` and adds deltas on conflict, preserving exact byte conservation across 23h/25h DST transitions, timezone travel, and non-integer UTC offsets (e.g., UTC+5:30). You can also inspect footprint, run `Checkpoint + VACUUM`, reveal the folder in Finder/Explorer, or rebuild the icon cache from **Settings → Data & Storage**.

---

## 3. Counting Semantics & Common Questions

### 3.1 Capture Scope (System Proxy vs. TUN)
Pico derives **traffic history and application attribution** from Mihomo's `/connections` endpoint.
- **System proxy mode (e.g., `:7890`)**: Only traffic routed through the Clash proxy port appears in these statistics. Connections going directly out a physical NIC without honoring system proxy settings are not seen by Mihomo.
- **TUN mode**: Mihomo can also observe TCP/UDP traffic routed through the tunnel. Traffic that bypasses the tunnel and proxy stays outside these totals.

**System Resources** reads the operating system’s interface counters. The default view combines active physical Wi-Fi and Ethernet interfaces. Select a virtual interface separately to inspect its rates without counting the same transfer at two layers. The menu bar can show Mihomo rates, physical rates or a specific interface. These sources can differ. Interface samples stay in memory and never contribute to Proxy or Direct totals.

### 3.2 Domain Attribution & TLS SNI Sniffing
Target hostname resolution uses the priority order: `metadata.sniffHost` → `metadata.host` → `metadata.destinationIP`.
- Before IP classification and root-domain extraction, Pico normalizes targets by stripping IPv6 square brackets and trailing `:port` suffixes (e.g., `[2001:db8::1]:443` → `2001:db8::1`, `api.example.com:8443` → `api.example.com`) while preserving bare IPv6 addresses.
- When an application (or a local forwarder such as ProxyBridge sending traffic to `:7890`) connects to a raw destination IP over TLS, Mihomo's domain sniffer extracts the hostname from the TLS SNI extension (e.g., `*.googleapis.com`). Pico attributes that traffic to the sniffed domain rather than the bare IP; connections without SNI remain recorded under their destination IP.
- Root domains are extracted via the Public Suffix List (`psl`, e.g., `api.chat.openai.com` → `openai.com`, `p204-imap.mail.icloud.com.cn` → `icloud.com.cn`).

### 3.3 Proxy / Direct Classification, 3-Way Scope & Protocol Filtering
- Traffic is classified by the final exit node (`chains[0]`) in the proxy chain:
  - **Direct (`proxy_type = 0`)**: `DIRECT`, `PASS`, `COMPATIBLE`
  - **Proxy (`proxy_type = 1`)**: all other non-empty exit nodes
  - **Reject (`proxy_type = 2`)**: `REJECT`, `REJECT-DROP`, `REJECT-TINYGIF`, `REJECT-NO-DROP`
  - **Unknown (`proxy_type = 3`)**: missing or empty `chains`, stored as `__UNKNOWN__` rather than falling back to `DIRECT` (tracked from `routing_semantics_v2_ts` in schema v4 onward)
- The Overview toolbar's filter popover (`TrafficFilterPopover`) combines the **`All | Proxy | Direct`** traffic scope (default: **`Proxy`**) with the **`All | TCP | UDP`** protocol filter, applying both uniformly to the trend curve, interval connection count, drill-downs, and all four dimensional rankings. `REJECT` and `UNKNOWN` bytes are never folded into Direct or Proxy totals (including Today totals), while in the `All` scope ranking share denominators include all matched traffic so percentages stay consistent.
- In Policy Group mode (`entry_group`), a group only displays a `DIRECT` or `REJECT` badge when every routed connection inside that group shares the same traffic type; mixed groups (routing to both Direct and Proxy exits) omit the badge.

### 3.4 Time-Range Boundaries & Sampling Characteristics
- Overview's segmented bar provides five rolling presets (`1m`, `5m`, `1h`, `24h`, `7d`) alongside a **Custom** range popover with one-click local calendar shortcuts (`Today`, `Yesterday`, `This Week`, `Last Week`, `This Month`, `Last Month`) and arbitrary past date or `HH:MM` date/time selection (validated in Rust via `validate_custom_range` for future/inverted bounds and DST transitions; `30d` remains reachable via the `⌘K` Command Palette).
- Custom historical queries automatically pick the finest retained tier (`minute` for spans ≤ `min(retentionMinuteDays, 7)d` within minute retention, `hour` for spans ≤ `min(retentionHourDays, 90)d` within hour retention, and `day` for older or longer spans, coarsening buckets as needed to stay within the 720-bucket chart cap).
- The in-memory `SecondRingBuffer` holds up to 360 frames. The `1m` chart has 60 slots for per-second rates. The `5m` chart has 60 slots for five-second traffic totals. Its 59 completed buckets stay fixed while the current bucket accumulates bytes until the next five-second boundary.
- On startup the `1m` and `5m` charts leave intervals before the first buffered sample blank. Totals and rankings can include earlier traffic stored in SQLite. Once the buffer covers the window, the chart and rankings use the same in-memory frames.
- History views display a clickable binary **Collected / Uncollected** coverage strip aligned to the chart plot area and an inline expandable coverage details panel (`CoverageDetailsPanel`) backed by backend-merged uncollected gap ranges (`CoverageGapDetails`, bounded at 64 items with total count).
- SQLite queries evaluate half-open intervals `[aligned_start, end_ts)`: the lower bound aligns down to the active tier's bucket floor (minute, hour, or local midnight) so partial leading buckets are never dropped, while `< end_ts` prevents exact boundary timestamps from pulling in the next bucket.
- Because Mihomo's `/connections` WebSocket pushes 1Hz snapshots of currently live connections, ultra-short connections (`< 1s`) and the final `< 1s` tail before close are inherently unobserved by the API; Pico guarantees zero double-counting via baseline calibration on connect/resume and strictly monotonic per-connection deltas.

### 3.5 What Is the `MATCH` Rule vs. Unknown Routing?
`MATCH` is the final catch-all fallback rule in a Clash / Mihomo ruleset. Any connection that does not match an earlier explicit rule (`GeoSite`, `DOMAIN-SUFFIX`, `RULE-SET`, etc.) falls through to `MATCH` and routes to its configured fallback policy group. When Mihomo reports an empty `rule_type`, Pico records it separately as `__UNKNOWN__` (instead of folding it into `MATCH`) so **Routing Audit** can distinguish real `MATCH` fallbacks from missing routing metadata.

### 3.6 Preventing Local Proxy Loops & Safe Subscription Probes
Because Clash system proxy often exports `HTTP_PROXY` pointing to `127.0.0.1:7890`, all internal HTTP clients querying the local Mihomo External Controller explicitly enforce `.no_proxy()` so discovery, version checks, proxy queries/switching, delay probes, provider updates, and connection close requests always connect directly to loopback.

For read-only Clash Verge Rev remote profile quota checks (`refresh_profile_userinfo`), Pico inspects only the remote `subscription-userinfo` HTTP response header (trying direct/local-proxy fallback and dropping the body immediately), caches fresher values in memory while Pico runs, and never modifies Clash Verge's `profiles.yaml` or overwrites Mihomo's `/configs`.

### 3.7 App Attribution & `System / Unknown` (`find-process-mode`)
When Mihomo omits both `metadata.process` and `metadata.processPath` on a connection, Pico records it under `System / Unknown`. Two common causes explain most `System / Unknown` traffic:
- **Mihomo `find-process-mode: strict` + rule ordering**: In Mihomo's default `strict` mode, OS process lookup runs lazily only when rule evaluation reaches a `PROCESS-NAME` / `PROCESS-PATH` rule. Any connection that matches an earlier domain or IP rule short-circuits before process lookup, so Mihomo reports empty `process` / `processPath` even for browser traffic. Set `find-process-mode: always` in your Mihomo / Clash Verge Rev config (or place custom domain rules after process rules) for complete per-app attribution.
- **Mihomo internal connections (`type: Inner`)**: Core-initiated connections such as upstream DoH/DNS probes have no external client socket (`sourceIP: ""`, `sourcePort: "0"`), so no external application process exists to report.

### 3.8 Privacy Mode & Export Redaction
- **Non-destructive UI redaction (`⇧⌘P`)**: Pico saves the Privacy Mode preference in `settings.json`. It deterministically masks application names, child processes, domains, IP addresses and CIDR prefixes (preserving the standard `198.18.0.0/15` Fake-IP pool label), proxy nodes/groups/chains, rules, subscription names, controller/probe URLs, window titles, and macOS menu bar top-app entries without modifying any underlying SQLite records.
- **System process list** — In Privacy Mode, Rust sends temporary process aliases and omits executable names, PIDs and usernames. System process samples stay out of the traffic database.
- **Export Preview (`ExportPreviewModal`)**: Exports the top 20 items per dimension in the current sort order as Markdown, CSV, or JSON with an independent redaction toggle. CSV cell serialization (`src/utils/csv.ts`) neutralizes leading spreadsheet formula prefixes (`=`, `+`, `-`, `@`, tab, CR) with a leading apostrophe before RFC 4180 quoting.

### 3.9 Routing Audit & IP Classification (`⌘4`)
- **IP & Unknown**: Classifies direct IP connections into **Fake-IP** (`198.18.0.0/15`), **Private / Local** (RFC 1918, CGNAT `100.64.0.0/10`, loopback, link-local, multicast, IPv6 ULA/link-local — hidden by default with a toggle), and **Public** IPs, with optional network grouping (`/24` IPv4, `/48` IPv6, `198.18.0.0/15` Fake-IP). Also summarizes `System / Unknown` app traffic and `__UNKNOWN__` rule/exit traffic with on-demand paginated target lists.
- **MATCH Fallback**: Ranks domains and IPs hitting the `MATCH` rule by matched bytes (excluding `__UNKNOWN__`), showing each target's `MATCH` share, dominant exit, and primary source app.
- **Split Route**: Detects root domains routed through both Proxy and Direct exits within the selected window (always evaluating both sides regardless of the traffic scope filter), distinguishing concurrent splits (both sides in the same bucket) from temporal splits, with configurable minimum bytes and minor-side share thresholds.
