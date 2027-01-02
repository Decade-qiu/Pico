# AGENTS.md

Guide for AI agents and contributors developing, verifying, and shipping **Pico** (native macOS 14.4+ SwiftUI + AppKit + Rust in-process core).

## Stack & Project Layout

- **Native Shell (macOS 14.4+)**: Swift 6 (strict concurrency) + SwiftUI + AppKit (`app/Pico.xcodeproj`), linking `libpico_ffi.a` in-process.
- **Rust Core Workspace (`core/`)**: `pico-core` (`rlib`) + `pico-ffi` (`staticlib`/`rlib`, C ABI v1 in `core/pico-ffi/include/pico_ffi.h`, Release `panic = "unwind"` with explicit FFI catch-unwind boundaries).
- **Supported Targets**: Two independent single-arch macOS builds: `aarch64-apple-darwin` (`arm64`) and `x86_64-apple-darwin` (`x86_64`). No Universal Binary, no Windows/Linux.

```text
core/
├── Cargo.toml             # Workspace: pico-core + pico-ffi
├── core-assets.json       # Pinned macOS Mihomo (arm64/x86_64) + Geo SHA-256 manifest
├── pico-core/src/
│   ├── api/               # 76 typed core services (stats, core/profiles, proxies/settings)
│   ├── collector/         # Mihomo WS engine, app/icon resolver, 360s ring, closed-conn ring
│   ├── core_manager/      # Bundled Mihomo lifecycle, profile validation, Geo, session TUN
│   ├── db/                # SQLite WAL migrations, DictCache, rollup/GC, queries, saved_views
│   ├── discovery/         # Local Clash/Mihomo external controller discovery
│   ├── enhance/           # YAML merge, seq/Pico rule edits, isolated JS worker (boa_engine)
│   ├── mihomo/            # REST client (.no_proxy()), WS/Unix socket transport, pull+ACK logs
│   ├── profiles/          # Multi-profile catalog, drafts, update scheduler, script grants
│   ├── runtime/           # RuntimePolicy, HostEvent sink, panel state, tray snapshot, ShutdownCoordinator
│   ├── streams/           # Realtime wave, connections view, system monitor stream bindings
│   ├── sysproxy_mgr/      # macOS System Proxy takeover, recovery journal, Proxy Guard, SimulatedBackend
│   └── system_monitor/    # Local OS samplers, 5-minute trends, tray metrics
├── pico-ffi/
│   ├── include/pico_ffi.h # Fixed C ABI v1 header (80-byte PicoWaveTickV1 + 76 explicit symbols)
│   └── src/               # lifecycle, request, streams, events, error, api
└── tun/                   # Privileged macOS TUN helper daemon & XPC client

app/
├── Pico.xcodeproj/        # Xcode project (PicoCoreKit static lib, Pico.app, PicoAppTests)
├── PicoApp/
│   ├── App/               # main.swift (--pico-script-worker first), AppDelegate, Bootstrap, WindowCoordinator, TerminationCoordinator, LoginItemController, ShellCoordinator, AppearanceController, WindowSessionStore
│   ├── Bridge/            # CPicoFFI modulemap, FFIRouter, PicoCoreClient actor + 76 typed API methods, Sendable Codable DTOs
│   ├── Features/          # Localization (zh/en + privacy redaction), MainWindowView, MenuPopoverView
│   ├── MenuBar/           # StatusItemRenderer (F07 layout/hit-test), MenuBarController
│   └── Resources/         # Info.plist, LaunchAgents/com.qzj.pico.launcher.plist, Assets/
└── PicoAppTests/          # ABI layout & 86-capability matrix, request/race/1000-cycle, 20-round window/F07 layout, E2E/worker/fault tests

scripts/
├── fetch-mihomo.py        # Pure Python 3 stdlib pinned asset fetcher & verifier
├── check-core.sh          # Dual-arch Rust staticlib + pico-tun + C link probe
├── build-app.sh           # Single-arch Pico.app assembly, signing & verification -> dist/<TARGET>/Pico.app
├── verify-bundle.py       # Strict bundle layout/arch/Geo/codesign verifier + 5 negative tests
├── test-native.sh         # Bundle negative tests + PicoAppTests + real Mihomo loopback E2E + --silent SIGTERM
└── test-ffi-sanitize.sh   # ASan (where supported) / UBSan + MallocGuard + 8-thread concurrent FFI stress
```

## Non-Negotiable Rules

### 1. Always Develop & Test Against an Isolated Data Directory
- Always run `make dev-isolated` (`make dev` is an alias, writing to `.pico-dev-data/swift`). Debug, test, custom `PICO_DATA_DIR`, and dev-host runs resolve `RuntimePolicy` once at startup to isolated mode: **simulated system proxy**, **simulated TUN**, **simulated login item**, zero auto-updates, and `REAL_OS_WRITE_COUNT == 0`.
- `make dev-shared` is disabled, and dev builds without `PICO_DATA_DIR` are rejected (`use_make_dev_isolated`) to never contend with production `~/Library/Application Support/com.qzj.pico` or `/Applications/Pico.app`.

### 2. Security, Bundle Integrity & Local Proxy Safety
- Never hardcode personal API secrets, custom controller ports, subscription URLs, node names, or local absolute paths into source code, configs, or tracked docs.
- Every `reqwest::Client` targeting the local Mihomo controller must call `.no_proxy()`.
- Production Bundle ID stays `com.qzj.pico`. `Contents/MacOS/Pico` and `Contents/MacOS/pico-mihomo` must be non-symlink siblings, Geo lives strictly under `Contents/Resources/geo/` (single `geo` layer, zero CWD/dev-cache fallback), and nested `pico-mihomo` must be signed before `Pico.app`.

### 3. Concurrency, ABI & UX Guardrails
- Keep `core/pico-ffi/include/pico_ffi.h`, `core/pico-ffi/src/`, `app/PicoApp/Bridge/`, and `tests/fixtures/capability-matrix.json` synchronized (verified automatically by Rust & Swift tests).
- Never pass unretained Swift pointers across C; route callbacks strictly by numeric `(handle, id)` and copy borrowed C byte slices synchronously inside callbacks.
- All byte totals and rates stay strictly `u64` / `UInt64` (never routed through `Double`).
- Keep `zh` and `en` localization keys in 100% parity and enforce Privacy Mode across UI, menu bar, diagnostics, errors, and icon caches.
- In headless tests (`XCTest` / `PICO_HEADLESS_TEST=1`), `WindowCoordinator` stays headless and never toggles `NSApp.setActivationPolicy(.regular)`.

## Development & Verification Workflow

Always invoke build, format, and test commands through `make`:

```bash
make fmt                                    # Format Rust workspace (core/)
make check                                  # Mandatory gate: assets + fmt + clippy (-D warnings) + Rust tests + dual-arch probes + Swift 6 build + F07 layout + tun-relay
make build-app TARGET=aarch64-apple-darwin  # Build, sign & verify dist/aarch64-apple-darwin/Pico.app (supports PICO_APP_CONFIG=Debug|Release)
make build-app TARGET=x86_64-apple-darwin   # Build, sign & verify dist/x86_64-apple-darwin/Pico.app
make test-native                            # Bundle negative suite + PicoAppTests + real Mihomo loopback E2E + --silent SIGTERM test
make test-monitor-layout                    # Swift F07 menu bar offscreen rendering & hit-testing (1x/2x/narrow)
make test-tun-relay                         # Unprivileged macOS TUN XPC descriptor & packet relay test
make test-ffi-sanitize                      # FFI memory/UB sanitizer + 8-thread concurrent stress suite
make dev-isolated                           # Build & run isolated native Pico.app
```

### Pre-Commit Checklist
- [ ] `make check` passes with zero errors and zero Clippy / Swift 6 warnings.
- [ ] Dual-arch `make build-app` passes for both `aarch64-apple-darwin` and `x86_64-apple-darwin`.
- [ ] `make test-native` and `make test-ffi-sanitize` pass with `REAL_OS_WRITE_COUNT == 0`.
- [ ] `.pico-dev-data/` and `docs/dev/` remain untracked.
