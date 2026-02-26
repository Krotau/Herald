FROM rust:1.93 as builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY scout/Cargo.toml ./scout/Cargo.toml
COPY scout/src ./scout/src
RUN cargo build -p scout --release

FROM debian:bookworm-slim
RUN useradd -m -u 10001 appuser
WORKDIR /app
COPY --from=builder /app/target/release/scout /usr/local/bin/scout
USER appuser
EXPOSE 8081
CMD ["scout"]
