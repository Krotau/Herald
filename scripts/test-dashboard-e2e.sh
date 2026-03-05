#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
TMP_DIR="$(mktemp -d -t herald-e2e-XXXXXX)"
CERT_DIR="$TMP_DIR/certs"
COOKIE_JAR="$TMP_DIR/cookies.txt"
OVERRIDE_FILE="$TMP_DIR/compose.override.yml"
TEST_USER="svc-$(date +%s)"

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

gateway_live_status="$(curl -k -sS -o "$TMP_DIR/gateway-live.json" -w "%{http_code}" https://127.0.0.1:25565/internals/health/live)"
if [[ "$gateway_live_status" != "200" ]]; then
  echo "gateway liveness probe failed: HTTP $gateway_live_status" >&2
  cat "$TMP_DIR/gateway-live.json" >&2 || true
  exit 1
fi

login_status="$(
  curl -k -sS -o "$TMP_DIR/login.json" -w "%{http_code}" \
    -c "$COOKIE_JAR" \
    -H "Content-Type: application/json" \
    -X POST https://127.0.0.1:25565/internals/dashboard/api/login \
    -d '{"username":"admin","password":"change-me-now"}'
)"
if [[ "$login_status" != "200" ]]; then
  echo "login failed: HTTP $login_status" >&2
  cat "$TMP_DIR/login.json" >&2 || true
  exit 1
fi

create_status="$(
  curl -k -sS -o "$TMP_DIR/create-user.json" -w "%{http_code}" \
    -b "$COOKIE_JAR" -c "$COOKIE_JAR" \
    -H "Content-Type: application/json" \
    -X POST https://127.0.0.1:25565/internals/dashboard/api/users \
    -d "{\"username\":\"$TEST_USER\"}"
)"
if [[ "$create_status" != "201" ]]; then
  echo "user create failed: HTTP $create_status" >&2
  cat "$TMP_DIR/create-user.json" >&2 || true
  exit 1
fi

user_id="$(sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p' "$TMP_DIR/create-user.json" | head -n1)"
if [[ -z "$user_id" ]]; then
  echo "could not parse created user id" >&2
  cat "$TMP_DIR/create-user.json" >&2 || true
  exit 1
fi

keys_status="$(
  curl -k -sS -o "$TMP_DIR/generate-key.json" -w "%{http_code}" \
    -b "$COOKIE_JAR" -c "$COOKIE_JAR" \
    -H "Content-Type: application/json" \
    -X POST https://127.0.0.1:25565/internals/dashboard/api/api-keys/generate \
    -d "{\"user_id\":$user_id}"
)"
if [[ "$keys_status" != "201" ]]; then
  echo "API key generation failed: HTTP $keys_status" >&2
  cat "$TMP_DIR/generate-key.json" >&2 || true
  exit 1
fi

api_key="$(sed -n 's/.*"key":"\([^"]*\)".*/\1/p' "$TMP_DIR/generate-key.json" | head -n1)"
if [[ -z "$api_key" ]]; then
  echo "could not parse generated API key" >&2
  cat "$TMP_DIR/generate-key.json" >&2 || true
  exit 1
fi

users_status="$(
  curl -k -sS -o "$TMP_DIR/users.json" -w "%{http_code}" \
    -b "$COOKIE_JAR" \
    https://127.0.0.1:25565/internals/dashboard/api/users
)"
if [[ "$users_status" != "200" ]]; then
  echo "users API check failed: HTTP $users_status" >&2
  cat "$TMP_DIR/users.json" >&2 || true
  exit 1
fi
if ! grep -q "\"username\":\"$TEST_USER\"" "$TMP_DIR/users.json"; then
  echo "created user not present in users list" >&2
  cat "$TMP_DIR/users.json" >&2 || true
  exit 1
fi

no_key_status="$(curl -k -sS -o /dev/null -w "%{http_code}" https://127.0.0.1:25565/fixture)"
if [[ "$no_key_status" != "401" ]]; then
  echo "expected unauthenticated request to fail with 401, got $no_key_status" >&2
  exit 1
fi

with_key_status="$(
  curl -k -sS -o "$TMP_DIR/proxy.txt" -w "%{http_code}" \
    -H "X-Herald-Key: $api_key" \
    https://127.0.0.1:25565/fixture
)"
if [[ "$with_key_status" != "200" ]]; then
  echo "authenticated proxy flow failed: HTTP $with_key_status" >&2
  cat "$TMP_DIR/proxy.txt" >&2 || true
  exit 1
fi
if ! grep -q "fixture-ok" "$TMP_DIR/proxy.txt"; then
  echo "proxy response missing expected fixture body" >&2
  cat "$TMP_DIR/proxy.txt" >&2 || true
  exit 1
fi

echo "Dashboard e2e check passed: login, user creation, key generation, and authenticated proxy flow."
