FROM rust:1.93 as builder
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends cmake pkg-config clang && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN useradd -m -u 10001 appuser
WORKDIR /app
COPY --from=builder /app/target/release/herald-gateway /usr/local/bin/herald-gateway
COPY config.yml /app/config.yml
USER appuser
EXPOSE 8080
CMD ["herald-gateway"]
