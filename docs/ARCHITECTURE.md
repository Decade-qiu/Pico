# Architecture Overview

Pico is a Tauri v2 desktop app with a resident Rust collector, a tiered local SQLite store, and a SolidJS UI. The collector talks to the local Mihomo / Clash External Controller. The UI talks to Rust over in-process IPC.

## High-Level Architecture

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
    ProxyCtrl["Mihomo REST & Profiles\nProxy switch · Delay tests · Subscriptions"]
    DB[("SQLite WAL\nminute / hour / day + process")]
    IconWorker["Async Icon Extractor"]
  end

  subgraph Frontend["SolidJS Desktop UI (src)"]
    Overview["Overview & Entity Profiles"]
    Audit["Routing Audit"]
    Conns["Connections"]
    Proxies["Proxies"]
    Profiles["Profiles"]
    System["System Resources"]
    Settings["Settings"]
  end

  OS --> Monitor
  Monitor --> System
  Monitor --> Tray
  LiveStore -->|"Optional Mihomo rates"| Tray
  Settings -->|"Monitor preferences"| Monitor
  Mihomo -->|"1s WS frames"| Engine
  Mihomo <-->|"On-demand REST (.no_proxy)"| ProxyCtrl
  Engine --> Ring1s
  Engine --> LiveStore
  Engine --> Acc
  Engine -->|"First sight of .app"| IconWorker
  Acc -->|"Batch flush + retry"| DB
  Ring1s -->|"Live <= 300s"| Overview
  Ring1s -->|"Live <= 300s"| Audit
  DB --> Overview
  DB --> Audit
  LiveStore --> Conns
  ProxyCtrl --> Proxies
  ProxyCtrl --> Profiles
  DB --> Settings
```

## Core Subsystems

### Collection (`collector/engine.rs`)

The collector reads 1 Hz `/connections` frames. The first frame after connect or resume records baselines only, so a restart does not invent a traffic spike. Existing connections subtract integer byte counters. New connections resolve app, domain, proxy, and rule IDs in one SQLite transaction. Each connection ID increments `conn_count` once.

Minute buckets stay in memory and flush to SQLite in batches. A failed flush is merged back and retried. All writes use `BEGIN IMMEDIATE` with a busy timeout.

### Queries

Live windows of up to 300 seconds can be served from `SecondRingBuffer` (360 one-second frames). `1m` uses 1-second points. `5m` uses 5-second sums. If the buffer does not yet cover the window, earlier chart slots stay blank and SQLite still supplies totals and rankings.

Longer or historical ranges read SQLite. Foreground queries wait briefly for a WAL flush when in-memory buckets overlap the range, then run in one deferred read transaction. Queries stitch `stats_hour` / `stats_day` with the live `stats_minute` tail, using half-open `[aligned_start, end_ts)` bounds. Chart buckets coarsen with the selected span and stay within 720 points.

Entity profiles, routing audit pages, and `⌘K` search load on demand. Audit lists are paginated.

### Bundled Mihomo on macOS

The production app on macOS 14.4+ requires a [privileged LaunchDaemon](TUN.md) for the bundled core. Pico stays in the login session and performs profile validation, downloads and static checks there. The service checks the console user and pinned build identities. It verifies a private copy of the core, spawns it as root, checks TCP and UDP ownership, and reaps it when the owning XPC connection closes.

The controller socket stays in a root-only directory. Each REST or WebSocket connection uses a connected descriptor passed back over authenticated XPC after checking the peer PID. Mihomo manages TUN directly. Pico verifies hot reloads against the running configuration and the service’s read-only route checks. The external controller path remains independent.

### App attribution and icons (`collector/app_resolver.rs`)

Helper binaries collapse into the host `.app` bundle. The raw process name is kept for drill-down. Common macOS daemons map to readable labels. Icons are extracted off the hot path, cached under `icons/`, and served through `pico-icon://`.

### Window, tray, and background work

Closing the main window (`⌘W`) hides it and pauses UI subscriptions. Reopening within three minutes cancels the timer and reuses the WebView. After three uninterrupted minutes, Pico destroys the hidden window and its WebView. Minimizing the window or hiding the app leaves the timer off. The collector and menu bar continue running throughout, and SQLite flushes run less often in the background.

On macOS, selecting text in an editor can cause Writing Tools to retain the detached `WKWebView`. Pico keeps a weak reference during destruction and checks it on the next main queue turn after `Destroyed`. If the view still exists and has no window or superview, Pico calls WebKit’s private `_close` selector when available. This closes the old page even if the system takes longer to release the view. To check this path, select a long paragraph in the editor, close the window, and verify that the original WebContent process exits before reopening.

While the app runs, Rust keeps an in-memory copy of the selected page, filters, and sort controls. Each window generation numbers its updates so late messages cannot replace newer state. On recreation, the UI restores the controls, applies any explicit menu destination, and loads the selected page before showing the window. Results are fetched again. Process monitoring requires a fresh opt-in. Quitting Pico discards the window session.

Changing the controller, its credentials or the managed instance reconnects the Mihomo WebSocket. UI preferences do not tear down the stream. On quit, the collector flushes remaining buckets.

The system monitor in `system_monitor/` is independent of Mihomo. CPU, memory, and interface rates stay in memory for five minutes and never enter the traffic database. See [SYSTEM_MONITOR_SUPPORT.md](SYSTEM_MONITOR_SUPPORT.md) for sampling and hardware details.

### Proxies and subscriptions

Proxies reads policy groups, latency and native `proxy-providers` from the connected controller. Switching a `Selector` can snapshot connections for optional cleanup. Controller HTTP clients use `.no_proxy()`.

Profiles manages private subscription revisions, drafts, update schedules, script grants and per-profile selections in `profiles/catalog.json` and its adjacent version directories. The core index in `profiles.yaml` tracks validated runtime versions. Import, activation and system proxy takeover are separate actions.

Pico disables Mihomo’s `profile.store-selected` because subscriptions share one cache and can reuse group names. Before reloading the same subscription, Pico reads the live manual selectors. It checks group membership against the new runtime and restores valid choices before verifying routing and committing both indexes. Missing choices fall back to the updated profile’s defaults and trigger a partial restoration warning for saved selections. Switching profiles uses the destination’s own choices. Replacing a subscription URL resets them.

The scheduler and manual refresh share one validation and activation path. An open profile editor holds the latest download in `versions.incoming`. Only changes to the source file or its file draft create a conflict. The matching editor session releases a clean download on close. The scheduler also recovers held downloads after a WebView or app restart. A refresh can reload only the current running managed profile. Independent enhancement drafts survive updates. The catalog records application time separately from download time, and a failed refresh leaves the last working configuration in place.

The renderer applies profile sequence edits, global Merge and Script, then profile Merge and Script. Pico inserts individual rules at the top or before the first `MATCH`, with profile rules ahead of global rules at each position. A confirmed preview reuses the rendered bytes. Changes to the catalog, core generation or managed process setting invalidate outstanding previews.

### Charts and development isolation

uPlot curves use a monotone spline so values do not undershoot below zero. `PICO_DATA_DIR` isolates settings, SQLite, and icon caches for local development. Debug and `PICO_DATA_DIR` runs skip login-item changes.
