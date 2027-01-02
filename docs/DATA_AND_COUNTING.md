# Data Model & Counting Semantics

This document covers Pico's local storage, SQLite tiers, and traffic counting rules.

## Local Data Directory

Default locations:

- **macOS**: `~/Library/Application Support/com.qzj.pico/`
- **Windows**: `%APPDATA%\com.qzj.pico\`
- **Linux**: `~/.local/share/com.qzj.pico/`

Override with `PICO_DATA_DIR`. The directory contains:

- `data/local.db` (`-wal` / `-shm`): traffic statistics
- `icons/`: extracted application icons (`v2_*.png`)
- `settings.json`: controller, language, retention, privacy, appearance, menu bar, and proxy preferences

## Tiered SQLite Schema

Fact tables use `WITHOUT ROWID` composite primary keys.

| Table | Granularity | Purpose | Retention |
| :--- | :--- | :--- | :--- |
| `stats_minute` | 1 minute | Full dimensions, including subdomains | Default 7 days (1–30d) |
| `stats_hour` | 1 hour | Same dimensions, subdomains collapsed to root domain | Default 90 days (7–365d) |
| `stats_day` | Local calendar day | Long-term daily totals | Permanent |
| `stats_app_process_*` / `stats_process_*` | 1 min / 1 hour | Per-process breakdown and process cross-filtering | Follows minute/hour retention |
| `dim_*` | Dictionaries | Integer IDs for apps, processes, domains, proxies, rules, clients | Orphan subdomains GC'd after minute expiry |
| `saved_views` | User presets | Saved filter views | Persistent |
| `meta_kv` | Metadata | Schema version and rollup watermarks | Persistent |

Rollup and pruning run every 30 minutes. Daily rollup waits until the local day is complete in `stats_hour`, including DST and non-integer UTC offsets. **Settings → Data & Storage** shows footprint, retention, checkpoint / vacuum, the data folder, and icon-cache rebuild.

## Counting Semantics

### Capture scope

Traffic history and app attribution come from Mihomo's `/connections` endpoint.

- **System proxy**: only traffic that uses the Clash proxy port is counted.
- **TUN**: Mihomo can also see TCP/UDP traffic routed through the tunnel. Traffic that bypasses both the tunnel and the proxy is not counted.

**System Resources** reads OS interface counters. Those samples stay in memory and never contribute to Proxy or Direct totals.

### Domain attribution

Hostname priority is `metadata.sniffHost` → `metadata.host` → `metadata.destinationIP`. Targets are normalized by stripping IPv6 brackets and trailing ports. TLS SNI can attribute a raw-IP connection to the sniffed hostname. Root domains use the Public Suffix List.

### Proxy / Direct classification

Traffic is classified by the final exit node (`chains[0]`):

- **Direct**: `DIRECT`, `PASS`, `COMPATIBLE`
- **Proxy**: any other non-empty exit
- **Reject**: `REJECT`, `REJECT-DROP`, `REJECT-TINYGIF`, `REJECT-NO-DROP`
- **Unknown**: missing or empty `chains`, stored as `__UNKNOWN__`

Overview defaults to **Proxy** scope. `REJECT` and `UNKNOWN` bytes are not folded into Direct or Proxy totals. Protocol filters (`All` / `TCP` / `UDP`) apply to curves, connection counts, and rankings.

### Time ranges and sampling

Overview offers rolling presets (`1m`, `5m`, `1h`, `6h`, `12h`) and a Custom range with calendar shortcuts. `24h`, `7d`, and `30d` are available from `⌘K`. Queries use the finest retained tier that still covers the span.

The in-memory ring holds up to 360 frames. `1m` charts per-second rates. `5m` charts 5-second totals. History views show a Collected / Uncollected coverage strip.

Mihomo pushes 1 Hz snapshots of live connections, so connections shorter than one second can be missed. Pico avoids double-counting with baseline calibration and monotonic per-connection deltas.

### `MATCH` vs unknown routing

`MATCH` is the final catch-all rule. An empty `rule_type` is stored as `__UNKNOWN__`, not as `MATCH`, so Routing Audit can separate fallback traffic from missing metadata.

### Local proxy loops and subscription probes

Controller HTTP clients use `.no_proxy()` so requests to the local External Controller do not loop through the system proxy. Profile downloads follow the configured route and read quota data from `subscription-userinfo`. If the selected proxy is unavailable, the download fails. An unchanged subscription refreshes its metadata without reloading the core. For the macOS privileged core, Pico downloads and validates HTTP providers as the login user and stages file snapshots for Mihomo. Other controllers handle provider updates themselves.

### App attribution and `System / Unknown`

On macOS the privileged core looks up processes at routing time. Pico uses the reported metadata directly and skips the per-frame socket scan. External local controllers and isolated runs retain the socket fallback. Process rules can match connections that never appear in a 1 Hz snapshot.

When no process can be resolved, Pico records `System / Unknown`. Common causes include the following.

- `find-process-mode: strict` skips process lookup when an earlier domain or IP rule already matched. Set `find-process-mode: always` to request process lookup on every connection.
- Mihomo internal connections (`type: Inner`) have no client process.

### Privacy Mode and export

`⇧⌘P` masks apps, processes, domains, IPs, nodes, rules, subscriptions, and URLs in the UI and tray. SQLite records stay unchanged. Export preview can write Markdown, CSV, or JSON for the top 20 items per dimension. CSV export neutralizes spreadsheet formula prefixes.

### Routing Audit

- **IP & Unknown**: Fake-IP (`198.18.0.0/15`), private / local, and public IPs, with optional `/24` or `/48` grouping. Also lists unknown app or routing attribution.
- **MATCH Fallback**: domains and IPs that hit `MATCH`, excluding `__UNKNOWN__`.
- **Split Route**: root domains that used both Proxy and Direct in the selected window.
