# Herald

Single Pingora gateway on one public port that routes requests by path prefix to multiple internal apps on the same Docker network.

## Routing

Configured via `config.yml` (loaded at server startup).

Default config routes:
- `/app1/*` -> `app1:8080` (strip `/app1`)
- `/app2/*` -> `app2:8080` (strip `/app2`)

The gateway strips the configured prefix before proxying.

Examples:
- `/app1/add` -> upstream path `/add` on `app1:8080`
- `/app2/health?x=1` -> upstream path `/health?x=1` on `app2:8080`

## Basic gateway protections

- IP-based rate limiting (50 req / 10 sec)
- Max payload size via `Content-Length` (1 MiB)

## Run

```bash
docker compose up -d --build
```

> Note: local `cargo check/build` needs `cmake` installed on host. The Dockerfile already installs build prerequisites in the builder stage.

Gateway endpoint:

- `http://localhost:8090`

Scout runs internal-only on `herald-net` (not published to host).
Gateway reaches it at `http://herald-scout:8081/routes`.

## Workspace layout

- `./` -> Herald gateway
- `./scout` -> Scout discovery service (same compose stack)

## Quick checks

```bash
curl -i http://localhost:8090/app1/anything
curl -i http://localhost:8090/app2/anything
```
