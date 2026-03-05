# TODO

- Add active session tracking design/implementation:
  - candidate approach: session cookie + tab/session heartbeat with TTL window.
  - expose per-upstream active sessions in dashboard.
  - keep privacy-safe identifiers and short retention.

## Potential upgrades and enhancements

### P0 - Security and hardening

- Add trusted host/domain allowlist for subdomain routing (defend against forged `Host` headers).
- Add dashboard login rate limiting and temporary lockout/backoff on repeated failures.
- Add API key revocation + rotation endpoints (not only generate/list).
- Add support for secret file envs (`*_FILE`) for dashboard password and TLS paths.
- Replace direct Docker socket mount with a socket proxy and allowlisted Docker API calls.
- Harden Compose runtime:
  - `read_only: true` where possible
  - `cap_drop: ["ALL"]`
  - `security_opt: ["no-new-privileges:true"]`
  - resource limits/reservations

### P1 - Reliability and performance

- [x] Move Scout route refresh out of request path (background async refresh loop); avoid blocking calls in hot path.
- [x] Add route refresh state tracking:
  - last successful refresh timestamp
  - consecutive refresh failures
  - stale cache warning threshold
- [x] Add explicit health endpoints:
  - gateway liveness/readiness
  - scout liveness/readiness
- [x] Add graceful shutdown handling for gateway/scout and SSE clients.

### P1 - Observability

- Replace `eprintln!` paths with structured `tracing` logs and log levels.
- Add metrics export (Prometheus/OpenMetrics) for:
  - request count/latency/status
  - upstream concurrency
  - scout refresh latency/errors
  - auth failures
- Track and expose per-route status/latency error rates in dashboard.

### P2 - Data and auth model

- Introduce DB migrations/versioning instead of create-if-not-exists only.
- Add username validation policy (charset/length/reserved names) and clearer conflict errors.
- Add optional API key expiration and periodic cleanup job.
- Add dashboard logout endpoint + session invalidation API.
- Add optional persistent session store (DB/Redis) for multi-instance deployment.

### P2 - Dashboard UX

- Show Scout connectivity and cert status in UI.
- Add route table filtering/sorting by prefix/subdomain/upstream.
- Add API key/user pagination for large datasets.
- Add copy-to-clipboard action + one-time reveal confirmation for generated keys.
- Add dashboard "last refresh" and stale-data indicator.

### P2 - DevEx / quality

- [x] Add CI workflow for:
  - `cargo fmt --check`
  - `cargo clippy`
  - `cargo test`
  - dashboard `npm run lint && npm run build`
- [x] Add integration tests for Docker Compose TLS/mTLS startup and route discovery.
- [x] Add e2e tests for dashboard auth and API key flows.
- [x] Replace `dashboard/README.md` template text with project-specific docs.
- [x] Add a bootstrap script for `/opt/herald/certs` permissions aligned with scout UID/GID.
