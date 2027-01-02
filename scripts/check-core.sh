#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="${1:-}"
PROFILE="${PICO_CARGO_PROFILE:-debug}"

if [[ -z "$TARGET" ]]; then
  HOST_ARCH="$(uname -m)"
  if [[ "$HOST_ARCH" == "arm64" ]]; then
    TARGET="aarch64-apple-darwin"
  elif [[ "$HOST_ARCH" == "x86_64" ]]; then
    TARGET="x86_64-apple-darwin"
  else
    echo "error: unsupported macOS host architecture: $HOST_ARCH" >&2
    exit 1
  fi
fi

case "$TARGET" in
  aarch64-apple-darwin)
    CLANG_ARCH="arm64"
    ;;
  x86_64-apple-darwin)
    CLANG_ARCH="x86_64"
    ;;
  *)
    echo "error: unsupported TARGET '$TARGET' (allowed: aarch64-apple-darwin, x86_64-apple-darwin)" >&2
    exit 1
    ;;
esac

export MACOSX_DEPLOYMENT_TARGET=14.4
export SDKROOT="${SDKROOT:-$(xcrun --sdk macosx --show-sdk-path)}"

echo "==> [check-core] Verifying pinned assets for $TARGET ($CLANG_ARCH)"
python3 "$REPO_ROOT/scripts/fetch-mihomo.py" "$TARGET" --verify

CARGO_FLAGS=(--manifest-path "$REPO_ROOT/core/Cargo.toml" -p pico-ffi --target "$TARGET")
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi

echo "==> [check-core] Building libpico_ffi.a for $TARGET ($PROFILE)"
cargo build "${CARGO_FLAGS[@]}"

STATIC_LIB="$REPO_ROOT/core/target/$TARGET/$PROFILE/libpico_ffi.a"
if [[ ! -f "$STATIC_LIB" ]]; then
  echo "error: expected static library missing: $STATIC_LIB" >&2
  exit 1
fi

ARCH_INFO="$(lipo -info "$STATIC_LIB")"
echo "==> [check-core] Static library arch: $ARCH_INFO"
if [[ "$ARCH_INFO" != *"$CLANG_ARCH"* ]]; then
  echo "error: static library arch mismatch: $ARCH_INFO" >&2
  exit 1
fi

# Verify embedded pico-tun helper for this target architecture
HELPER_BIN="$(find "$REPO_ROOT/core/target/$TARGET/$PROFILE/build" -name "pico-tun" -type f | head -n 1)"
if [[ -z "$HELPER_BIN" ]]; then
  echo "error: pico-tun helper missing for $TARGET" >&2
  exit 1
fi
HELPER_INFO="$(file "$HELPER_BIN")"
echo "==> [check-core] Embedded helper: $HELPER_INFO"
if [[ "$CLANG_ARCH" == "arm64" && "$HELPER_INFO" != *"arm64"* ]] || \
   [[ "$CLANG_ARCH" == "x86_64" && "$HELPER_INFO" != *"x86_64"* ]]; then
  echo "error: pico-tun architecture mismatch: $HELPER_INFO" >&2
  exit 1
fi
codesign --verify --strict "$HELPER_BIN"

PROBE_OUT="$REPO_ROOT/core/target/$TARGET/$PROFILE/ffi-probe"
CLANG_RES_DIR="$(xcrun --sdk macosx clang -print-resource-dir)"

echo "==> [check-core] Compiling and linking C link probe for $CLANG_ARCH"
xcrun --sdk macosx clang \
  -arch "$CLANG_ARCH" \
  -mmacosx-version-min=14.4 \
  -Wall -Wextra -Werror \
  -I"$REPO_ROOT/core/pico-ffi/include" \
  "$REPO_ROOT/tests/ffi-probe.c" \
  "$STATIC_LIB" \
  "$CLANG_RES_DIR/lib/darwin/libclang_rt.osx.a" \
  -framework Foundation \
  -framework AppKit \
  -framework IOKit \
  -framework SystemConfiguration \
  -framework Security \
  -lresolv -lz -liconv -lc++ \
  -o "$PROBE_OUT"

PROBE_INFO="$(file "$PROBE_OUT")"
echo "==> [check-core] Linked C probe: $PROBE_INFO"
if [[ "$CLANG_ARCH" == "arm64" && "$PROBE_INFO" != *"arm64"* ]] || \
   [[ "$CLANG_ARCH" == "x86_64" && "$PROBE_INFO" != *"x86_64"* ]]; then
  echo "error: C probe architecture mismatch: $PROBE_INFO" >&2
  exit 1
fi

HOST_ARCH="$(uname -m)"
if [[ "$HOST_ARCH" == "$CLANG_ARCH" ]]; then
  echo "==> [check-core] Executing native C probe ($CLANG_ARCH)"
  "$PROBE_OUT"
else
  echo "==> [check-core] Cross-architecture link verified for $CLANG_ARCH (host is $HOST_ARCH; native execution pending Intel Mac)"
fi
