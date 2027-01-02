#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="${1:-}"
CONFIG="${2:-${PICO_APP_CONFIG:-Debug}}"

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
    XCODE_ARCH="arm64"
    ;;
  x86_64-apple-darwin)
    XCODE_ARCH="x86_64"
    ;;
  *)
    echo "error: unsupported TARGET '$TARGET' (allowed: aarch64-apple-darwin, x86_64-apple-darwin)" >&2
    exit 1
    ;;
esac

case "$CONFIG" in
  Debug|debug)
    XCODE_CFG="Debug"
    RUST_PROFILE="debug"
    CARGO_RELEASE_FLAG=()
    EXPECTED_BUNDLE_ID="com.qzj.pico.dev"
    ;;
  Release|release)
    XCODE_CFG="Release"
    RUST_PROFILE="release"
    CARGO_RELEASE_FLAG=(--release)
    EXPECTED_BUNDLE_ID="com.qzj.pico"
    ;;
  *)
    echo "error: unsupported CONFIG '$CONFIG' (allowed: Debug, Release)" >&2
    exit 1
    ;;
esac

export MACOSX_DEPLOYMENT_TARGET=14.4

echo "==> [build-app] Verifying pinned assets for $TARGET ($XCODE_ARCH)"
python3 "$REPO_ROOT/scripts/fetch-mihomo.py" "$TARGET" --verify

echo "==> [build-app] Building libpico_ffi.a ($TARGET / $RUST_PROFILE)"
if [[ "$RUST_PROFILE" == "release" ]]; then
  cargo build \
    --manifest-path "$REPO_ROOT/core/Cargo.toml" \
    -p pico-ffi \
    --target "$TARGET" \
    --release
else
  cargo build \
    --manifest-path "$REPO_ROOT/core/Cargo.toml" \
    -p pico-ffi \
    --target "$TARGET"
fi

STATIC_LIB="$REPO_ROOT/core/target/$TARGET/$RUST_PROFILE/libpico_ffi.a"
HELPER_BUILD_DIR="$REPO_ROOT/core/target/$TARGET/$RUST_PROFILE/build"
if [[ ! -f "$STATIC_LIB" || ! -d "$HELPER_BUILD_DIR" ]]; then
  echo "error: Rust build artifacts missing for $TARGET ($RUST_PROFILE)" >&2
  exit 1
fi

DERIVED_DIR="$REPO_ROOT/app/build/$TARGET"
echo "==> [build-app] Building Pico.app via xcodebuild ($XCODE_CFG / $XCODE_ARCH)"
xcodebuild \
  -project "$REPO_ROOT/app/Pico.xcodeproj" \
  -scheme Pico \
  -configuration "$XCODE_CFG" \
  -arch "$XCODE_ARCH" \
  -derivedDataPath "$DERIVED_DIR" \
  ONLY_ACTIVE_ARCH=NO \
  PICO_RUST_TARGET="$TARGET" \
  PICO_RUST_PROFILE="$RUST_PROFILE" \
  PICO_FFI_LIB_DIR="$REPO_ROOT/core/target/$TARGET/$RUST_PROFILE" \
  build

BUILT_APP="$DERIVED_DIR/Build/Products/$XCODE_CFG/Pico.app"
OUT_DIR="$REPO_ROOT/dist/$TARGET"
OUT_APP="$OUT_DIR/Pico.app"
mkdir -p "$OUT_DIR"
rm -rf "$OUT_APP"
cp -R "$BUILT_APP" "$OUT_APP"

echo "==> [build-app] Assembling bundle resources into $OUT_APP"
# 1. Sibling Mihomo binary (NOT symlink, exact pinned target binary)
MIHOMO_SRC="$REPO_ROOT/core/binaries/pico-mihomo-$TARGET"
MIHOMO_DST="$OUT_APP/Contents/MacOS/pico-mihomo"
cp "$MIHOMO_SRC" "$MIHOMO_DST"
chmod 0755 "$MIHOMO_DST"

# 2. Single-layer Geo directory under Contents/Resources/geo/
GEO_DST="$OUT_APP/Contents/Resources/geo"
rm -rf "$GEO_DST"
mkdir -p "$GEO_DST"
for f in Country.mmdb ASN.mmdb geoip.dat geosite.dat; do
  cp "$REPO_ROOT/core/resources/geo/$f" "$GEO_DST/$f"
  chmod 0644 "$GEO_DST/$f"
done

# 3. LaunchAgent plist for SMAppService.agent(plistName:)
LAUNCH_DST="$OUT_APP/Contents/Library/LaunchAgents"
mkdir -p "$LAUNCH_DST"
cp "$REPO_ROOT/app/PicoApp/Resources/LaunchAgents/com.qzj.pico.launcher.plist" \
   "$LAUNCH_DST/com.qzj.pico.launcher.plist"

# 4. Icon & license notices
cp "$REPO_ROOT/app/PicoApp/Resources/Assets/icon.icns" "$OUT_APP/Contents/Resources/icon.icns"
cp "$REPO_ROOT/LICENSE" "$OUT_APP/Contents/Resources/LICENSE"
cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$OUT_APP/Contents/Resources/THIRD_PARTY_NOTICES.md"

echo "==> [build-app] Signing nested pico-mihomo first, then Pico.app"
SIGN_ID="${PICO_CODESIGN_IDENTITY:--}"
codesign --force --sign "$SIGN_ID" --timestamp=none "$MIHOMO_DST"
codesign --force --sign "$SIGN_ID" --timestamp=none "$OUT_APP"

echo "==> [build-app] Verifying bundle layout, architecture parity, embedded helper identity, hashes, and signatures"
python3 "$REPO_ROOT/scripts/verify-bundle.py" \
  --app "$OUT_APP" \
  --target "$TARGET" \
  --helper-build-dir "$HELPER_BUILD_DIR" \
  --expected-bundle-id "$EXPECTED_BUNDLE_ID"

echo "==> [build-app] SUCCESS: $OUT_APP ($TARGET / $XCODE_CFG)"
