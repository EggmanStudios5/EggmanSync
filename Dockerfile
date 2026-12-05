# Stage 1: Build shared React + Tailwind static web UI
FROM node:22-slim AS ui-builder
WORKDIR /src/web-app/frontend

COPY web-app/frontend/package.json web-app/frontend/package-lock.json* ./
RUN npm ci

COPY web-app/frontend/ ./
RUN npm run build

# Stage 2: Build eggman-server single static binary
FROM rust:1-bookworm AS server-builder
WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
COPY web-app/server/ ./web-app/server/
COPY desktop-app/src-tauri/ ./desktop-app/src-tauri/
COPY --from=ui-builder /src/web-app/frontend/dist ./web-app/frontend/dist

RUN cargo build --release --locked -p eggman-server

# Stage 3: Minimal self-hosted runtime image
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system eggman \
    && useradd --system --gid eggman --home-dir /data --shell /usr/sbin/nologin eggman \
    && mkdir -p /data /srv/eggman/static \
    && chown -R eggman:eggman /data /srv/eggman

COPY --from=server-builder /src/target/release/eggman-server /usr/local/bin/eggman-server
COPY --from=ui-builder /src/web-app/frontend/dist /srv/eggman/static

ENV EGGMAN_BIND_ADDR=0.0.0.0:8080 \
    EGGMAN_DATA_DIR=/data \
    EGGMAN_STATIC_DIR=/srv/eggman/static \
    RUST_LOG=eggman_server=info,tower_http=info

VOLUME ["/data"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1

USER eggman
ENTRYPOINT ["/usr/local/bin/eggman-server"]
