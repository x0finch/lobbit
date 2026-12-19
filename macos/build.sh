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
# Keep the downloaded Sparkle between builds; everything else is rebuilt.
find "$OUT" -mindepth 1 -maxdepth 1 ! -name sparkle -exec rm -rf {} + 2>/dev/null || true
mkdir -p "$GEN" "$APP/Contents/MacOS" "$APP/Contents/Frameworks"
"$ROOT/macos/fetch-sparkle.sh"
SPARKLE="$OUT/sparkle"

"$ROOT/macos/prepare-rust.sh"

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
  -F "$SPARKLE" -framework Sparkle -Xlinker -rpath -Xlinker @executable_path/../Frameworks \
  -framework AppKit -framework SwiftUI -framework Carbon -framework Security \
  -framework CoreFoundation -framework SystemConfiguration \
  -liconv -lresolv \
  -o "$APP/Contents/MacOS/Lobbit"

# The update public key comes from macos/sparkle-public-key.txt. Without it the updater stays off.
PUBLIC_KEY="$(tr -d '[:space:]' < "$ROOT/macos/sparkle-public-key.txt")"
sed -e "s/BUILD_NUMBER/${BUILD_NUMBER:-1}/" -e "s|SPARKLE_PUBLIC_KEY|${PUBLIC_KEY}|" \
  "$ROOT/macos/Info.plist" > "$APP/Contents/Info.plist"
ditto "$SPARKLE/Sparkle.framework" "$APP/Contents/Frameworks/Sparkle.framework"

SIGN_ARGS=(--force --timestamp=none --entitlements "$ROOT/macos/Lobbit.entitlements")
if [[ -n "${CODESIGN_KEYCHAIN:-}" ]]; then
  SIGN_ARGS+=(--keychain "$CODESIGN_KEYCHAIN")
fi
ID="${CODESIGN_IDENTITY:--}"
NESTED=(--force --timestamp=none -o runtime --sign "$ID")
if [[ -n "${CODESIGN_KEYCHAIN:-}" ]]; then
  NESTED+=(--keychain "$CODESIGN_KEYCHAIN")
fi
# Sparkle's helpers are re-signed with our identity, innermost first (Sparkle's sandboxing guide).
FW="$APP/Contents/Frameworks/Sparkle.framework/Versions/B"
codesign "${NESTED[@]}" "$FW/XPCServices/Installer.xpc"
codesign "${NESTED[@]}" --preserve-metadata=entitlements "$FW/XPCServices/Downloader.xpc"
codesign "${NESTED[@]}" "$FW/Autoupdate"
codesign "${NESTED[@]}" "$FW/Updater.app"
codesign "${NESTED[@]}" "$APP/Contents/Frameworks/Sparkle.framework"
codesign "${SIGN_ARGS[@]}" --sign "$ID" "$APP"
codesign --verify --verbose "$APP"

(cd "$OUT" && ditto -c -k --keepParent Lobbit.app Lobbit.zip)
echo "Built $OUT/Lobbit.zip"
