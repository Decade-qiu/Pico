# AGENTS.md

Guide for AI agents and contributors developing, verifying, and shipping **Pico**.

---

## Stack & Project Layout

- **Backend & Shell**: Tauri v2 + Rust (`tokio`, `rusqlite` WAL, `tokio-tungstenite`, `reqwest`)
- **Frontend**: SolidJS + TypeScript + Tailwind CSS v4 + uPlot + `@tanstack/solid-virtual`

```text
src-tauri/src/
├── collector/      # Mihomo WS engine, app/icon resolver, 360s second ring, closed-conn ring
├── core_manager/   # Bundled Mihomo child lifecycle, profile validation/activation, Geo updates
├── db/             # SQLite schema migrations, DictCache, batch writer, rollup/GC, history/coverage/routing/saved_views queries
├── discovery/      # Local Clash/Mihomo config & port auto-discovery
├── enhance/        # Profile YAML merge, rule/sequence edits, isolated JS script execution (boa_engine)
├── ipc/            # Tauri invoke commands and realtime stream channels
├── macos/          # Hide-on-close window manager, system tray, pico-icon:// protocol
├── mihomo/         # REST client, WS URL builder, API models
├── profiles/       # Multi-profile catalog, revisions, drafts, update scheduler, script grants
├── sysproxy_mgr/   # macOS system proxy takeover, recovery journal, and Proxy Guard
├── system_monitor/ # Local OS samplers, 5-minute trends, panel scheduling and tray metrics
├── appearance.rs   # Native window theme and vibrancy sync
├── config.rs       # Atomic settings.json persistence
└── state.rs        # Shared AppState, LiveRuntimeStore & ProxySwitchCheck

src/
├── components/  # charts (uPlot), common (icons, pickers, ActionMenu, CommandPalette, CopyRuleMenu, TrafficFilterPopover, TrafficSearchInput), layout, overview (EntityProfileDrawer, RoutingAuditPanel, ...), profiles, proxies, settings, system, tables
├── i18n/        # zh / en reactive dictionary
├── ipc/         # Typed Tauri invoke & channel wrappers
├── pages/       # OverviewPage, RoutingAuditPage, ConnectionsPage, ProxiesPage, ProfilesPage, SystemResourcesPage, SettingsPage (Connection / General / Appearance / Storage)
├── stores/      # appStore, appearanceStore, filterStore, auditStore, profileStore, profilesStore, connectionsStore, proxiesStore, privacyStore, systemMonitorStore, windowSession
├── styles/      # app.css (appearance, theme, accent and chart tokens for light & dark), profileControls.css, system.css
└── utils/       # Byte/rate formatters, appearance prefs, chart theme, monotone spline / binary scale, coverage strip, time-range, Clash rule, proxies, profiles, and CSV helpers

tests/
├── overview.test.mjs  # Node tests for traffic, coverage, time ranges, Clash rules, CSV safety and system monitor helpers
└── monitor-layout.m   # Offscreen macOS menu bar rendering and hit testing (make test-monitor-layout)
```

---

## Non-Negotiable Rules

### 1. Always Develop Against an Isolated Database
- **Always run `make dev-isolated`** (`make dev` defaults to `dev-isolated` and writes to `.pico-dev-data/`). Debug and `PICO_DATA_DIR` runs automatically skip OS `autolaunch` mutations so dev binaries never register duplicate login items.
- **Never** run `make dev-shared` or bare `pnpm tauri dev` while the production `/Applications/Pico.app` is running. Two instances writing to the same SQLite database will double-count every connection delta and contend on writes.
- Only use `make dev-shared` if production `Pico.app` has been explicitly quit from the menu bar first.

### 2. Security & Local Proxy Safety
- Never hardcode personal API secrets, custom controller ports, node names, or local absolute paths into source code, configs, or tracked docs.
- Every `reqwest::Client` targeting the local Mihomo controller must call `.no_proxy()` so requests never loop through the system proxy port.

### 3. UI, i18n & Cross-Platform Guardrails
- **Design tokens & icons**: Use CSS variables from [src/styles/app.css](src/styles/app.css) and linear SVG icons from [src/components/common/Icons.tsx](src/components/common/Icons.tsx). Appearance is driven by `html[data-appearance|data-theme|data-accent|data-chart|data-vibrancy]`. Never mix raw system emojis into UI controls. All live-updating numbers must use `tabular-nums` with stable widths to prevent jitter.
- **Bilingual parity**: Keep both `zh` and `en` dictionaries in sync in [src/i18n/index.ts](src/i18n/index.ts).
- **Cross-platform builds**: Gate all macOS-only APIs (`window_vibrancy`, `TitleBarStyle`, `plutil`/`sips`/`osascript`) behind `#[cfg(target_os = "macos")]` so CI stays green on macOS, Windows, and Linux.
- **IPC & capability sync**: When adding or editing Tauri commands or window/event calls, update `src-tauri/src/ipc/commands.rs`, `src-tauri/src/lib.rs` (`generate_handler!`), `src-tauri/capabilities/default.json`, `src/ipc/types.ts`, and `src/ipc/commands.ts` together.

---

## Development & Verification Workflow

Always invoke build, format, and test commands through `make` (`make fmt`, `make check`, `make test`) rather than bare `pnpm` / `cargo` / `node` — `Makefile` configures the toolchain `PATH` for non-interactive shells so commands do not fail with `command not found`.

Run these commands after making changes:

```bash
# 1. Format Rust code (when editing src-tauri/)
make fmt

# 2. Mandatory full quality gate (must pass with 0 errors and 0 warnings)
make check
# Runs:
#   pnpm build                                                        # tsc --noEmit && vite build
#   node --test tests/overview.test.mjs                               # frontend utility unit tests
#   cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
#   cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
#   cargo test --manifest-path src-tauri/Cargo.toml

# 3. Run unit tests only (Node + Rust)
make test

# 4. Run locally with an isolated database
make dev-isolated
```

### Pre-Commit Checklist
- [ ] `make check` passes with zero errors and zero Clippy warnings.
- [ ] For chart or layout edits, verify both light and dark modes, zero console errors, smooth curve rendering, and cross-filtering.
- [ ] For release verification, run `make build` (or `make install-mac`) and ensure `.pico-dev-data/` and `docs/dev/` remain untracked.
