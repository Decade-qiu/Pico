# AGENTS.md

Guide for AI agents and contributors developing, verifying, and shipping **Pico**.

## Stack & Project Layout

- **Backend & Shell**: Tauri v2 + Rust (`tokio`, `rusqlite` WAL, `tokio-tungstenite`, `reqwest`, `boa_engine`)
- **Frontend**: SolidJS + TypeScript + Tailwind CSS v4 + uPlot + `@tanstack/solid-virtual` + CodeMirror 6 (lazy-loaded)

```text
src-tauri/src/
├── collector/      # Mihomo WS engine, app/icon resolver, 360s second ring, closed-conn ring
├── core_manager/   # Bundled Mihomo child lifecycle, profile validation/activation, Geo updates
├── db/             # SQLite schema migrations, DictCache, batch writer, rollup/GC, history/audit/saved_views queries
├── discovery/      # Local Clash/Mihomo controller auto-discovery (external mode)
├── enhance/        # Profile YAML merge, seq/Pico rule edits, isolated JS script worker (boa_engine)
├── ipc/            # Tauri invoke commands and realtime stream channels
├── macos/          # Hide-on-close window & WKWebView release, system tray, pico-icon:// protocol
├── mihomo/         # REST client, WS/IPC transport, API models
├── profiles/       # Multi-profile catalog, revisions, drafts, update scheduler, script grants
├── sysproxy_mgr/   # macOS system proxy takeover, recovery journal, Proxy Guard, simulated backend
├── system_monitor/ # Local OS samplers, 5-minute trends, panel scheduling, tray metrics
├── appearance.rs   # Native window theme and vibrancy sync
├── config.rs       # Atomic settings.json persistence
└── state.rs        # Shared AppState, LiveRuntimeStore & ProxySwitchCheck

src/
├── components/  # Feature UI components (charts, common, layout, overview, profiles, proxies, settings, system, tables)
├── i18n/        # zh / en reactive dictionary
├── ipc/         # Typed Tauri invoke & channel wrappers
├── pages/       # Overview, RoutingAudit, Connections, Proxies, Profiles, SystemResources, Settings
├── stores/      # Reactive SolidJS stores and window session persistence
├── styles/      # app.css (appearance/theme/accent/chart tokens), profileControls.css, system.css
└── utils/       # Formatting, appearance, chart scale/theme, coverage, time-range, Clash rule, proxy/profile & CSV helpers

tests/
├── overview.test.mjs  # Node unit tests for frontend utilities
└── monitor-layout.m   # Offscreen macOS menu bar rendering & hit-testing (make test-monitor-layout)
```

## Non-Negotiable Rules

### 1. Always Develop Against an Isolated Data Directory
- Always run `make dev-isolated` (`make dev` is an alias, writing to `.pico-dev-data/`). Debug and `PICO_DATA_DIR` runs automatically skip OS `autolaunch` mutations and force the simulated system proxy backend (zero real OS proxy writes).
- `make dev-shared` is intentionally disabled, and bare `pnpm tauri dev` without `PICO_DATA_DIR` is rejected by `core_manager::storage::lock_root` to prevent contending with production `/Applications/Pico.app` on SQLite, ports, or system proxy state.

### 2. Security & Local Proxy Safety
- Never hardcode personal API secrets, custom controller ports, subscription URLs, node names, or local absolute paths into source code, configs, or tracked docs.
- Every `reqwest::Client` targeting the local Mihomo controller must call `.no_proxy()` so requests never loop through the system proxy port.

### 3. UI, i18n & Cross-Platform Guardrails
- **Design tokens & icons**: Use CSS variables from [src/styles/app.css](src/styles/app.css) and linear SVG icons from [src/components/common/Icons.tsx](src/components/common/Icons.tsx). Appearance is driven by `html[data-appearance|data-theme|data-accent|data-chart|data-vibrancy]`. Never mix raw system emojis into UI controls; use `tabular-nums` with stable widths for live-updating numbers.
- **Bilingual parity**: Keep `zh` and `en` dictionaries in sync in [src/i18n/index.ts](src/i18n/index.ts).
- **Cross-platform builds**: Gate all macOS-only Rust, Objective-C, and C APIs behind `#[cfg(target_os = "macos")]` so CI stays green on macOS, Windows, and Linux.
- **IPC & capability sync**: When adding or editing Tauri commands or window/event calls, update `src-tauri/src/ipc/commands.rs`, `src-tauri/src/lib.rs` (`generate_handler!`), `src-tauri/capabilities/default.json`, `src/ipc/types.ts`, and `src/ipc/commands.ts` together.

## Development & Verification Workflow

Always invoke build, format, and test commands through `make` rather than bare `pnpm` / `cargo` / `node` — `Makefile` sets the toolchain `PATH` for non-interactive shells and runs `fetch-core` automatically before `dev-isolated`, `check`, `test`, and `build`.

```bash
make fmt                  # Format Rust code (when editing src-tauri/)
make check                # Mandatory gate: fetch-core + pnpm build + Node/Rust tests + rustfmt + clippy (-D warnings)
make test                 # Run Node + Rust unit tests only
make dev-isolated         # Run locally with isolated data dir and simulated system proxy
make test-monitor-layout  # macOS only: verify menu bar rendering and click regions after tray/layout edits
```

### Pre-Commit Checklist
- [ ] `make check` passes with zero errors and zero Clippy warnings.
- [ ] Menu bar or tray layout edits pass `make test-monitor-layout` on macOS.
- [ ] UI/chart edits verified across light & dark themes, zh/en, privacy mode, and zero console errors.
- [ ] Release checks (`make build` / `make install-mac`) keep `.pico-dev-data/` and `docs/dev/` untracked.
