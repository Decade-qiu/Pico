# Pico — Native macOS 14.4+ SwiftUI + Rust Core Workspace Makefile (Phase 0 + Phase 1)

SHELL := /bin/zsh
export PATH := $(HOME)/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$(PATH)
export MACOSX_DEPLOYMENT_TARGET := 14.4

HOST_ARCH := $(shell uname -m)
ifeq ($(HOST_ARCH),arm64)
  DEFAULT_TARGET := aarch64-apple-darwin
  DEFAULT_XCODE_ARCH := arm64
else
  DEFAULT_TARGET := x86_64-apple-darwin
  DEFAULT_XCODE_ARCH := x86_64
endif

TARGET ?= $(DEFAULT_TARGET)
ifeq ($(TARGET),aarch64-apple-darwin)
  XCODE_ARCH := arm64
else
  XCODE_ARCH := x86_64
endif

PICO_APP_CONFIG ?= Debug
DEV_DATA_DIR ?= $(CURDIR)/.pico-dev-data/swift

.PHONY: help fetch-core verify-assets fmt check check-core check-core-all \
        test test-tun-relay test-monitor-layout test-native test-ffi-sanitize \
        build-app dev-isolated dev-isolated-release dev dev-shared clean

help:
	@echo "Pico Native macOS 14.4+ Targets:"
	@echo "  make fetch-core [TARGET=...]   Fetch & verify pinned Mihomo + Geo assets"
	@echo "  make fmt                       Format Rust workspace (core/)"
	@echo "  make check                     Full gate: assets + Rust tests/clippy/fmt + dual-arch C probes + Swift 6 build + layout + tun-relay"
	@echo "  make build-app [TARGET=...]    Build, assemble, sign & verify dist/<TARGET>/Pico.app (supports PICO_APP_CONFIG=Debug|Release)"
	@echo "  make dev-isolated              Build & launch host-arch Pico.app against isolated $(DEV_DATA_DIR)"
	@echo "  make dev-isolated-release      Build & launch isolated Release Pico.app against .pico-dev-data/swift-release"
	@echo "  make test                      Run Rust core + FFI unit tests"
	@echo "  make test-native               Run bundle negative checks, PicoAppTests, real Mihomo loopback E2E, and --silent SIGTERM test"
	@echo "  make test-monitor-layout       Run Swift F07 menu bar offscreen rendering & hit-testing tests"
	@echo "  make test-tun-relay            Run unprivileged macOS TUN helper XPC packet relay test"
	@echo "  make test-ffi-sanitize         Run ASan (Swift/C FFI) + 8-thread concurrent race stress suite"
	@echo "  make clean                     Remove build artifacts (keeps .core-cache & .pico-dev-data)"

fetch-core:
	python3 scripts/fetch-mihomo.py $(TARGET)

verify-assets:
	python3 scripts/fetch-mihomo.py aarch64-apple-darwin --verify
	python3 scripts/fetch-mihomo.py x86_64-apple-darwin --verify
	python3 scripts/test-assets-negative.py

fmt:
	cargo fmt --manifest-path core/Cargo.toml

check-core:
	./scripts/check-core.sh $(TARGET)

check-core-all:
	./scripts/check-core.sh aarch64-apple-darwin
	./scripts/check-core.sh x86_64-apple-darwin

test:
	cargo test --manifest-path core/Cargo.toml

test-tun-relay:
	@mkdir -p core/target
	xcrun --sdk macosx clang -arch $(DEFAULT_XCODE_ARCH) -mmacosx-version-min=14.4 \
		-fobjc-arc -fblocks -Wall -Werror -O2 \
		-framework Foundation -framework SystemConfiguration -framework Security \
		tests/tun-relay.m -o core/target/tun-relay
	codesign --force --sign - --identifier com.qzj.pico.tun.test core/target/tun-relay
	./core/target/tun-relay

test-monitor-layout:
	@./scripts/check-core.sh $(DEFAULT_TARGET) >/dev/null
	xcodebuild \
		-project app/Pico.xcodeproj \
		-scheme Pico \
		-configuration Debug \
		-arch $(DEFAULT_XCODE_ARCH) \
		-derivedDataPath app/build/$(DEFAULT_TARGET) \
		PICO_RUST_TARGET="$(DEFAULT_TARGET)" \
		PICO_RUST_PROFILE="debug" \
		PICO_FFI_LIB_DIR="$(CURDIR)/core/target/$(DEFAULT_TARGET)/debug" \
		build-for-testing >/dev/null
	PICO_REPO_ROOT="$(CURDIR)" xcrun xctest \
		-XCTest WindowAndMenuBarTests/testF07MenuBarOffscreenRenderingAndHitTestingMatchesFixture \
		app/build/$(DEFAULT_TARGET)/Build/Products/Debug/PicoAppTests.xctest

build-app:
	./scripts/build-app.sh $(TARGET) $(PICO_APP_CONFIG)

test-native:
	PICO_APP_CONFIG="$(PICO_APP_CONFIG)" ./scripts/test-native.sh

test-ffi-sanitize:
	./scripts/test-ffi-sanitize.sh

check: verify-assets
	cargo fmt --manifest-path core/Cargo.toml --check
	cargo clippy --manifest-path core/Cargo.toml --all-targets -- -D warnings
	cargo test --manifest-path core/Cargo.toml
	./scripts/check-core.sh aarch64-apple-darwin
	./scripts/check-core.sh x86_64-apple-darwin
	xcodebuild \
		-project app/Pico.xcodeproj \
		-scheme Pico \
		-configuration Debug \
		-arch $(DEFAULT_XCODE_ARCH) \
		-derivedDataPath app/build/$(DEFAULT_TARGET) \
		PICO_RUST_TARGET="$(DEFAULT_TARGET)" \
		PICO_RUST_PROFILE="debug" \
		PICO_FFI_LIB_DIR="$(CURDIR)/core/target/$(DEFAULT_TARGET)/debug" \
		build-for-testing
	$(MAKE) test-monitor-layout
	$(MAKE) test-tun-relay

dev-isolated:
	./scripts/build-app.sh $(DEFAULT_TARGET) Debug
	@mkdir -p "$(DEV_DATA_DIR)"
	@echo "==> Launching isolated Pico.app ($(DEFAULT_TARGET)) with PICO_DATA_DIR=$(DEV_DATA_DIR)"
	PICO_DATA_DIR="$(DEV_DATA_DIR)" ./dist/$(DEFAULT_TARGET)/Pico.app/Contents/MacOS/Pico

dev-isolated-release:
	./scripts/build-app.sh $(DEFAULT_TARGET) Release
	@mkdir -p "$(CURDIR)/.pico-dev-data/swift-release"
	@echo "==> Launching isolated Release Pico.app ($(DEFAULT_TARGET)) with PICO_DATA_DIR=$(CURDIR)/.pico-dev-data/swift-release"
	PICO_DATA_DIR="$(CURDIR)/.pico-dev-data/swift-release" ./dist/$(DEFAULT_TARGET)/Pico.app/Contents/MacOS/Pico

dev: dev-isolated

dev-shared:
	@echo "ERROR: make dev-shared is disabled to protect production ~/Library/Application Support/com.qzj.pico." >&2
	@echo "Use 'make dev-isolated' instead." >&2
	@exit 1

clean:
	rm -rf core/target app/build dist
