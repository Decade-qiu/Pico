SHELL := /bin/zsh
export PATH := $(HOME)/Library/pnpm/bin:$(HOME)/.cargo/bin:/opt/homebrew/bin:$(PATH)

# Keep native helper compilation and linking on the selected Xcode toolchain.
ifeq ($(shell uname -s),Darwin)
export MACOSX_DEPLOYMENT_TARGET := 14.4
export SDKROOT ?= $(shell xcrun --sdk macosx --show-sdk-path)
endif

PNPM  := $(shell command -v pnpm 2>/dev/null || echo "$(HOME)/Library/pnpm/bin/pnpm")
CARGO := $(shell command -v cargo 2>/dev/null || echo "$(HOME)/.cargo/bin/cargo")
NODE  := $(shell command -v node 2>/dev/null || echo "/opt/homebrew/bin/node")

.PHONY: help dev dev-isolated dev-shared check lint test fmt build install-mac clean

help: ## Show available Pico development & build commands
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-15s\033[0m %s\n", $$1, $$2}'

PICO_DEV_DIR ?= $(CURDIR)/.pico-dev-data
.PHONY: fetch-core
fetch-core: ## Prepare the pinned Mihomo and Geo files (optional TARGET=Rust triple)
	$(NODE) scripts/fetch-mihomo.mjs $(TARGET)

dev-isolated: fetch-core ## Start dev mode with isolated DB (safe while production Pico.app is running)
	PICO_DATA_DIR="$(PICO_DEV_DIR)" $(PNPM) tauri dev

dev: dev-isolated ## Safe default alias for dev-isolated

dev-shared: ## Shared debug runs are disabled for managed core isolation
	@echo "Use make dev-isolated" && exit 1

check: fetch-core $(if $(filter Darwin,$(shell uname -s)),test-core-service) ## Run all frontend & Rust quality gates (typecheck, build, fmt, clippy, test)
	$(PNPM) build
	$(NODE) --test tests/overview.test.mjs tests/release.test.mjs
	$(CARGO) fmt --manifest-path src-tauri/Cargo.toml -- --check
	$(CARGO) clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
	$(CARGO) test --manifest-path src-tauri/Cargo.toml

lint: check ## Alias for check

test: fetch-core ## Run frontend Node and Rust unit tests
	$(NODE) --test tests/overview.test.mjs tests/release.test.mjs
	$(CARGO) test --manifest-path src-tauri/Cargo.toml

fmt: ## Auto-format Rust source files
	$(CARGO) fmt --manifest-path src-tauri/Cargo.toml

build: fetch-core ## Build production installer bundle for the current OS (.dmg/.app, .msi/.exe, or .deb/.AppImage)
	$(PNPM) tauri build $(if $(TARGET),--target $(TARGET)) $(if $(RELEASE_CONFIG),--config "$(RELEASE_CONFIG)")

install-mac: build ## Build macOS Release bundle and install to /Applications/Pico.app
	rm -rf /Applications/Pico.app
	cp -R src-tauri/target/release/bundle/macos/Pico.app /Applications/Pico.app
	@echo "Installed /Applications/Pico.app"

clean: ## Remove frontend dist, Rust target, and isolated dev data
	rm -rf dist src-tauri/target .pico-dev-data

.PHONY: test-monitor test-monitor-layout
ifeq ($(shell uname -s),Darwin)
test-monitor: test-monitor-layout ## Run the opt-in read-only macOS hardware and layout tests
	$(CARGO) test --manifest-path src-tauri/Cargo.toml --lib system_monitor::tests::native_sources -- --ignored --nocapture

test-monitor-layout: ## Check the macOS menu bar layout and click regions offscreen
	@mkdir -p src-tauri/target
	xcrun --sdk macosx clang -fobjc-arc -fblocks -framework AppKit -mmacosx-version-min=14.4 tests/monitor-layout.m -o src-tauri/target/monitor-layout
	src-tauri/target/monitor-layout
endif

.PHONY: test-core-service
ifeq ($(shell uname -s),Darwin)
test-core-service: fetch-core ## Exercise core service ownership and route checks without installing a service or changing routes
	@mkdir -p src-tauri/target
	xcrun --sdk macosx clang -fobjc-arc -fblocks -Wall -Werror -framework Foundation -framework SystemConfiguration -framework Security -mmacosx-version-min=14.4 tests/core-service.m -o src-tauri/target/core-service
	codesign --force --sign - --options runtime src-tauri/target/core-service
	cp "src-tauri/binaries/pico-mihomo-$(if $(filter arm64,$(shell uname -m)),aarch64,x86_64)-apple-darwin" src-tauri/target/core-service-mihomo
	codesign --force --sign - --options runtime src-tauri/target/core-service-mihomo
	src-tauri/target/core-service "$(CURDIR)/src-tauri/target/core-service-mihomo"
endif

.PHONY: test-updater
ifeq ($(shell uname -s),Darwin)
test-updater: ## Verify the signed macOS update in a temp dir (TAURI_UPDATER_PUBLIC_KEY required)
	PICO_TEST_ARCHIVE="$(CURDIR)/src-tauri/target/$(if $(TARGET),$(TARGET)/)release/bundle/macos/Pico.app.tar.gz" $(CARGO) test --manifest-path src-tauri/Cargo.toml --lib $(if $(TARGET),--target $(TARGET)) updater::macos::tests::signed_bundle_roundtrip -- --ignored
endif
