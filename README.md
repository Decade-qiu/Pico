<div align="center">

<img src="app/PicoApp/Resources/Assets/128x128@2x.png" width="112" height="112" alt="Pico Logo" />

# Pico

**See what connects. See where it goes. See why.**

[![Platform](https://img.shields.io/badge/platform-macOS%2014.4%2B%20(arm64%20%7C%20x86__64)-000000?logo=apple&logoColor=white)](#build--run)
[![Swift](https://img.shields.io/badge/Swift-6%20SwiftUI%20%2B%20AppKit-F05138?logo=swift&logoColor=white)](#build--run)
[![Rust](https://img.shields.io/badge/Rust-in--process%20core-F74C00?logo=rust&logoColor=white)](#build--run)

[Why Pico](#why-pico) · [Supported Clients](#supported-clients) · [Build & Run](#build--run) · [Documentation](#documentation)

</div>

---

## What is Pico?

Pico is a local-first native macOS (14.4+) companion for **Mihomo / Clash** traffic analytics, built with **SwiftUI + AppKit** linking the headless **Rust** engine (`libpico_ffi.a`) in-process. It can run the bundled Mihomo core or connect to an existing controller, recording traffic in tiered local SQLite storage with an independent native menu bar controller.

> **Refactor status (M0 + M1 complete)**: The headless Rust core (`core/`), C ABI v1 + typed `PicoCoreClient` Swift 6 bridge, native `Pico.app` shell, menu bar renderer, graceful shutdown/veto coordinator, and dual-arch macOS bundles (`arm64` and `x86_64`) are complete and verified. The full 8-page business UI lands in Phases M2–M4.

## Why Pico

- **Native macOS 14.4+ shell**: Pure SwiftUI + AppKit window lifecycle and `NSStatusItem` menu bar renderer (1×/2× Retina, narrow-screen compaction, zero WebView runtime overhead).
- **Single headless Rust core**: 76 statically-bound core services, 3 bounded push streams, pull+ACK logs, SQLite WAL storage, isolated JS profile script worker (`--pico-script-worker`), System Proxy Guard + recovery journal, and macOS session TUN helper.
- **Strict development isolation**: Debug, test, and `PICO_DATA_DIR` runs automatically enforce simulated System Proxy, simulated TUN, and simulated Login Item (`REAL_OS_WRITE_COUNT == 0`).

## Supported Clients

| Category | Supported Clients / Requirements |
|---|---|
| **Built-in** | Bundled Mihomo (`Contents/MacOS/pico-mihomo`), private control Unix socket, loopback Mixed port |
| **External discovery** | Clash Party, FlClash, Stash, Mihomo CLI, Clash CLI |
| **External requirements** | HTTP `external-controller` enabled (`find-process-mode: always` recommended for complete app attribution) |

See [docs/DATA_AND_COUNTING.md](docs/DATA_AND_COUNTING.md) for capture boundaries and counting semantics.

## Build & Run

### Requirements

- **macOS 14.4+** with **Xcode** (Swift 6)
- **Rust stable** (`rustfmt`, `clippy`, targets `aarch64-apple-darwin` and `x86_64-apple-darwin`)
- **Python 3** (standard library only, used for pinned Mihomo & Geo verification and bundle checks)

### Commands

The first build or check verifies the pinned [Mihomo and Geo assets](core/core-assets.json). See [third-party notices](THIRD_PARTY_NOTICES.md) for sources and licenses.

```bash
make fetch-core                             # Preload and verify target Mihomo binary and offline Geo resources
make dev-isolated                           # Build and launch isolated native Pico.app (safe alongside production Pico.app)
make check                                  # Full gate: assets, rustfmt, clippy, Rust tests, dual-arch C probes, Swift 6 build, F07 layout, TUN relay
make build-app TARGET=aarch64-apple-darwin  # Assemble, sign & verify dist/aarch64-apple-darwin/Pico.app
make build-app TARGET=x86_64-apple-darwin   # Assemble, sign & verify dist/x86_64-apple-darwin/Pico.app
make test-native                            # Negative bundle checks, PicoAppTests, real Mihomo loopback E2E, --silent SIGTERM test
make test-ffi-sanitize                      # FFI sanitizer + 8-thread concurrent stress suite
make fmt                                    # Format Rust source files
```

- **Custom Data Dir**: Override the default production data directory (`~/Library/Application Support/com.qzj.pico/`) via `PICO_DATA_DIR`.

## Documentation

- [Architecture Overview](docs/ARCHITECTURE.md)
- [Data Model & Counting Semantics](docs/DATA_AND_COUNTING.md)
- [System Resources & Menu Bar (中文)](docs/SYSTEM_MONITOR_SUPPORT.md)
- [Agent & Developer Guide](AGENTS.md)
