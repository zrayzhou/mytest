# syntax=docker/dockerfile:1

# ---------- build stage ----------
# Rust 1.x (bookworm) matches the generated Cargo.lock format (v4) and the
# glibc of the runtime image below.
FROM rust:1-bookworm AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo fetch --locked && cargo build --release --locked

# ---------- runtime stage ----------
FROM debian:bookworm-slim

COPY --from=builder /app/target/release/multi-process-service /usr/local/bin/multi-process-service

ENV LISTEN_ADDR=0.0.0.0:8080 \
    WORKER_COUNT=2 \
    IPC_SOCKET_PATH=/tmp/multi-process-service.sock \
    TEST_USER_TOKEN=test-token-1796009950

EXPOSE 8080

ENTRYPOINT ["/usr/local/bin/multi-process-service"]
