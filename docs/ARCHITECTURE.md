# Architecture Overview

This document describes Pico's system architecture, data pipeline, hot/cold query strategy, and background low-overhead design.

---

## 1. High-Level Architecture

Pico combines a **resident Rust collection engine**, a **tiered local SQLite (WAL) store**, and a **lightweight SolidJS UI** inside Tauri v2, communicating over zero-overhead in-process IPC.

```mermaid
flowchart LR
  Mihomo["Mihomo / Clash Core\nWS /connections · REST API"]

  subgraph RustCore["Rust Engine (src-tauri)"]
    Engine["Collector Engine\nDelta calibration · App/Process resolution"]
    Ring1s["SecondRingBuffer\nIn-memory 120s per-second ring"]
    LiveStore["LiveRuntimeStore\nActive conns + closed ring"]
    Acc["MinuteAccumulator\nIn-memory minute pre-aggregation"]
    DB[("SQLite WAL\nminute / hour / day + process")]
    IconWorker["Async Icon Extractor\nInfo.plist / sips / NSWorkspace"]
  end

  subgraph Frontend["SolidJS Desktop UI (src)"]
    Overview["Overview\n4-KPI · Curves · 4D Drill-Down"]
    Conns["Connections\n60s Wave · Virtual Table"]
    Settings["3-Tab Settings\nConnection · General · Storage"]
  end

  Mihomo -->|"1s WS frames"| Engine
  Engine --> Ring1s
  Engine --> LiveStore
  Engine --> Acc
  Engine -->|"First sight of .app"| IconWorker
  Acc -->|"Adaptive batch flush"| DB
  Ring1s -->|"<= 120s queries"| Overview
  DB -->|"> 120s DEFERRED snapshot"| Overview
  LiveStore -->|"On-demand Tauri Channels"| Conns
  DB -->|"Footprint & maintenance"| Settings
```

---

## 2. Core Subsystems

### 2.1 Incremental Collection & Calibration (`collector/engine.rs`)
- **Baseline re-alignment**: The first frame after connecting or resuming from pause establishes `last_up` / `last_down` baselines without recording deltas, preventing artificial spikes on cold start or resume.
- **Fast vs. slow path**: Existing connections execute pure integer delta subtraction with zero string parsing or dictionary queries. Only newly observed connections resolve app bundles, root domains, proxy chains, and rules through `DictCache`.
- **Connection deduplication**: Each connection ID increments `conn_count` exactly once on first sight; subsequent ticks across minutes accumulate byte deltas only.

### 2.2 Hot/Cold Hybrid Query Engine (`collector/second_ring.rs` + `db/query.rs`)
To deliver both **1-second live precision (`1m`)** and **fast 30-day analytics**:
- **Ultra-hot path (`span <= 120s`, e.g. `1m` preset)**:
  - Each 1s frame pushes non-zero deltas referencing a shared `Arc<SecondMeta>` into `SecondRingBuffer` (120-frame cap, tens of KB in RAM).
  - Queries aggregate directly in memory with zero SQLite locking while supporting the exact same 3-way traffic scope and full cross-filtering (apps, processes, domains, proxies, rules).
- **Warm/cold path (`span > 120s`, e.g. `1h`, `Today`, `7d`, `30d`)**:
  - Each `query_overview_snapshot` runs inside a single read-only `TransactionBehavior::Deferred` SQLite transaction so KPIs, series, and all four leaderboards reflect a consistent snapshot.
  - Queries stitch rolled-up `stats_hour` / `stats_day` tables with unrolled `stats_minute` live tails using `UNION ALL` keyed on `meta_kv` watermarks (`last_hourly_rollup_ts`, `last_daily_rollup_ts`), preventing any blind spot between rollups.
  - Adaptive bucket sizing: `<= 2h` → 1m, `<= 6h` → 5m, `<= 24h` → 15m, `<= 7d` → 1h, `> 7d` → 6h or local calendar day.

### 2.3 App Attribution & Asynchronous Icon Extraction (`collector/app_resolver.rs`)
- **Outermost `.app` collapsing**: Nested helper binaries (e.g., `Cursor.app/.../Cursor Helper.app/...` or `ChatGPT.app/.../codex`) collapse into their host `.app` bundle while preserving the raw process name in `dim_processes`, enabling both host-app grouping and per-process drill-down/filtering.
- **macOS daemon mapping**: Common system daemons (`com.apple.WebKit.Networking`, `nsurlsessiond`, `cloudd`, `apsd`, `mDNSResponder`, `trustd`) map to clear labels.
- **Non-blocking icon extraction**: Hot collection paths perform zero disk I/O. On first sight of a `.app` bundle, a `spawn_blocking` task extracts the icon (`Info.plist` `CFBundleIconFile`/`CFBundleIconName` → `sips`, falling back to JXA `NSWorkspace.iconForFile` for `Assets.car`-only apps), caches `v2_*.png` under `icons/`, and serves it via the custom `pico-icon://` URI scheme.

### 2.4 Hide-on-Close & Zero-Render Background Mode (`macos/window.rs` + `App.tsx`)
- **Instant flicker-free reopen**: Closing the main window (`⌘W`) intercepts `WindowEvent::CloseRequested`, hides the window instead of destroying the WebView, and emits `pico://window-visible(false)`. Reopening from the menu bar or Dock is instant (`< 16ms`) with no blank flash.
- **Complete background suspension**: When hidden, the frontend immediately unsubscribes both `subscribeRealtimeWave` and `subscribeConnectionsView` Tauri channels and halts overview refresh intervals. Once subscriber maps are empty, the Rust engine stops all IPC pushes and relaxes SQLite WAL flushes from `1–5s` to `15s`, dropping WebKit background CPU to ~`0%`.
- **Cold-start & silent launch**: Initial window creation starts hidden and reveals on the first SolidJS paint (`requestAnimationFrame`, with a 450ms Rust fallback). `--silent` login autostart skips window creation until the user opens Pico manually.
- **Graceful shutdown**: Quitting from the tray signals `shutdown_tx` and waits up to 1s for the collector to flush all in-memory buckets before exiting.

### 2.5 Visualization & Multi-Instance Isolation
- **Monotone smooth curves (`utils/chartScale.ts`)**: Custom Fritsch-Carlson monotone cubic Hermite spline builder for uPlot prevents negative undershoot below `0` and peak overshoot, paired with vertical gradient fills and base-1024 pseudo-log / linear scales.
- **Database isolation (`PICO_DATA_DIR`)**: Setting `PICO_DATA_DIR` directs settings, SQLite files, and icon caches to a separate directory so local development (`make dev-isolated`) never interferes with a 24/7 production `Pico.app`.
