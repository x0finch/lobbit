#!/usr/bin/env bash
# CI helper: import the self-signed signing certificate from MACOS_CERT_P12 / MACOS_CERT_PASSWORD
# into a temporary keychain and export CODESIGN_IDENTITY and CODESIGN_KEYCHAIN for build.sh.
set -euo pipefail
: "${MACOS_CERT_P12:?missing}" "${MACOS_CERT_PASSWORD:?missing}"
KC="$RUNNER_TEMP/signing.keychain-db"
security create-keychain -p ci "$KC"
security set-keychain-settings -lut 21600 "$KC"
security unlock-keychain -p ci "$KC"
printf '%s' "$MACOS_CERT_P12" | base64 --decode > "$RUNNER_TEMP/cert.p12"
security import "$RUNNER_TEMP/cert.p12" -k "$KC" -P "$MACOS_CERT_PASSWORD" -T /usr/bin/codesign
rm -f "$RUNNER_TEMP/cert.p12"
security set-key-partition-list -S apple-tool:,apple: -s -k ci "$KC" > /dev/null
security list-keychains -d user -s "$KC" $(security list-keychains -d user | tr -d '"')
security find-certificate -c "Lobbit Self-Signed" -p "$KC" > "$RUNNER_TEMP/cert.pem"
sudo security add-trusted-cert -d -r trustRoot -p codeSign \
  -k /Library/Keychains/System.keychain "$RUNNER_TEMP/cert.pem"
ID="$(security find-identity -p codesigning "$KC" | awk '/Lobbit Self-Signed/ {print $2; exit}')"
[[ -n "$ID" ]] || { echo "signing identity not found" >&2; exit 1; }
echo "CODESIGN_IDENTITY=$ID" >> "$GITHUB_ENV"
echo "CODESIGN_KEYCHAIN=$KC" >> "$GITHUB_ENV"
echo "Imported signing identity $ID"
