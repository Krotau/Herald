# Herald Dashboard

This folder contains the React + Vite frontend for Herald's internal control plane.

The built assets are served by `herald-gateway` under:

- `/internals/dashboard`

## Local development

```bash
cd dashboard
npm ci
npm run dev
```

By default, the frontend expects the gateway APIs at `/internals/dashboard/*`.

## Build

```bash
cd dashboard
npm ci
npm run build
```

The Docker build copies `dashboard/dist` into the gateway image at `/app/dashboard`.

## Quality checks

```bash
cd dashboard
npm run lint
npm run build
```

## API surface used by the dashboard

- `POST /internals/dashboard/api/login`
- `GET /internals/dashboard/routes`
- `GET /internals/dashboard/events` (SSE)
- `GET /internals/dashboard/api/users`
- `POST /internals/dashboard/api/users`
- `GET /internals/dashboard/api/api-keys`
- `POST /internals/dashboard/api/api-keys/generate`
