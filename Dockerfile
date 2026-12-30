# syntax=docker/dockerfile:1

FROM node:22-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e AS ui-builder
WORKDIR /app

RUN npm install -g pnpm@10.34.10

COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY ui/package.json ./ui/package.json

RUN pnpm install --frozen-lockfile --filter localats-ui...

COPY ui ./ui
RUN pnpm ui:build

FROM rust:1.99-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS rust-builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates/core/Cargo.toml ./crates/core/Cargo.toml
COPY crates/server/Cargo.toml ./crates/server/Cargo.toml
COPY crates/mcp/Cargo.toml ./crates/mcp/Cargo.toml
COPY src-tauri/Cargo.toml ./src-tauri/Cargo.toml

# Minimal stubs so Cargo resolves workspace members and caches compiled dependencies.
RUN mkdir -p crates/core/src crates/server/src crates/mcp/src src-tauri/src ui/dist \
    && touch crates/core/src/lib.rs crates/server/src/lib.rs crates/mcp/src/lib.rs src-tauri/src/lib.rs \
    && touch ui/dist/index.html \
    && printf 'fn main() {}\n' > crates/server/src/main.rs \
    && printf 'fn main() {}\n' > crates/mcp/src/main.rs \
    && printf 'fn main() {}\n' > src-tauri/src/main.rs \
    && printf 'fn main() {}\n' > src-tauri/build.rs \
    && cargo build -p localats-server --release --locked \
    && rm -rf crates/core/src crates/server/src ui/dist \
       target/release/localats-server \
       target/release/deps/localats-* \
       target/release/deps/localats_* \
       target/release/deps/liblocalats_* \
       target/release/.fingerprint/localats-*

COPY crates/core ./crates/core
COPY crates/server ./crates/server
COPY --from=ui-builder /app/ui/dist ./ui/dist

RUN cargo build -p localats-server --release --locked

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 1000 localats \
    && useradd --uid 1000 --gid 1000 --home-dir /data --shell /usr/sbin/nologin localats \
    && mkdir -p /data \
    && chown 1000:1000 /data

COPY --from=rust-builder /app/target/release/localats-server /usr/local/bin/localats-server

ENV LOCALATS_BIND=0.0.0.0:3000 \
    LOCALATS_DATA_DIR=/data \
    LOCALATS_SEED=false \
    LOCALATS_OCR_ENGINE=off

VOLUME ["/data"]
EXPOSE 3000
USER 1000:1000

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:3000/api/health >/dev/null || exit 1

CMD ["localats-server"]
