SHELL := /bin/zsh
export PATH := $(HOME)/Library/pnpm/bin:$(HOME)/.cargo/bin:/opt/homebrew/bin:$(PATH)

PNPM  := $(shell command -v pnpm 2>/dev/null || echo "$(HOME)/Library/pnpm/bin/pnpm")
CARGO := $(shell command -v cargo 2>/dev/null || echo "$(HOME)/.cargo/bin/cargo")
NODE  := $(shell command -v node 2>/dev/null || echo "/opt/homebrew/bin/node")

.PHONY: help dev dev-isolated dev-shared check lint test fmt build install-mac clean

help: ## Show available Pico development & build commands
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-15s\033[0m %s\n", $$1, $$2}'

dev-isolated: ## Start dev mode with isolated DB (safe while production Pico.app is running)
	PICO_DATA_DIR="$(CURDIR)/.pico-dev-data" $(PNPM) tauri dev

dev: dev-isolated ## Safe default alias for dev-isolated

dev-shared: ## Start dev mode using default production DB (ONLY run when Pico.app is quit)
	$(PNPM) tauri dev

check: ## Run all frontend & Rust quality gates (typecheck, build, fmt, clippy, test)
	$(PNPM) build
	$(NODE) --test tests/overview.test.mjs
	$(CARGO) fmt --manifest-path src-tauri/Cargo.toml -- --check
	$(CARGO) clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
	$(CARGO) test --manifest-path src-tauri/Cargo.toml

lint: check ## Alias for check

test: ## Run frontend Node and Rust unit tests
	$(NODE) --test tests/overview.test.mjs
	$(CARGO) test --manifest-path src-tauri/Cargo.toml

fmt: ## Auto-format Rust source files
	$(CARGO) fmt --manifest-path src-tauri/Cargo.toml

build: ## Build production installer bundle for the current OS (.dmg/.app, .msi/.exe, or .deb/.AppImage)
	$(PNPM) tauri build

install-mac: build ## Build macOS Release bundle and install to /Applications/Pico.app
	rm -rf /Applications/Pico.app
	cp -R src-tauri/target/release/bundle/macos/Pico.app /Applications/Pico.app
	@echo "Installed /Applications/Pico.app"

clean: ## Remove frontend dist, Rust target, and isolated dev data
	rm -rf dist src-tauri/target .pico-dev-data
