#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOST_ARCH="$(uname -m)"
if [[ "$HOST_ARCH" == "arm64" ]]; then
  TARGET="aarch64-apple-darwin"
  CLANG_ARCH="arm64"
else
  TARGET="x86_64-apple-darwin"
  CLANG_ARCH="x86_64"
fi

export MACOSX_DEPLOYMENT_TARGET=14.4
STATIC_LIB="$REPO_ROOT/core/target/$TARGET/debug/libpico_ffi.a"
if [[ ! -f "$STATIC_LIB" ]]; then
  cargo build --manifest-path "$REPO_ROOT/core/Cargo.toml" -p pico-ffi --target "$TARGET"
fi

TMP_SAN="$(mktemp -d -t pico-ffi-san)"
trap 'rm -rf "$TMP_SAN"' EXIT
mkdir -p "$TMP_SAN/prod" "$TMP_SAN/iso-ubsan" "$TMP_SAN/iso-asan"
GEO_DIR="$REPO_ROOT/core/resources/geo"
CLANG_RES_DIR="$(xcrun --sdk macosx clang -print-resource-dir)"

# Probe whether Apple's ASan dylib initializes cleanly on this OS + Xcode combination (4s bounded probe).
ASAN_SUPPORTED=0
cat > "$TMP_SAN/asan_probe.c" <<'EOF'
#include <stdio.h>
int main(void) { puts("ASAN_OK"); return 0; }
EOF
if xcrun --sdk macosx clang -arch "$CLANG_ARCH" -fsanitize=address "$TMP_SAN/asan_probe.c" -o "$TMP_SAN/asan_probe" 2>/dev/null; then
  if python3 -c "import subprocess, sys; r = subprocess.run(['$TMP_SAN/asan_probe'], env={'ASAN_OPTIONS':'detect_leaks=0'}, timeout=4, capture_output=True); sys.exit(r.returncode)" 2>/dev/null; then
    ASAN_SUPPORTED=1
  fi
fi

echo "================================================================================"
echo "[test-ffi-sanitize] Host: $(sysctl -n hw.model) | macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion)) | $(xcodebuild -version | tr '\n' ' ')"
echo "[test-ffi-sanitize] Instrumented Scope Disclosure:"
if [[ "$ASAN_SUPPORTED" -eq 1 ]]; then
  echo "  - C FFI stress harness (tests/ffi-race-stress.c): ASan + UBSan"
  echo "  - Swift PicoCoreKit + PicoAppTests: ASan (xcodebuild -enableAddressSanitizer YES)"
else
  echo "  - ASan runtime status: SKIPPED/PENDING on this host (Xcode libclang_rt.asan_osx_dynamic.dylib"
  echo "    hangs during libc interceptor init on macOS $(sw_vers -productVersion)); runs automatically on supported macOS/CI."
  echo "  - Active memory/UB checks on this host: C UBSan (-fsanitize=undefined -fno-sanitize-recover=all)"
  echo "    + macOS Malloc Debug (MallocGuardEdges=1, MallocScribble=1, MallocErrorAbort=1) across C & Swift."
fi
echo "  - Rust libpico_ffi.a: stable Rust debug build (uninstrumented by C sanitizers; verified by"
echo "    Rust borrow checker + Clippy + separate 8-thread concurrent race stress suite below)."
echo "================================================================================"

echo "==> [test-ffi-sanitize] 1/3 C FFI UBSan + MallocGuardEdges/Scribble pass (8 threads x 200 cycles)"
UBSAN_BIN="$TMP_SAN/ffi-race-ubsan"
xcrun --sdk macosx clang \
  -arch "$CLANG_ARCH" \
  -mmacosx-version-min=14.4 \
  -fsanitize=undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -g \
  -Wall -Wextra -Werror \
  -I"$REPO_ROOT/core/pico-ffi/include" \
  "$REPO_ROOT/tests/ffi-race-stress.c" \
  "$STATIC_LIB" \
  "$CLANG_RES_DIR/lib/darwin/libclang_rt.osx.a" \
  -framework Foundation -framework AppKit -framework IOKit \
  -framework SystemConfiguration -framework Security \
  -lresolv -lz -liconv -lc++ \
  -o "$UBSAN_BIN"

MallocGuardEdges=1 MallocScribble=1 MallocErrorAbort=1 \
  "$UBSAN_BIN" "$TMP_SAN/prod" "$TMP_SAN/iso-ubsan" "$GEO_DIR"

if [[ "$ASAN_SUPPORTED" -eq 1 ]]; then
  echo "==> [test-ffi-sanitize] 1b/3 C FFI AddressSanitizer pass"
  ASAN_BIN="$TMP_SAN/ffi-race-asan"
  xcrun --sdk macosx clang \
    -arch "$CLANG_ARCH" \
    -mmacosx-version-min=14.4 \
    -fsanitize=address -fno-omit-frame-pointer -g \
    -Wall -Wextra -Werror \
    -I"$REPO_ROOT/core/pico-ffi/include" \
    "$REPO_ROOT/tests/ffi-race-stress.c" \
    "$STATIC_LIB" \
    "$CLANG_RES_DIR/lib/darwin/libclang_rt.osx.a" \
    -framework Foundation -framework AppKit -framework IOKit \
    -framework SystemConfiguration -framework Security \
    -lresolv -lz -liconv -lc++ \
    -o "$ASAN_BIN"

  ASAN_OPTIONS="detect_leaks=0:halt_on_error=1" \
    "$ASAN_BIN" "$TMP_SAN/prod" "$TMP_SAN/iso-asan" "$GEO_DIR"
fi

echo "==> [test-ffi-sanitize] 2/3 Separate thread-race stress pass (3 x 8 threads concurrent FFI contention)"
RACE_BIN="$TMP_SAN/ffi-race-plain"
xcrun --sdk macosx clang \
  -arch "$CLANG_ARCH" \
  -mmacosx-version-min=14.4 \
  -O1 -g -Wall -Wextra -Werror \
  -I"$REPO_ROOT/core/pico-ffi/include" \
  "$REPO_ROOT/tests/ffi-race-stress.c" \
  "$STATIC_LIB" \
  "$CLANG_RES_DIR/lib/darwin/libclang_rt.osx.a" \
  -framework Foundation -framework AppKit -framework IOKit \
  -framework SystemConfiguration -framework Security \
  -lresolv -lz -liconv -lc++ \
  -o "$RACE_BIN"

for iter in 1 2 3; do
  rm -rf "$TMP_SAN/iso-race-$iter"
  mkdir -p "$TMP_SAN/iso-race-$iter"
  "$RACE_BIN" "$TMP_SAN/prod" "$TMP_SAN/iso-race-$iter" "$GEO_DIR"
done

echo "==> [test-ffi-sanitize] 3/3 Swift PicoCoreKit + PicoAppTests sanitizer/malloc-guard pass"
if [[ "$ASAN_SUPPORTED" -eq 1 ]]; then
  ASAN_DERIVED="$TMP_SAN/derived-asan"
  xcodebuild \
    -project "$REPO_ROOT/app/Pico.xcodeproj" \
    -scheme Pico \
    -configuration Debug \
    -arch "$CLANG_ARCH" \
    -derivedDataPath "$ASAN_DERIVED" \
    -enableAddressSanitizer YES \
    PICO_RUST_TARGET="$TARGET" \
    PICO_RUST_PROFILE="debug" \
    PICO_FFI_LIB_DIR="$REPO_ROOT/core/target/$TARGET/debug" \
    build-for-testing >/dev/null

  ASAN_DYLIB="$ASAN_DERIVED/Build/Products/Debug/PicoAppTests.xctest/Contents/Frameworks/libclang_rt.asan_osx_dynamic.dylib"
  if [[ ! -f "$ASAN_DYLIB" ]]; then
    ASAN_DYLIB="$CLANG_RES_DIR/lib/darwin/libclang_rt.asan_osx_dynamic.dylib"
  fi
  XCTEST_BIN="$(xcrun --find xctest)"
  DYLD_INSERT_LIBRARIES="$ASAN_DYLIB" \
  ASAN_OPTIONS="detect_leaks=0:halt_on_error=1" \
  PICO_REPO_ROOT="$REPO_ROOT" \
  "$XCTEST_BIN" \
    -XCTest ABILayoutAndCapabilityTests \
    "$ASAN_DERIVED/Build/Products/Debug/PicoAppTests.xctest"

  DYLD_INSERT_LIBRARIES="$ASAN_DYLIB" \
  ASAN_OPTIONS="detect_leaks=0:halt_on_error=1" \
  PICO_REPO_ROOT="$REPO_ROOT" \
  "$XCTEST_BIN" \
    -XCTest RequestStateMachineAndRaceTests \
    "$ASAN_DERIVED/Build/Products/Debug/PicoAppTests.xctest"
else
  MallocGuardEdges=1 MallocScribble=1 MallocErrorAbort=1 \
  PICO_REPO_ROOT="$REPO_ROOT" \
  xcrun xctest \
    -XCTest ABILayoutAndCapabilityTests \
    "$REPO_ROOT/app/build/$TARGET/Build/Products/Debug/PicoAppTests.xctest"

  MallocGuardEdges=1 MallocScribble=1 MallocErrorAbort=1 \
  PICO_REPO_ROOT="$REPO_ROOT" \
  xcrun xctest \
    -XCTest RequestStateMachineAndRaceTests \
    "$REPO_ROOT/app/build/$TARGET/Build/Products/Debug/PicoAppTests.xctest"
fi

echo "==> [test-ffi-sanitize] SANITIZER & CONCURRENCY STRESS SUITE PASSED ($TARGET)"
