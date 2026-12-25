<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="112" height="112" alt="Pico Logo" />

# Pico

**See what connects. See where it goes. See why.**

[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-000000?logo=apple&logoColor=white)](#build--run)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8D8?logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-stable-F74C00?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![SolidJS](https://img.shields.io/badge/SolidJS-1.9-2C4F7C?logo=solid&logoColor=white)](https://www.solidjs.com/)

[Why Pico](#why-pico) · [Supported Clients](#supported-clients) · [Build & Run](#build--run) · [Documentation](#documentation)

</div>

<br />

<div align="center">
<table>
  <tr>
    <td align="center"><img src="docs/assets/overview.png" width="440" alt="Pico Traffic Overview" /><br /><sub><b>Traffic Overview</b> — Multi-resolution curves & cross-dimensional drill-down</sub></td>
    <td align="center"><img src="docs/assets/connections.png" width="440" alt="Pico Live Connections" /><br /><sub><b>Live Connections</b> — 60s throughput wave & active connection inspector</sub></td>
  </tr>
</table>
</div>

---

## What is Pico?

Pico is a local-first, ultra-lightweight desktop companion (~4 MB macOS DMG) for **Mihomo / Clash** traffic analytics and real-time monitoring. It connects directly to your local External Controller API, records traffic silently in the background, and shows exactly which apps, child processes, domains, routing rules, and proxy nodes consume your bandwidth.

Use **Overview** (`⌘1`) for proxy/direct totals, interactive smooth traffic curves from `1m` / `5m` (true 1-second resolution) up to `30d`, and cross-dimensional filtering across apps, processes, domains, rules, and nodes; **Connections** (`⌘2`) for a live 60-second throughput oscilloscope and searchable active/closed connection inspector; **Proxies** (`⌘3`) for policy group node switching, single-node and batch latency testing, and subscription quota tracking; and **Settings** (`⌘,`) for controller setup, latency probe preferences, and local storage maintenance. Closing the window (`⌘W`) hides it and suspends all UI rendering and IPC streams so reopening is instant with zero flicker.

## Why Pico

- **Cross-dimensional drill-down.** Inspect apps → child processes, root domains → subdomains, routing rules → target policy groups, and exit nodes/groups. Click any row to cross-filter, expand children independently, or right-click to exclude or jump to live connections.
- **Multi-resolution curves with clean scales.** Switch between `1m` / `5m` (in-memory 1s ring buffer), `1h`, `24h`, `7d`, and `30d`, drag to zoom any slice, and toggle between base-1024 pseudo-log and linear scales with overshoot-free monotone splines.
- **Local-first, tiered SQLite storage.** History stays strictly on your machine in SQLite (WAL mode) with automatic minute → hourly → daily rollup and retention—no accounts, no telemetry.
- **Native feel, near-zero idle overhead.** Crafted for macOS with a translucent vibrancy sidebar, unified toolbar, borderless grouped cards, and menu bar residency. Hidden windows unsubscribe from all live streams, dropping WebKit CPU to ~`0%`.
- **Lightweight proxy & subscription control.** Switch `Selector` policy group nodes directly via the Mihomo API, run single-node or full-group latency tests with configurable HTTP 204 targets, and track subscription quota/expiration with native `proxy-providers` hot reload or read-only Clash Verge Rev profile quota refresh—with zero background polling.
- **Zero-config discovery & bilingual UI.** Automatically discovers local Clash/Mihomo client configs and controller ports, with instant English / Simplified Chinese switching.

## Supported Clients

| Category | Supported Clients / Requirements |
| :--- | :--- |
| **Auto-Discovery** | Clash Verge Rev, Clash Party, FlClash, Stash, Mihomo CLI, Clash CLI |
| **Core Requirements** | HTTP `external-controller` enabled (`find-process-mode: always` recommended for complete app & process attribution regardless of rule order) |

> Clients configured with Unix-socket-only controllers are flagged during local discovery. See [docs/DATA_AND_COUNTING.md](docs/DATA_AND_COUNTING.md) for capture boundaries and counting semantics.

## Build & Run

### Requirements

- **Node.js 22+** and **pnpm**
- **Rust stable** (with `rustfmt` and `clippy`)
- **Linux only**: `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev`, `patchelf`

### Commands

```bash
make dev-isolated  # Start dev mode with an isolated DB (safe while Pico.app is running)
make check         # Run all gates: tsc, vite build, cargo fmt --check, cargo clippy
make fmt           # Format Rust source files
make build         # Build production bundle for the current OS (.dmg/.app, .msi/.exe, .deb/.AppImage)
make install-mac   # Build macOS Release and install to /Applications/Pico.app
```

- **Custom Data Dir**: Override the default data directory (`~/Library/Application Support/com.qzj.pico/` on macOS) via `PICO_DATA_DIR`.
- **Cross-Platform Releases**: Push a `v*` tag (or dispatch the GitHub Actions `Release` workflow manually) to build macOS (Apple Silicon & Intel), Windows, and Linux installers automatically.

## Documentation

- [Architecture Overview](docs/ARCHITECTURE.md)
- [Data Model & Counting Semantics](docs/DATA_AND_COUNTING.md)
- [Agent & Developer Guide](AGENTS.md)
