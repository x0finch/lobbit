#!/usr/bin/env bash
# Download the pinned Sparkle release into build/sparkle (framework and command-line tools).
set -euo pipefail
SPARKLE_VERSION="2.10.1"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/build/sparkle"
if [[ -f "$DEST/.version" && "$(cat "$DEST/.version")" == "$SPARKLE_VERSION" ]]; then
  exit 0
fi
rm -rf "$DEST"
mkdir -p "$DEST"
curl -fsSL -o "$DEST/sparkle.tar.xz" \
  "https://github.com/sparkle-project/Sparkle/releases/download/${SPARKLE_VERSION}/Sparkle-${SPARKLE_VERSION}.tar.xz"
tar -xf "$DEST/sparkle.tar.xz" -C "$DEST"
rm "$DEST/sparkle.tar.xz"
echo "$SPARKLE_VERSION" > "$DEST/.version"
echo "Sparkle $SPARKLE_VERSION in $DEST"
