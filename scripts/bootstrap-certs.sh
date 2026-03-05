#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
CERT_DIR="${CERT_DIR:-/opt/herald/certs}"
SCOUT_UID="${SCOUT_UID:-10001}"
SCOUT_GID="${SCOUT_GID:-10001}"

if [[ "$(id -u)" -ne 0 ]]; then
  echo "This script must run as root (use sudo)." >&2
  exit 1
fi

install -d -m 750 "$CERT_DIR"

if [[ ! -f "$CERT_DIR/ca.crt" || ! -f "$CERT_DIR/scout-server.crt" || ! -f "$CERT_DIR/herald-server.crt" ]]; then
  echo "Generating mTLS cert bundle in $CERT_DIR"
  CERT_DIR="$CERT_DIR" "$ROOT_DIR/scripts/generate-mtls-certs.sh"
else
  echo "Using existing cert bundle in $CERT_DIR"
fi

chown -R "$SCOUT_UID:$SCOUT_GID" "$CERT_DIR"
chmod 600 "$CERT_DIR"/*.key
chmod 644 "$CERT_DIR"/*.crt "$CERT_DIR"/*.pem "$CERT_DIR"/*.cnf "$CERT_DIR"/*.csr "$CERT_DIR"/ca.srl

cat <<EOF
Bootstrap complete.
- cert directory: $CERT_DIR
- owner/group: $SCOUT_UID:$SCOUT_GID
- key mode: 600
- cert/config mode: 644
EOF
