# Scout

Scout is a small Axum service that discovers Docker containers and exposes reverse-proxy route candidates via:

- `GET /routes`
- `GET /health/live`
- `GET /health/ready`

## Discovery rules

A running container is included when:

1. It has label `scout.enable=true`
2. It has a valid `scout.prefix` (e.g. `/app1`)
3. It is attached to the configured Docker network (`SCOUT_NETWORK`, default `herald-net`)

Optional labels:

- `scout.strip` (default: same as `scout.prefix`)
- `scout.port` (default: `8080`)

## Example output

```json
[
  {
    "prefix": "/app1",
    "upstream_host": "my-app1",
    "upstream_port": 8080,
    "strip_prefix": "/app1",
    "container_name": "my-app1"
  }
]
```

## Run locally

```bash
cargo run
```

## Docker

Mount Docker socket so Scout can discover containers:

```yaml
services:
  scout:
    build: .
    ports:
      - "8081:8081"
    environment:
      SCOUT_NETWORK: herald-net
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock:ro
```
