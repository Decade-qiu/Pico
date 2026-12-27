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

Use **Overview** (`⌘1`) for proxy/direct totals, traffic curves across rolling presets (`1m`–`7d`), calendar shortcuts, and custom date/time ranges, period comparison, protocol (`TCP`/`UDP`) and cross-dimensional filtering, and Markdown/CSV/JSON export preview. **Connections** (`⌘2`) shows a live 60-second throughput graph and searchable active and closed connections. **Proxies** (`⌘3`) lets you switch nodes, inspect stale vs. new connections after a switch, pin favorites, test latency individually or in batches, and track subscription quotas. **Routing Audit** (`⌘4`) diagnoses split-routed domains, `MATCH` fallback traffic, direct IP / Fake-IP connections, and unknown app or routing attribution, with slide-over **Entity Profiles** and one-click Clash/Mihomo rule copying. **System Resources** (`⌘5`) shows local CPU, memory, network and hardware readings even when Mihomo is offline. **Settings** (`⌘,`) covers controller setup, latency probes, appearance, menu bar metrics and local storage. Press `⌘K` anywhere for the Command Palette, `⇧⌘P` to toggle Privacy Mode (redacting apps, domains, IP CIDRs, nodes, rules, URLs, and tray items for screen sharing), or `⌘W` to hide the window and suspend UI rendering and IPC streams.

## Why Pico

- **System Resources (`⌘5` or `Ctrl+5`).** Track CPU, memory and per-interface rates over the last minute or five minutes. Expand Network for charts and interface details. Click Start in Processes to search by display name, executable or PID and sort by CPU, memory or disk activity. Leaving the page or sending the window to the background keeps process sampling for one minute; returning within that window leaves the list open. After one minute away, sampling stops and the list collapses. On macOS, searching for an app also finds helpers that macOS labels with its name. CPU, memory and network trends continue while the window is hidden and when Mihomo is paused or offline. The macOS menu bar stacks each value above its label. Right-click the tray icon for CPU, memory, temperature and disk usage even when all metric columns are off. Choose metrics, order and refresh interval in **Settings → General → Menu Bar & Monitoring**. See [hardware support and verification](docs/SYSTEM_MONITOR_SUPPORT.md) for temperatures, fans, storage and battery.
- **Cross-dimensional drill-down & quick search (`⌘K`).** Inspect apps → child processes, root domains → subdomains, routing rules → target policy groups, and exit nodes/groups. Click any row to cross-filter, sort by total/down/up/delta, filter by TCP/UDP, expand children independently, open an **Entity Profile** drawer for exit drift timelines and observed routing paths, or use `⌘K` to search entities and run actions from any view.
- **Routing Audit (`⌘4`) & one-click rule copy.** Spot domains split across Proxy and Direct exits, high-traffic `MATCH` fallbacks, direct public/private/Fake-IP (`198.18.0.0/15`) traffic (optionally grouped by `/24` or `/48` network), and unattributed connections. Copy ready-to-paste YAML or plain-text `DOMAIN-SUFFIX`, `DOMAIN`, `IP-CIDR`/`IP-CIDR6`, or `PROCESS-NAME` rules directly from audit rows, entity profiles, or live connection details.
- **Multi-resolution curves with clean scales.** The live `1m` view shows per-second rates. The `5m` view shows 60 points per curve, each summing five seconds of traffic. The latest point updates as data arrives. Switch to `1h`, `24h`, or `7d`—or pick natural calendar shortcuts and any past custom date/time range—drag to zoom, inspect individual buckets, compare periods, or toggle between logarithmic and linear scales.
- **Local-first, tiered SQLite storage & safe export.** History stays strictly on your machine in SQLite (WAL mode) with automatic minute → hourly → daily rollup and retention—no accounts, no telemetry. Export summaries in Markdown, CSV (with formula-injection protection), or JSON, with optional privacy redaction (`⇧⌘P`).
- **Native feel, near-zero idle overhead.** Crafted for macOS with a translucent vibrancy sidebar, unified toolbar, borderless grouped cards, and menu bar residency. **Settings → Appearance** sets light/dark mode, theme, accent, chart palette and sidebar vibrancy. Hiding the window stops live UI streams and panel-only hardware polling. An open process list stays active for one minute, then stops. Rust keeps recent trends and the tray summary available in memory.
- **Lightweight proxy & subscription control.** Switch `Selector` policy group nodes directly via the Mihomo API, inspect and selectively close stale pre-switch connections, pin favorite nodes and jump back to recent switches, run single-node or full-group latency tests with configurable HTTP 204 targets, and track subscription quota/expiration with native `proxy-providers` hot reload or read-only Clash Verge Rev profile quota refresh—with zero background polling.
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
make check         # Run all gates: tsc, vite build, node tests, cargo fmt --check, cargo clippy, cargo test
make test          # Run frontend Node and Rust unit tests
make fmt           # Format Rust source files
make build         # Build production bundle for the current OS (.dmg/.app, .msi/.exe, .deb/.AppImage)
make install-mac   # Build macOS Release and install to /Applications/Pico.app
```

- **Custom Data Dir**: Override the default data directory (`~/Library/Application Support/com.qzj.pico/` on macOS) via `PICO_DATA_DIR`.
- **Cross-Platform Releases**: Push a `v*` tag (or dispatch the GitHub Actions `Release` workflow manually) to build macOS (Apple Silicon & Intel), Windows, and Linux installers automatically.

## Documentation

- [System Resources & Menu Bar — usage, hardware support and verification (中文)](docs/SYSTEM_MONITOR_SUPPORT.md)
- [Architecture Overview](docs/ARCHITECTURE.md)
- [Data Model & Counting Semantics](docs/DATA_AND_COUNTING.md)
- [Agent & Developer Guide](AGENTS.md)
