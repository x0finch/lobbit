#!/usr/bin/env bash
# Create the fixed self-signed code signing certificate for CI.
#
#   scripts/create-signing-secrets.sh            # writes the two secret values to files
#   scripts/create-signing-secrets.sh --upload   # also stores them with the GitHub CLI
#
# Without --upload, add them by hand in GitHub: Settings → Secrets and variables → Actions →
# New repository secret, using the file names as secret names:
#   MACOS_CERT_P12       contents of MACOS_CERT_P12.txt (base64 of the .p12)
#   MACOS_CERT_PASSWORD  contents of MACOS_CERT_PASSWORD.txt
# Then delete both files. Every CI build is then signed with the same identity, so macOS keeps
# the permissions it granted (local network, Downloads) across updates.
set -euo pipefail

OUT="$(pwd)"
REPO="${REPO:-x0finch/lobbit}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
cd "$WORK"

cat > ext.cnf <<'CNF'
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = Lobbit Self-Signed
O = Lobbit
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
subjectKeyIdentifier = hash
CNF

openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 7300 -config ext.cnf 2>/dev/null
PASSWORD="$(openssl rand -hex 16)"
# 3DES/SHA-1 so that macOS `security import` accepts the file.
openssl pkcs12 -export -inkey key.pem -in cert.pem -name "Lobbit Self-Signed" \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 \
  -passout "pass:$PASSWORD" -out cert.p12

if [[ "${1:-}" == "--upload" ]]; then
  base64 < cert.p12 | tr -d '\n' | gh secret set MACOS_CERT_P12 --repo "$REPO"
  printf '%s' "$PASSWORD" | gh secret set MACOS_CERT_PASSWORD --repo "$REPO"
  echo "Stored MACOS_CERT_P12 and MACOS_CERT_PASSWORD in $REPO."
else
  umask 077
  base64 < cert.p12 | tr -d '\n' > "$OUT/MACOS_CERT_P12.txt"
  printf '%s' "$PASSWORD" > "$OUT/MACOS_CERT_PASSWORD.txt"
  echo "Wrote $OUT/MACOS_CERT_P12.txt and $OUT/MACOS_CERT_PASSWORD.txt."
  echo "Add them as repository secrets with those names, then delete both files."
fi
openssl x509 -in cert.pem -noout -subject -fingerprint -sha256
