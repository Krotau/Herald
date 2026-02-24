FROM rust:1.93 as builder
WORKDIR /app
COPY Cargo.toml ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN useradd -m -u 10001 appuser
WORKDIR /app
COPY --from=builder /app/target/release/scout /usr/local/bin/scout
USER appuser
EXPOSE 8081
CMD ["scout"]
