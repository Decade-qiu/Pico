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
    <td align="center"><img src="docs/assets/overview-dark.png" width="210" alt="Overview (Dark)" /><br /><sub><b>Overview</b> (Dark)</sub></td>
    <td align="center"><img src="docs/assets/audit-dark.png" width="210" alt="Routing Audit (Dark)" /><br /><sub><b>Routing Audit</b> (Dark)</sub></td>
    <td align="center"><img src="docs/assets/connections-light.png" width="210" alt="Connections (Light)" /><br /><sub><b>Connections</b> (Light)</sub></td>
    <td align="center"><img src="docs/assets/storage-light.png" width="210" alt="Data & Storage (Light)" /><br /><sub><b>Data & Storage</b> (Light)</sub></td>
  </tr>
</table>
</div>

---

## What is Pico?

Pico is a local-first desktop companion for **Mihomo / Clash** traffic analytics. It can run the bundled Mihomo core or connect to an existing controller. A single collector records traffic in the background and shows which apps, domains, routing rules, and proxy nodes use your bandwidth.

Use **Overview** (`⌘1`) for totals, traffic curves, and cross-dimensional drill-down; **Connections** (`⌘2`) for the live 60-second wave and active connections; **Routing Audit** (`⌘4`) for `MATCH` fallbacks, split routes, and unattributed traffic; and **Settings** (`⌘,`) for controller setup and local storage. **Proxies** (`⌘3`) switches nodes and tests latency. **Profiles** manages subscriptions, updates and quotas. **System Resources** (`⌘5`) shows local CPU, memory, and network readings even when Mihomo is offline. Press `⌘K` for the Command Palette, `⇧⌘P` for Privacy Mode, or `⌘W` to hide the window.

## Why Pico

- **See what used the bandwidth.** Break down traffic by app, process, domain, rule, and exit node, then click through to filter, compare periods, or open an entity profile.
- **Audit how traffic was routed.** Find `MATCH` fallbacks, domains split across Proxy and Direct, direct IP / Fake-IP traffic, and connections with missing app or rule attribution.
- **Local-first, zero telemetry.** History stays on your machine in tiered SQLite storage. There is no account, and exports can redact names before sharing.
- **Lightweight and ready to use.** Pico discovers local Clash / Mihomo controllers, stays resident with low idle overhead, and switches between English and Simplified Chinese.

## Using the built-in core

1. In **Profiles**, paste a subscription URL and choose **Direct**, **System proxy** or **Pico proxy**. Import saves a private copy. You can also load a local Mihomo YAML file in **Settings → Core & Proxy**.
2. Select the profile and review its configuration before choosing **Activate**. Use **Rules** for individual routes, **Merge** for YAML overrides and **Script** for dynamic changes. Script versions require explicit authorization. Activation downloads supported HTTP providers directly. Profile-controlled TUN, extra listeners and local file dependencies require an external client.
3. On macOS 14.4 or later, approve installation of the [privileged core service](docs/TUN.md) on first activation. The bundled Mihomo runs as root even with TUN off. Pico runs as your login user. After an update changes a pinned build fingerprint, choose **Repair service** and authorize the new build. External controllers work without this service.
4. Point an application at the loopback **Mixed** port using HTTP or SOCKS5. On macOS, you can also enable **System Proxy** or **TUN** under **Settings → Core & Proxy**. Both start off. TUN uses Mihomo’s native network stack and can capture traffic from apps that ignore the system proxy.
5. Use **Proxies** to change the mode or selection. Use **Settings → Core & Proxy** to stop the core, switch back to a saved external controller, or uninstall the service before deleting Pico.

With **Auto update** enabled, Pico checks for updates on the server’s schedule or at your custom interval. If the server provides no schedule, set a custom interval in **Profile info**. Pico validates and applies updates to the running profile automatically. Other profiles update quietly in the background. If you have the editor open, Pico holds the latest download until you close it. A **Conflict** means the downloaded file and your local file have both changed. Choose which version to keep in **Edit file**. Rules, Merge and Script drafts are stored separately.

Fresh installations wait for an explicit choice. Existing installations keep their external connection and history. Profile checks use local targets only. If the rules do not provide a safe local test route, the UI reports the limited verification scope. A running configuration is preserved when a replacement cannot be verified.

## Supported Clients

| Category | Supported Clients / Requirements |
|---|---|
| **Built-in** | Bundled Mihomo, private control socket or named pipe, loopback Mixed port |
| **External discovery** | Clash Party, FlClash, Stash, Mihomo CLI, Clash CLI |
| **External requirements** | HTTP `external-controller` enabled (`find-process-mode: always` recommended for complete app attribution) |

See [docs/DATA_AND_COUNTING.md](docs/DATA_AND_COUNTING.md) for capture boundaries and counting semantics.

## Build & Run

The minimum macOS version for Pico is **14.4**, including external mode.

### Requirements

- **Node.js 22+** and **pnpm**
- **Rust stable** (with `rustfmt` and `clippy`) and **curl**
- **Linux only**: `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev`, `patchelf`

### Commands

The first build, test or development run prepares the pinned [Mihomo and Geo assets](src-tauri/core-assets.json). Later runs verify the local cache. For a cross-build, pass the Rust target triple to `make fetch-core TARGET=...`. See [third-party notices](THIRD_PARTY_NOTICES.md) for sources and licenses.

```bash
make fetch-core    # Preload and verify the target binary and offline Geo resources
make dev-isolated  # Start dev mode with an isolated DB (safe while Pico.app is running)
make check         # Run all gates: tsc, vite build, node tests, cargo fmt --check, cargo clippy, cargo test
make test-core-service  # macOS only, run the signed XPC and Mihomo checks as a regular user
make test          # Run frontend Node and Rust unit tests
make fmt           # Format Rust source files
make build         # Build production bundle for the current OS (.dmg/.app, .msi/.exe, .deb/.AppImage)
make install-mac   # Build macOS Release and install to /Applications/Pico.app
```

- **Custom Data Dir**: Override the default data directory (`~/Library/Application Support/com.qzj.pico/` on macOS) via `PICO_DATA_DIR`. On macOS, this selects the isolated runtime with simulated service and system proxy controls.
- **Updates** — Signed macOS releases support opt-in updates in **Settings → General**. Other builds offer manual downloads from [GitHub Releases](https://github.com/Decade-qiu/Pico/releases).
- **Releases** — Configure the protected release environment before pushing a stable version tag. The [release workflow](.github/workflows/release.yml) publishes the draft after validating all four targets. See [signing and recovery](docs/UPDATES.md).

## Documentation

- [Architecture Overview](docs/ARCHITECTURE.md)
- [macOS privileged core service and TUN](docs/TUN.md)
- [Data Model & Counting Semantics](docs/DATA_AND_COUNTING.md)
- [System Resources & Menu Bar (中文)](docs/SYSTEM_MONITOR_SUPPORT.md)
- [Agent & Developer Guide](AGENTS.md)
