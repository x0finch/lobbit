#!/usr/bin/env bash
# Create the fixed self-signed code signing certificate and store it as repository secrets,
# so every CI build is signed with the same identity and macOS keeps the permissions it
# granted (local network, Downloads) across updates.
#
# Run once, on any machine with openssl and an authenticated GitHub CLI:
#   scripts/create-signing-secrets.sh
# The private key never leaves this machine except as an encrypted GitHub secret.
set -euo pipefail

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

openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 7300 -config ext.cnf
PASSWORD="$(openssl rand -hex 16)"
# 3DES/SHA-1 so that macOS `security import` accepts the file.
openssl pkcs12 -export -inkey key.pem -in cert.pem -name "Lobbit Self-Signed" \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 \
  -passout "pass:$PASSWORD" -out cert.p12

base64 < cert.p12 | tr -d '\n' | gh secret set MACOS_CERT_P12 --repo "$REPO"
printf '%s' "$PASSWORD" | gh secret set MACOS_CERT_PASSWORD --repo "$REPO"
echo "Stored MACOS_CERT_P12 and MACOS_CERT_PASSWORD in $REPO."
openssl x509 -in cert.pem -noout -subject -fingerprint -sha256
