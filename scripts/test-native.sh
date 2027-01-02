#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOST_ARCH="$(uname -m)"
if [[ "$HOST_ARCH" == "arm64" ]]; then
  TARGET="aarch64-apple-darwin"
  XCODE_ARCH="arm64"
elif [[ "$HOST_ARCH" == "x86_64" ]]; then
  TARGET="x86_64-apple-darwin"
  XCODE_ARCH="x86_64"
else
  echo "error: unsupported host arch $HOST_ARCH" >&2
  exit 1
fi

CONFIG="${PICO_APP_CONFIG:-Debug}"
RUST_PROFILE="$(echo "$CONFIG" | tr '[:upper:]' '[:lower:]')"
APP_BUNDLE="$REPO_ROOT/dist/$TARGET/Pico.app"
APP_EXE="$APP_BUNDLE/Contents/MacOS/Pico"
DERIVED_DIR="$REPO_ROOT/app/build/$TARGET"
HELPER_BUILD_DIR="$REPO_ROOT/core/target/$TARGET/$RUST_PROFILE/build"

echo "==> [test-native] Building fresh Pico.app ($TARGET / $CONFIG) before running verification"
"$REPO_ROOT/scripts/build-app.sh" "$TARGET" "$CONFIG"

# Ensure debug libpico_ffi.a exists for Debug PicoAppTests + native-e2e even when CONFIG=Release
if [[ "$RUST_PROFILE" != "debug" ]]; then
  echo "==> [test-native] Building debug libpico_ffi.a ($TARGET) for PicoAppTests"
  cargo build --manifest-path "$REPO_ROOT/core/Cargo.toml" -p pico-ffi --target "$TARGET"
fi

echo "==> [test-native] Host: $(sysctl -n hw.model) | macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion)) | Arch: $HOST_ARCH ($TARGET)"

echo "==> [test-native] 1/4 Bundle integrity + negative bundle tests"
python3 "$REPO_ROOT/scripts/verify-bundle.py" \
  --app "$APP_BUNDLE" \
  --target "$TARGET" \
  --helper-build-dir "$HELPER_BUILD_DIR" \
  --run-negative

echo "==> [test-native] 2/4 Building & running Swift XCTest suite (PicoAppTests)"
xcodebuild \
  -project "$REPO_ROOT/app/Pico.xcodeproj" \
  -scheme Pico \
  -configuration Debug \
  -arch "$XCODE_ARCH" \
  -derivedDataPath "$DERIVED_DIR" \
  PICO_RUST_TARGET="$TARGET" \
  PICO_RUST_PROFILE="debug" \
  PICO_FFI_LIB_DIR="$REPO_ROOT/core/target/$TARGET/debug" \
  build-for-testing

PICO_REPO_ROOT="$REPO_ROOT" \
PICO_APP_EXECUTABLE="$APP_EXE" \
xcrun xctest "$DERIVED_DIR/Build/Products/Debug/PicoAppTests.xctest"

echo "==> [test-native] 3/4 Compiling & running real Mihomo + loopback traffic + SQLite closed-loop E2E"
TMP_E2E="$(mktemp -d -t pico-native-e2e)"
trap 'rm -rf "$TMP_E2E"' EXIT
TEST_APP="$TMP_E2E/Pico.app"
cp -R "$APP_BUNDLE" "$TEST_APP"
E2E_BIN="$TEST_APP/Contents/MacOS/pico-native-e2e"
PRODUCTS_DBG="$DERIVED_DIR/Build/Products/Debug"
SDK_PATH="$(xcrun --sdk macosx --show-sdk-path)"

xcrun swiftc \
  -parse-as-library \
  -swift-version 6 \
  -target "${XCODE_ARCH}-apple-macos14.4" \
  -sdk "$SDK_PATH" \
  -I "$PRODUCTS_DBG" \
  -I "$REPO_ROOT/app/PicoApp/Bridge/CPicoFFI" \
  -I "$REPO_ROOT/core/pico-ffi/include" \
  -L "$PRODUCTS_DBG" \
  -L "$REPO_ROOT/core/target/$TARGET/debug" \
  "$REPO_ROOT/tests/native-e2e.swift" \
  -lPicoCoreKit \
  -lpico_ffi \
  -framework Foundation -framework AppKit -framework SwiftUI -framework Network \
  -framework ServiceManagement -framework IOKit -framework SystemConfiguration \
  -framework Security -framework UniformTypeIdentifiers \
  -lresolv -lz -liconv -lc++ \
  -o "$E2E_BIN"

codesign --force --sign - --timestamp=none "$E2E_BIN"
mkdir -p "$TMP_E2E/data-root"
PICO_HEADLESS_TEST=1 PICO_DATA_DIR="$TMP_E2E/data-root" "$E2E_BIN"

echo "==> [test-native] 4/4 Real Pico.app --silent process: instance_busy quiet exit, RSS sample & SIGTERM shutdown"
SILENT_DATA="$TMP_E2E/silent-root"
mkdir -p "$SILENT_DATA"
PICO_DATA_DIR="$SILENT_DATA" "$APP_EXE" --silent &
FIRST_PID=$!
sleep 2

if ! kill -0 "$FIRST_PID" 2>/dev/null; then
  echo "error: first Pico --silent process exited prematurely" >&2
  exit 1
fi

# Capture honest idle background RSS & CPU sample for M1 minimal shell
RSS_KB="$(ps -o rss= -p "$FIRST_PID" | tr -d ' ')"
CPU_PCT="$(ps -o %cpu= -p "$FIRST_PID" | tr -d ' ')"
RSS_MB="$(python3 -c "print(f'{int(${RSS_KB:-0})/1024:.2f}')")"
echo "==> [test-native]    M1 minimal silent shell sample (NOT final M2-M4 UI): RSS=${RSS_MB} MB, CPU=${CPU_PCT}%"

# Second concurrent launch on same isolated root MUST exit quietly (0) on instance_busy within 10s
set +e
python3 -c '
import os, subprocess, sys
env = os.environ.copy()
env["PICO_DATA_DIR"] = sys.argv[1]
r = subprocess.run([sys.argv[2], "--silent"], env=env, timeout=10)
sys.exit(r.returncode)
' "$SILENT_DATA" "$APP_EXE"
SECOND_RC=$?
set -e
if [[ "$SECOND_RC" -ne 0 ]]; then
  echo "error: expected second concurrent Pico --silent to exit quietly (0), got $SECOND_RC" >&2
  kill -TERM "$FIRST_PID" 2>/dev/null || true
  exit 1
fi
echo "==> [test-native]    Concurrent second Pico --silent exited quietly with status 0 (instance_busy)"

# Send SIGTERM to first process -> must cleanly exit and release lock within 8s
kill -TERM "$FIRST_PID"
for _ in $(seq 1 40); do
  if ! kill -0 "$FIRST_PID" 2>/dev/null; then
    break
  fi
  sleep 0.2
done
if kill -0 "$FIRST_PID" 2>/dev/null; then
  echo "error: Pico --silent did not exit after SIGTERM" >&2
  kill -KILL "$FIRST_PID" 2>/dev/null || true
  exit 1
fi
wait "$FIRST_PID" || true
echo "==> [test-native]    First Pico --silent exited cleanly on SIGTERM"

echo "==> [test-native] ALL NATIVE ACCEPTANCE GATES PASSED ($TARGET)"
