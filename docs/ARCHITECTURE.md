# Architecture Overview

Pico is a native **macOS 14.4+ SwiftUI + AppKit** desktop app linking a headless **Rust** business core (`libpico_ffi.a`) in-process via a fixed C ABI v1 (`core/pico-ffi/include/pico_ffi.h`). The collector talks to the local Mihomo / Clash External Controller while the native shell manages windows, menu bar rendering, login items, and AppKit termination coordination.

## High-Level Architecture

```mermaid
flowchart LR
  Mihomo["Mihomo / Clash Core\nWS /connections · REST API"]
  OS["macOS OS Counters, Sensors & SCNetwork"]

  subgraph RustCore["Headless Rust Core (core/pico-core + core/pico-ffi)"]
    Policy["RuntimePolicy & Isolation\nInstanceLock · Simulated Backends"]
    Shutdown["ShutdownCoordinator\nRunning -> Preparing -> Vetoed | Committed -> Stopped"]
    Monitor["System Monitor\n5-minute in-memory trends"]
    Tray["TraySnapshot Builder\nPrivacy-sanitized independent summary"]
    Engine["Collector Engine\nDelta calibration · App/Process resolution"]
    Ring1s["SecondRingBuffer\nIn-memory 360s per-second ring"]
    LiveStore["LiveRuntimeStore\nActive conns + 300-item closed ring"]
    Acc["MinuteAccumulator\nIn-memory minute pre-aggregation"]
    ProxyCtrl["Mihomo REST, Profiles & Enhance\n.no_proxy() · isolated JS worker"]
    DB[("SQLite WAL\nminute / hour / day + process")]
    FFI["C ABI v1 (libpico_ffi.a)\n76 static symbols · 3 streams · PicoWaveTickV1"]
  end

  subgraph NativeShell["Native macOS Shell (app/PicoApp · Swift 6)"]
    Router["FFIRouter & actor PicoCoreClient\nSingle-resume requests · Bounded streams"]
    WinCoord["WindowCoordinator & WindowSessionStore\nGeneration/actionSeq · Controls-only restore"]
    MenuBar["MenuBarController & StatusItemRenderer\nNSStatusItem · F07 layout & hit-test"]
    TermCoord["TerminationCoordinator\nAppKit terminateLater · Veto -> Repair · SIGTERM"]
    UI["SwiftUI + AppKit Views\nM1 Core Console (M2-M4 full pages)"]
  end

  OS --> Monitor
  Mihomo -->|"1s WS frames"| Engine
  Mihomo <-->|"REST (.no_proxy)"| ProxyCtrl
  Engine --> Ring1s
  Engine --> LiveStore
  Engine --> Acc
  Acc -->|"Batch flush + retry"| DB
  Monitor --> Tray
  LiveStore --> Tray
  Policy --> FFI
  Shutdown --> FFI
  Tray --> FFI
  Ring1s --> FFI
  DB --> FFI
  ProxyCtrl --> FFI
  FFI <-->|"In-process C ABI v1"| Router
  Router --> WinCoord
  Router --> MenuBar
  Router --> TermCoord
  WinCoord --> UI
```

## Core Subsystems

### C ABI v1 & Swift Bridge (`core/pico-ffi` ↔ `app/PicoApp/Bridge`)

- **Fixed ABI**: `core/pico-ffi/include/pico_ffi.h` exposes `pico_abi_version`, `pico_run_script_worker_stdio`, lifecycle controls, 3 bounded push streams + idempotent `pico_unsubscribe`, and 76 statically-bound business symbols. All byte counters stay strictly `u64` / `UInt64` (zero `Double` intermediation). Realtime 1 Hz wave ticks pass by value via an 80-byte `PicoWaveTickV1` struct verified on both `arm64` and `x86_64`.
- **Ownership & Threading**: Swift borrows input byte pointers for the duration of the C call only; Rust copies them synchronously. Rust passes borrowed callback views; `FFIRouter` copies bytes into owned `Data` synchronously and routes purely by numeric `(handle, id)` without passing unretained Swift object pointers across C.
- **Exception Boundary**: Workspace Release builds use `panic = "unwind"` with explicit `catch_unwind` at every C entry point and Tokio supervisor tasks so internal panics never unwind across C ABI and always settle pending Swift continuations cleanly.
- **Bounded Streams**:
  - **Wave**: max 60 pending ticks, deduped by timestamp, overflow triggers history resync.
  - **Connections**: latest snapshot only (in-place coalescing), generation invalidated on query change.
  - **System Monitor**: strictly 1 decoding + 1 pending frame; drops or sequence gaps trigger full resubscribe.
- **Pull + ACK Logs**: `open_log_view`, `detach_log_view`, `control_logs`, and `next_log_batch` keep capture scoped to the active main window session (closed immediately on main window close; never auto-resumed on reopen).

### Native Shell, Window & Menu Bar (`app/PicoApp/`)

- **Entrypoint Priority (`main.swift`)**: `--pico-script-worker` is checked first (taking priority even over `--silent`) and runs `pico_run_script_worker_stdio()` before initializing `NSApplication`, windows, menus, or locks.
- **Bundle Integrity**: `Pico.app/Contents/MacOS/Pico` and `Contents/MacOS/pico-mihomo` are non-symlink single-arch siblings; Geo databases live strictly under `Contents/Resources/geo/` (single `geo` layer, zero CWD/dev-cache fallback); LaunchAgent plist (`Contents/Library/LaunchAgents/com.qzj.pico.launcher.plist`) passes `--silent` via `SMAppService.agent(plistName:)`.
- **WindowCoordinator**: Maintains `windowGeneration`, monotonic `actionSeq`, and allowlisted in-memory UI controls (`WindowSessionStore`) without persisting secrets, logs, query results, or process monitor activation. Closing the window tears down page streams, closes core logs, clears editing sessions, and switches Dock policy to `.accessory`.
- **MenuBarController & StatusItemRenderer**: Pure Swift + AppKit renderer supporting 1×/2× Retina tile caching, narrow-screen compaction via `auxiliaryTopRightArea`, fixed tabular digit widths, hit-testing, and privacy-sanitized right-click menus completely independent of foreground page subscriptions.
- **TerminationCoordinator**: Coordinates AppKit `.terminateLater`, voluntary quit/restart/update vetoing on System Proxy or TUN restore failure, safe replacement process spawn (preserving `PICO_DATA_DIR` in dev), and unified `SIGTERM`/`SIGINT` handling.

### Runtime Isolation

`RuntimePolicy` resolves isolation once during `pico_init`. Debug builds, tests, dev hosts, and custom `PICO_DATA_DIR` runs automatically force `SimulatedBackend` for System Proxy, simulated TUN, simulated Login Item, and disabled auto-updates (`REAL_OS_WRITE_COUNT == 0`), never touching production `~/Library/Application Support/com.qzj.pico` or `/Applications/Pico.app`.
