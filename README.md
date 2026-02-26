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
- `http://localhost:8090/internals/dashboard`

Scout runs internal-only on `herald-net` (not published to host).
Gateway reaches it at `http://herald-scout:8081/routes`.

## Workspace layout

- `./` -> Herald gateway
- `./scout` -> Scout discovery service (same compose stack)
- `./dashboard` -> React (Vite) dashboard

## Quick checks

```bash
curl -i http://localhost:8090/app1/anything
curl -i http://localhost:8090/app2/anything
curl -i http://localhost:8090/internals/dashboard/routes
```

## Dashboard (React + Vite + shadcn-style components)

Herald serves the dashboard from:

- `/internals/dashboard`

And serves route data at:

- `GET /internals/dashboard/routes`

This endpoint returns Herald's current route table (dynamic Scout routes plus static `config.yml` routes).

### How it is served

- Dashboard assets are built from `./dashboard` with `npm run build`.
- The gateway image copies those assets to `/app/dashboard`.
- Herald intercepts `/internals/dashboard/*` requests:
  - `/internals/dashboard/routes` -> JSON payload
  - other `/internals/dashboard/*` paths -> static assets from `/app/dashboard`

### Local dashboard build example

```bash
cd dashboard
npm install
npm run build
```
