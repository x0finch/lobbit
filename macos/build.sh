#!/usr/bin/env bash
# Build Lobbit.app: the Rust core as a static library, UniFFI Swift bindings, the Swift shell,
# then sign. Runs on macOS (CI uses GitHub's macOS runners).
#
# Env:
#   CODESIGN_IDENTITY  identity to sign with (SHA-1 or name). Ad-hoc signing when unset.
#   CODESIGN_KEYCHAIN  keychain holding that identity (optional).
#   BUILD_NUMBER       CFBundleVersion (default: 1).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/build"
GEN="$OUT/gen"
APP="$OUT/Lobbit.app"
TARGET_DIR="$ROOT/target/release"

cd "$ROOT"
rm -rf "$OUT"
mkdir -p "$GEN" "$APP/Contents/MacOS"

cargo build --release -p lobbit-ffi
cargo run --release -p lobbit-ffi --bin uniffi-bindgen -- \
  generate --library "$TARGET_DIR/liblobbit_ffi.dylib" --language swift --out-dir "$GEN"

swiftc \
  -swift-version 5 \
  -O \
  -target arm64-apple-macos14.0 \
  -module-name Lobbit \
  -Xcc -fmodule-map-file="$GEN/lobbit_ffiFFI.modulemap" \
  -I "$GEN" \
  "$GEN/lobbit_ffi.swift" \
  "$ROOT"/macos/Lobbit/*.swift \
  "$TARGET_DIR/liblobbit_ffi.a" \
  -framework AppKit -framework SwiftUI -framework Carbon -framework Security \
  -framework CoreFoundation -framework SystemConfiguration \
  -liconv -lresolv \
  -o "$APP/Contents/MacOS/Lobbit"

sed "s/BUILD_NUMBER/${BUILD_NUMBER:-1}/" "$ROOT/macos/Info.plist" > "$APP/Contents/Info.plist"

SIGN_ARGS=(--force --timestamp=none --entitlements "$ROOT/macos/Lobbit.entitlements")
if [[ -n "${CODESIGN_KEYCHAIN:-}" ]]; then
  SIGN_ARGS+=(--keychain "$CODESIGN_KEYCHAIN")
fi
codesign "${SIGN_ARGS[@]}" --sign "${CODESIGN_IDENTITY:--}" "$APP"
codesign --verify --verbose "$APP"

(cd "$OUT" && ditto -c -k --keepParent Lobbit.app Lobbit.zip)
echo "Built $OUT/Lobbit.zip"
