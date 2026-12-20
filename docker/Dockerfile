# syntax=docker/dockerfile:1

FROM rust:1.90-slim-bookworm AS builder

RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential pkg-config ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY rust ./rust
WORKDIR /app/rust
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/rust/target \
    cargo build --release -p aa-server --bin aa-server \
    && cp /app/rust/target/release/aa-server /usr/local/bin/aa-server

FROM debian:bookworm-slim AS server

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /usr/local/bin/aa-server /usr/local/bin/aa-server
RUN mkdir -p /data
VOLUME ["/data"]
EXPOSE 8000

ENV AGENT_SERVER_HOST=0.0.0.0 \
    AGENT_SERVER_PORT=8000 \
    AGENT_SERVER_FILES_BACKEND=local \
    AGENT_SERVER_FILES_LOCAL_ROOT=/data/agent-server.files

ENTRYPOINT ["tini", "--"]
CMD ["aa-server"]
