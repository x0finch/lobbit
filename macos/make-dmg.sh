#!/usr/bin/env bash
# Package build/Lobbit.app as build/Lobbit.dmg: the app next to an Applications shortcut, so
# installing is one drag. Signed with CODESIGN_IDENTITY when set (same as build.sh).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/build/Lobbit.app"
DMG="$ROOT/build/Lobbit.dmg"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

[[ -d "$APP" ]] || { echo "run macos/build.sh first" >&2; exit 1; }
ditto "$APP" "$STAGE/Lobbit.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -volname Lobbit -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG"

if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  SIGN_ARGS=(--force --timestamp=none --sign "$CODESIGN_IDENTITY")
  [[ -n "${CODESIGN_KEYCHAIN:-}" ]] && SIGN_ARGS+=(--keychain "$CODESIGN_KEYCHAIN")
  codesign "${SIGN_ARGS[@]}" "$DMG"
  codesign --verify --verbose "$DMG"
fi
hdiutil verify "$DMG"
echo "Built $DMG"
