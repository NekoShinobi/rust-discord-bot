FROM ghcr.io/nekoshinobi/rust-chef-sccache:main AS base
FROM base AS planner
WORKDIR /app
COPY . .
RUN --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    cargo chef prepare --recipe-path recipe.json

# Bun is the package manager. A build proxies nothing, so unlike the dev server
# it does not need to run under Node — see Dockerfile.ui-dev for why that
# distinction matters.
FROM oven/bun:1.4.5-alpine AS frontend-builder
WORKDIR /app/ui
COPY ui/package.json ui/bun.lock* ./
RUN bun install --frozen-lockfile
COPY ui/ .
RUN bun run build

FROM base AS builder
WORKDIR /app

COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    cargo chef cook --release --recipe-path recipe.json

COPY . .
RUN --mount=type=cache,target=$SCCACHE_DIR,sharing=locked \
    cargo build --release

FROM ubuntu:26.04
WORKDIR /app

# config.toml, storage.db, logs/ and the anime-list caches live here, so one
# mount holds all of the bot's state. /app keeps only the binary and the web UI.
ENV CONFIG_DIR=/config
RUN mkdir -p /config

RUN DEBIAN_FRONTEND=noninteractive apt update && apt upgrade -y && apt install -y ca-certificates curl python3 ffmpeg && apt clean && rm -rf /var/lib/apt/lists/*
RUN curl -L https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp -o /usr/bin/yt-dlp && chmod a+rx /usr/bin/yt-dlp

COPY --from=builder /app/target/release/rust-discord-bot rust-discord-bot
COPY --from=frontend-builder /app/ui/build /app/static

CMD ["/app/rust-discord-bot"]
