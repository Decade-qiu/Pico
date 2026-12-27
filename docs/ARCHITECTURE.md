# Architecture Overview

This document describes Pico's system architecture, data pipeline, hot/cold query strategy, and background low-overhead design.

---

## 1. High-Level Architecture

Pico combines a **resident Rust collection engine**, a **tiered local SQLite (WAL) store**, and a **lightweight SolidJS UI** inside Tauri v2, communicating over zero-overhead in-process IPC.

```mermaid
flowchart LR
  Mihomo["Mihomo / Clash Core\nWS /connections · REST API"]

  OS["Local OS counters and sensors"]
  subgraph RustCore["Rust Engine (src-tauri)"]
    Monitor["System monitor\n5-minute in-memory trends"]
    Tray["Tray summary and metric columns"]
    Engine["Collector Engine\nDelta calibration · App/Process resolution"]
    Ring1s["SecondRingBuffer\nIn-memory 360s per-second ring"]
    LiveStore["LiveRuntimeStore\nActive conns + closed ring"]
    Acc["MinuteAccumulator\nIn-memory minute pre-aggregation"]
    ProxyCtrl["Mihomo REST & Profiles\nProxy switch · Delay tests · Dual-track subs"]
    DB[("SQLite WAL\nminute / hour / day + process")]
    IconWorker["Async Icon Extractor\nInfo.plist / sips / NSWorkspace"]
  end

  subgraph Frontend["SolidJS Desktop UI (src)"]
    Overview["Overview & Entity Profiles\n4-KPI · Curves · 4D Drill-Down"]
    Audit["Routing Audit\nIP/Unknown · MATCH · Split Route"]
    Conns["Connections\n60s Wave · Virtual Table"]
    Proxies["Proxies & Subscriptions\nGroups · Latency · Quota"]
    System["System Resources"]
    Settings["4-Tab Settings\nConnection · General · Appearance · Storage"]
  end

  OS --> Monitor
  Monitor -->|"Visible panel only"| System
  Monitor --> Tray
  LiveStore -->|"Optional Mihomo rates"| Tray
  Settings -->|"Monitor preferences"| Monitor
  Mihomo -->|"1s WS frames"| Engine
  Mihomo <-->|"On-demand REST (.no_proxy)"| ProxyCtrl
  Engine --> Ring1s
  Engine --> LiveStore
  Engine --> Acc
  Engine -->|"First sight of .app"| IconWorker
  Acc -->|"Adaptive batch flush + retry"| DB
  Ring1s -->|"Live <= 300s (covered)"| Overview
  Ring1s -->|"Live <= 300s (covered)"| Audit
  DB -->|"Sync flush + DEFERRED snapshot"| Overview
  DB -->|"Sync flush + DEFERRED snapshot"| Audit
  LiveStore -->|"On-demand Tauri Channels"| Conns
  ProxyCtrl -->|"On-demand IPC"| Proxies
  DB -->|"Footprint & maintenance"| Settings
```

---

## 2. Core Subsystems

### 2.1 Incremental Collection & Calibration (`collector/engine.rs`)
- **Baseline re-alignment**: The first frame after connecting or resuming from pause establishes `last_up` / `last_down` baselines without recording deltas, preventing artificial spikes on cold start or resume.
- **Zero-copy fast path vs. transactional slow path**: WebSocket frames borrow strings (`Cow<'a, str>`) and keep `metadata` / `chains` as lazy `serde_json::value::RawValue` slices. Existing connections execute pure integer delta subtraction with zero sub-object JSON parsing, zero string clones, generational liveness tracking (`frame_gen`), and shared `Arc<SecondMeta>`. Only newly observed connections resolve dimensions through `DictCache` inside a single per-frame `LazyDictTx` (`BEGIN IMMEDIATE`), staging new connection state until `COMMIT` succeeds so a rollback never leaks orphan IDs into `tracked_map` or `MinuteAccumulator`.
- **Connection deduplication & lossless flush retry**: Each connection ID increments `conn_count` exactly once on first sight; subsequent ticks across minutes accumulate byte deltas only. All SQLite write transactions (`LazyDictTx`, `flush_minute_buckets`, and `run_periodic_rollup_and_gc`) use `BEGIN IMMEDIATE` so concurrent lock contention honors `busy_timeout = 3000ms` cleanly. Any failed SQLite flush (e.g., during a long `VACUUM`) merges buckets back into `MinuteAccumulator` via `merge_back` and retries cleanly on the next tick without dropping data.

### 2.2 Hot/Cold Hybrid Query Engine (`collector/second_ring.rs` + `db/query.rs` + `db/history.rs` + `db/routing.rs`)
To deliver both **high-resolution live views (`1m` at 1s, `5m` at 5s buckets)** and **fast arbitrary historical / custom-range analytics**:
- **Ultra-hot path (live `<= 300s` covered by RAM, e.g. `1m` / `5m` presets)**:
  - Each 1s frame pushes non-zero deltas referencing a shared `Arc<SecondMeta>` into `SecondRingBuffer` (360-frame cap, keeping a 60s cushion for `5m`, and also powering instant 60s live-wave backfill on subscribe).
  - `covers_range(start_ts, end_ts, now_ts)` checks whether a preset or zoom fits in the recent buffer. Spans up to 120s use 1s points. Longer buffered spans use 5s sums, starting at the requested lower bound.
  - While the buffer fills, both `1m` and `5m` use the available filtered samples at their usual resolution. The frontend uses `coverage` to leave earlier slots blank. SQLite continues to supply totals, rankings, and drill-downs. Zooms outside the buffer use SQLite for the chart too.
  - In-memory queries execute with zero SQLite locking while supporting the exact same traffic scope, protocol filter (`TCP`/`UDP`), metric sorting (`total`/`down`/`up`), full cross-filtering (apps, processes, domains, proxies, rules), as well as live **Entity Profile** and **Routing Audit** views.
- **Warm/cold path (`span > 300s` or historical/uncovered slices)**:
  - Before opening a read snapshot, foreground commands (`get_overview_snapshot`, `get_history_overview`, `get_history_dimension_page`, `inspect_time_bucket`, `get_entity_profile`, `get_routing_audit`, `get_routing_audit_detail`, `get_domain_children`, `get_app_processes`) synchronously await collector WAL flush confirmation (`request_flush_and_wait` / `request_flush_for_query_end`, bounded at `500ms`, skipped in `0ms` when no in-memory buckets overlap the queried range) so window reveals and manual refreshes never miss recently buffered traffic.
  - Each query runs inside a single read-only `TransactionBehavior::Deferred` SQLite transaction so KPIs, series, coverage summaries, period comparison deltas, leaderboards, entity profiles, and audit tables reflect a consistent snapshot.
  - Queries stitch rolled-up `stats_hour` / `stats_day` tables with unrolled `stats_minute` live tails using `UNION ALL` keyed on `meta_kv` watermarks (`last_hourly_rollup_ts`, `last_daily_rollup_ts`), aligning start boundaries down to the active tier's bucket floor and using strict half-open `< end_ts` upper bounds (with DST-aware local calendar day bucketing for `86400s` series).
  - Adaptive bucket sizing: `<= 2h` → 1m, `<= 6h` → 5m, `<= 24h` → 15m, `<= 7d` → 1h, `> 7d` → 6h or local calendar day (automatically coarsening up to weekly/multi-week buckets to respect the 720-bucket chart cap). Custom local date/time ranges are validated in Rust (`validate_custom_range`) against future/inverted bounds and DST transitions.
  - **Entity Profiles & Routing Audit (`db/routing.rs`, `db/routing/audit.rs`)**: `get_entity_profile` aggregates an app's or domain's totals, a 48-slot exit-drift timeline, observed routing paths (with live policy-group divergence detection in `EntityProfileDrawer`), related entities, and sub-items (processes or subdomains). `get_routing_audit` and `get_routing_audit_detail` serve paginated audit results (50 rows/page) and on-demand paginated detail drill-downs (IP network members, unknown-app/unknown-routing targets, and split-route paths/subdomains) without loading unbounded rows into UI memory.
  - On-demand entity search (`db/saved_views.rs::quick_search_entities`) powers the `⌘K` Command Palette with a hard 30-row cap and escaped `LIKE` matching so full dimension tables are never preloaded into UI memory.

### 2.3 App Attribution & Asynchronous Icon Extraction (`collector/app_resolver.rs`)
- **Outermost `.app` collapsing**: Nested helper binaries (e.g., `Cursor.app/.../Cursor Helper.app/...` or `ChatGPT.app/.../codex`) collapse into their host `.app` bundle while preserving the raw process name in `dim_processes`, enabling both host-app grouping and per-process drill-down/filtering.
- **macOS daemon mapping**: Common system daemons (`com.apple.WebKit.Networking`, `nsurlsessiond`, `cloudd`, `apsd`, `mDNSResponder`, `trustd`) map to clear labels.
- **Non-blocking icon extraction**: Hot collection paths perform zero disk I/O. On first sight of a `.app` bundle, a `spawn_blocking` task extracts the icon (`Info.plist` `CFBundleIconFile`/`CFBundleIconName` → `sips`, falling back to JXA `NSWorkspace.iconForFile` for `Assets.car`-only apps), caches `v2_*.png` under `icons/`, and serves it via the custom `pico-icon://` URI scheme.

### 2.4 Hide-on-Close & Zero-Render Background Mode (`macos/window.rs` + `macos/tray.rs` + `App.tsx`)
- **Instant flicker-free reopen**: Closing the main window (`⌘W`) intercepts `WindowEvent::CloseRequested`, hides the window instead of destroying the WebView, and emits `pico://window-visible(false)`. Reopening from the menu bar or Dock is instant (`< 16ms`) with no blank flash.
- **Traffic UI suspension**: When hidden, the frontend immediately unsubscribes both `subscribeRealtimeWave` and `subscribeConnectionsView` Tauri channels and halts overview refresh intervals. Once subscriber maps are empty, the Rust engine stops all IPC pushes, skips building `active_conns` snapshots until requested (`conn_snapshot_notify`), and relaxes SQLite WAL flushes from `1–5s` to `30s` batching (flushing immediately on window reveal, pause, foreground SQLite queries, or shutdown).
- **Non-disruptive settings updates**: Collector WebSocket sessions reconnect only when `controller_url` or `secret` actually changes (`connection_settings_changed`); updating UI preferences (`privacy_mode`, `favorite_nodes`, `language`, refresh cadence, etc.) never tears down the live stream.
- **Tray updates** — `macos/tray.rs` refreshes traffic menu items about every three seconds and masks top apps in Privacy Mode. `system_monitor/presentation.rs` owns the system summary and metric columns. It reuses the latest Mihomo tick when selected, respects the configured display interval and skips unchanged renders.
- **Cold-start & silent launch**: Initial window creation starts hidden and reveals on the first SolidJS paint (`requestAnimationFrame`, with a 450ms Rust fallback). `--silent` login autostart skips window creation until the user opens Pico manually.
- **Graceful shutdown**: Quitting from the tray signals `shutdown_tx` and waits up to 2s for the collector to flush all in-memory buckets before exiting.

#### Local system monitor

The Rust worker in `system_monitor/` runs independently of the Mihomo collector. It uses a separate Tauri channel and never writes samples to SQLite or changes the traffic collector’s flush schedule.

- **Background** — Rust samples CPU, memory and network interfaces once a second. `history.rs` retains up to 300 points per series for five minutes. The context menu also needs system volume usage and the selected temperature source, even in icon-only mode. Menu refresh settings control presentation, independently of source sampling periods.
- **Visible System Resources page** — The first frame carries the complete trend window. Later frames carry new points and current readings. Leaving the page or hiding the window stops panel pushes, swap, device I/O, battery details and unselected temperature sources, unless the process list is still in its one-minute grace period. Process enumeration requires an explicit start. Switching pages, losing focus, minimizing or hiding starts a one-minute timer; returning within that window keeps the list open and sampling. After one minute away, sampling stops and the list collapses. Pause still stops immediately.
- **Appearance** — Mode, theme, accent, chart palette and sidebar vibrancy persist in `settings.json`. The frontend applies CSS tokens from those prefs, and the native window theme and vibrancy stay in sync.
- **Concurrency** — Each source has at most one blocking task in flight. Changing its request invalidates late completions and resets its sampling baseline. On macOS, interface discovery has a separate lock from the thermal and memory pressure callbacks.

See [sampling intervals, hardware support and verification](SYSTEM_MONITOR_SUPPORT.md) for platform details.

### 2.5 On-Demand Proxy Control & Dual-Track Subscriptions (`mihomo/client.rs` + `discovery/profiles.rs`)
- **Zero background polling**: Policy groups, node latencies, and subscription metadata are fetched strictly on demand (page mount, Hide-on-Close window reopen while on the Proxies view, or manual refresh) with request sequencing to discard stale in-flight responses.
- **Post-switch connection check (`state.rs::ProxySwitchCheck`)**: When switching a `Selector` node via `select_proxy_node`, the backend requests a one-shot active connections snapshot from the collector loop (`conn_snapshot_req_tx`, zero idle overhead) and stores a 300s-TTL, 2,000-entry-capped check bound to `ws_session_epoch`. `inspect_switch_connections` classifies live connections into stale pre-switch vs. newly routed connections, and `close_switch_connections` re-validates session epoch, TTL, and still-stale IDs atomically before closing selected connections. Recent switches (capped at 12, backend-owned) and favorite nodes (capped at 200) persist atomically via temp-file rename (`NamedTempFile`).
- **Safe REST client & path encoding**: Latency tests and provider updates use a dedicated longer-timeout `action_http` client (also enforcing `.no_proxy()`). All node, group, and provider names are RFC 3986 path-segment percent-encoded to support CJK, emoji, spaces, `|`, `/`, and `%`. Group delay tests call `GET /group/:name/delay` and automatically fall back to 8-way concurrent single-node probes on HTTP 404.
- **Dual-track subscriptions**:
  - **Native `proxy-providers`**: Detects HTTP proxy providers via `GET /providers/proxies`, displays quota/expiration, and supports in-app hot reload via `PUT /providers/proxies/:name`.
  - **Clash Verge Rev remote profiles**: When no HTTP proxy providers are configured, reads local `profiles.yaml` read-only (keeping subscription URLs backend-only) to display quota/expiration, supports read-only `subscription-userinfo` header refresh cached in `AppState::live_profile_quotas` without mutating Clash files or Mihomo `/configs`, and offers a quick launch action to update in Clash Verge.

### 2.6 Visualization & Multi-Instance Isolation
- **Monotone smooth curves (`utils/chartScale.ts`)**: Custom Fritsch-Carlson monotone cubic Hermite spline builder for uPlot prevents negative undershoot below `0` and peak overshoot, paired with vertical gradient fills and base-1024 pseudo-log / linear scales.
- **Database & autostart isolation (`PICO_DATA_DIR`)**: Setting `PICO_DATA_DIR` directs settings, SQLite files, and icon caches to a separate directory so local development (`make dev-isolated`) never interferes with a 24/7 production `Pico.app`. Debug and `PICO_DATA_DIR` runs also skip OS login-item (`autolaunch`) mutations so dev binaries never register duplicate startup entries.
