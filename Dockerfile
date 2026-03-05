FROM node:22-alpine AS dashboard-builder
WORKDIR /dashboard
COPY dashboard/package.json dashboard/package-lock.json ./
RUN npm ci
COPY dashboard/ ./
RUN npm run build

FROM rust:1.93 as builder
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends cmake pkg-config clang && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml ./
COPY Cargo.lock ./
COPY src ./src
COPY scout/Cargo.toml ./scout/Cargo.toml
COPY scout/src ./scout/src
RUN cargo build --release

FROM rust:1.93-slim
RUN useradd -m -u 10001 appuser
WORKDIR /app
COPY --from=builder /app/target/release/herald-gateway /usr/local/bin/herald-gateway
COPY --from=dashboard-builder /dashboard/dist /app/dashboard
COPY config.yml /app/config.yml
RUN mkdir -p /app/data
ENV DATABASE_URL=sqlite:///app/data/herald.db?mode=rwc
ENV HERALD_DASHBOARD_USER=admin
ENV HERALD_DASHBOARD_PASSWORD=change-me-now
EXPOSE 8080
CMD ["herald-gateway"]
