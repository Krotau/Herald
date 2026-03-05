#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
TMP_DIR="$(mktemp -d -t herald-integration-XXXXXX)"
CERT_DIR="$TMP_DIR/certs"
OVERRIDE_FILE="$TMP_DIR/compose.override.yml"

cleanup() {
  COMPOSE_FILE="$ROOT_DIR/docker-compose.yml:$OVERRIDE_FILE" \
  HERALD_CERTS_DIR="$CERT_DIR" \
  docker compose down -v --remove-orphans >/dev/null 2>&1 || true
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

cat > "$OVERRIDE_FILE" <<'YAML'
services:
  fixture-app:
    image: hashicorp/http-echo:1.0.0
    command: ["-listen=:8080", "-text=fixture-ok"]
    labels:
      scout.enable: "true"
      scout.prefix: "/fixture"
      scout.port: "8080"
    networks:
      - herald-net
YAML

CERT_DIR="$CERT_DIR" "$ROOT_DIR/scripts/generate-mtls-certs.sh"
# Test-only permission profile so scout user (10001) can read mounted keys without root chown.
chmod 644 "$CERT_DIR"/*.crt "$CERT_DIR"/*.pem "$CERT_DIR"/*.key "$CERT_DIR"/*.cnf "$CERT_DIR"/*.csr "$CERT_DIR"/ca.srl

COMPOSE_FILE="$ROOT_DIR/docker-compose.yml:$OVERRIDE_FILE" \
HERALD_CERTS_DIR="$CERT_DIR" \
docker compose up -d --build

for _ in $(seq 1 30); do
  if curl -k -sS https://127.0.0.1:25565/internals/dashboard >/dev/null; then
    break
  fi
  sleep 1
done

dashboard_status="$(curl -k -sS -o "$TMP_DIR/dashboard.html" -w "%{http_code}" https://127.0.0.1:25565/internals/dashboard)"
if [[ "$dashboard_status" != "200" ]]; then
  echo "dashboard probe failed: HTTP $dashboard_status" >&2
  exit 1
fi

gateway_live_status="$(curl -k -sS -o "$TMP_DIR/gateway-live.json" -w "%{http_code}" https://127.0.0.1:25565/internals/health/live)"
if [[ "$gateway_live_status" != "200" ]]; then
  echo "gateway liveness probe failed: HTTP $gateway_live_status" >&2
  exit 1
fi

routes_json="$(
  docker run --rm --network herald-net -v "$CERT_DIR:/certs:ro" \
    curlimages/curl:8.12.1 \
    --silent --show-error --fail \
    --cacert /certs/ca.crt \
    --cert /certs/herald-client.pem \
    https://herald-scout:8443/routes
)"

if ! grep -q '"prefix":"\/fixture"\|"prefix":"/fixture"' <<<"$routes_json"; then
  echo "expected /fixture route missing in scout discovery payload" >&2
  echo "$routes_json" >&2
  exit 1
fi

scout_ready_status="$(
  docker run --rm --network herald-net -v "$CERT_DIR:/certs:ro" \
    curlimages/curl:8.12.1 \
    --silent --show-error --output /dev/null --write-out "%{http_code}" \
    --cacert /certs/ca.crt \
    --cert /certs/herald-client.pem \
    https://herald-scout:8443/health/ready
)"
if [[ "$scout_ready_status" != "200" ]]; then
  echo "scout readiness probe failed: HTTP $scout_ready_status" >&2
  exit 1
fi

gateway_ready_status="503"
for _ in $(seq 1 20); do
  gateway_ready_status="$(curl -k -sS -o "$TMP_DIR/gateway-ready.json" -w "%{http_code}" https://127.0.0.1:25565/internals/health/ready)"
  if [[ "$gateway_ready_status" == "200" ]]; then
    break
  fi
  sleep 1
done
if [[ "$gateway_ready_status" != "200" ]]; then
  echo "gateway readiness probe failed: HTTP $gateway_ready_status" >&2
  cat "$TMP_DIR/gateway-ready.json" >&2 || true
  exit 1
fi

echo "Integration check passed: TLS/mTLS startup and route discovery are working."
