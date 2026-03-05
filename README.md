# Herald

Herald is a Docker-native reverse proxy stack for local and internal environments. It combines:

- a Pingora-based gateway (`herald-gateway`)
- a Docker discovery service (`scout`)
- a built-in web dashboard (`/internals/dashboard`)

The gateway exposes a single public port and routes traffic to internal services by path prefix and optional subdomain.

## Current capabilities

- Dynamic route discovery from running Docker containers (via Scout)
- Static route configuration from `config.yml`
- Route matching by:
  - host subdomain (highest priority)
  - request path prefix
- Path rewrite support (`strip_prefix`)
- Live operational dashboard:
  - current dynamic routes
  - active requests
  - requests in the last 60 seconds
  - active connections per upstream
  - server-sent events stream for live updates
- SPA dashboard asset serving directly from the gateway

## Technical capabilities

- Pingora-based reverse proxy with optional TLS listener (`HERALD_TLS_*` env vars)
- Hybrid route table (static YAML + dynamic Scout discovery) with periodic refresh
- Background Scout refresh loop (off request path) with stale/failure tracking
- Route resolution by subdomain first, then path prefix, with configurable path rewrite (`strip_prefix`)
- Dynamic Scout integration over HTTP or HTTPS with mTLS client authentication support
- Dashboard authentication via signed-in session cookie with TTL-based in-memory session tracking
- Dashboard control APIs for user management and API key lifecycle:
  - create/list users
  - generate/list opaque API keys
- API key enforcement for proxied traffic (`X-Herald-Key` / `X-Herald-Api-Key`) with:
  - hashed key storage (no raw key persistence)
  - `last_used_at` tracking on successful validation
- Dashboard login uses constant-time comparison for password-hash verification
- Database-backed metadata storage via SeaORM with SQLite (default) or Postgres (`DATABASE_URL`)
- Real-time operational telemetry via JSON + SSE endpoints for request and upstream activity stats

## Architecture

- `herald-gateway` (Rust + Pingora):
  - Listens on `0.0.0.0:8443` in container (`25565` on host via Compose, TLS)
  - Loads static config from `config.yml`
  - Polls Scout for dynamic routes (`scout_refresh_secs`, default 5s)
  - Proxies traffic to upstream services
- `scout` (Rust + Axum + Docker socket):
  - Exposes `GET /routes`
  - Discovers eligible containers on `SCOUT_NETWORK` (default `herald-net`)
- `dashboard` (React + Vite):
  - Built into static assets and served by gateway under `/internals/dashboard`

## Routing model

Decision order:

1. If `Host` contains a valid subdomain and a route defines that same `subdomain`, Herald routes by subdomain and forwards the original path unchanged.
2. Otherwise Herald matches by `match_prefix` (`/prefix` or `/prefix/...`).
3. If no route matches, Herald falls back to `default_upstream_host:default_upstream_port`.

## Scout container labels

A running container is discovered only when:

- `scout.enable=true`
- `scout.prefix` is present and starts with `/`
- container is attached to `SCOUT_NETWORK`

Optional labels:

- `scout.strip` (defaults to `scout.prefix`)
- `scout.port` (defaults to `8080`)
- `scout.subdomain` (must be lowercase alphanumeric or `-`)
  - if missing, Scout derives subdomain from the first path segment of `scout.prefix` when valid

## Dashboard endpoints

- UI: `GET /internals/dashboard`
- Routes + stats JSON: `GET /internals/dashboard/routes`
- Live stream (SSE): `GET /internals/dashboard/events`
- Gateway liveness: `GET /internals/health/live`
- Gateway readiness: `GET /internals/health/ready`
- Scout liveness: `GET /health/live`
- Scout readiness: `GET /health/ready`

## Run with Docker Compose

Prerequisite: bootstrap certs under `/opt/herald/certs` (outside repo):

```bash
sudo ./scripts/bootstrap-certs.sh
```

Compose mounts `${HERALD_CERTS_DIR:-/opt/herald/certs}` read-only into gateway and scout as `/app/certs`.
For non-root/local test runs, you can override the host cert path:

```bash
export HERALD_CERTS_DIR="$PWD/certs"
```

```bash
docker compose up -d --build
```

Default local URLs:

- Gateway: `https://localhost:25565`
- Dashboard: `https://localhost:25565/internals/dashboard`
- Dashboard API: `https://localhost:25565/internals/dashboard/routes`

Note: Scout is internal-only in Compose and is not published to host. Gateway reaches it at `https://scout:8443/routes` using mTLS.

## Local development

Gateway:

```bash
cargo run -p herald-gateway
```

Scout:

```bash
cargo run -p scout
```

Dashboard build:

```bash
cd dashboard
npm ci
npm run build
```

The gateway serves dashboard files from `/app/dashboard` by default. Override with `HERALD_DASHBOARD_DIR` if needed.

## Configuration (`config.yml`)

Current repository default:

```yaml
listen_addr: "0.0.0.0:8080"
default_upstream_host: "127.0.0.1"
default_upstream_port: 65535
scout_url: "https://scout:8443/routes"
scout_refresh_secs: 5
routes: []
```

## Quick checks

```bash
curl -k -i https://localhost:25565/internals/dashboard/routes
curl -k -i https://localhost:25565/internals/dashboard/events
```

For route forwarding checks, start labeled upstream containers on `herald-net` and then request their discovered prefix or subdomain through `https://localhost:25565`.

## DevEx quality checks

```bash
# Rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Dashboard
cd dashboard
npm ci
npm run lint
npm run build
cd ..

# Docker integration/e2e
./scripts/test-compose-integration.sh
./scripts/test-dashboard-e2e.sh
```

Note: the Docker test scripts bring the full Compose stack up and down for the test run.
