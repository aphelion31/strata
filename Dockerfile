# Purpose: Strata image: the Rust web UI (axum + HTMX) and the rclone binary it drives.
# Caller: scripts/deploy-vps.sh (built on the VPS), docker/vps/docker-compose.yaml.
# Dependencies: Cargo.toml, Cargo.lock, src/, templates/, static/ (embedded), rclone/rclone base image.
# Main functions: Compile `strata`, then run it on the rclone image; strata starts `rclone rcd` on 127.0.0.1.
# Side effects: Remotes are read from and token refreshes written to /config/rclone/rclone.conf (volume).

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates
COPY static ./static
ARG CARGO_BUILD_JOBS
# Registry and target/ live in BuildKit cache mounts, so a rebuild recompiles only changed crates.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/app/target,sharing=locked \
    if [ -n "$CARGO_BUILD_JOBS" ]; then export CARGO_BUILD_JOBS; else unset CARGO_BUILD_JOBS; fi \
 && cargo build --locked --release \
 && install -D target/release/strata /out/strata

FROM rclone/rclone:1.76.1
COPY --from=build /out/strata /usr/local/bin/strata
ENV HOME=/config \
    RCLONE_CONFIG=/config/rclone/rclone.conf \
    RCLONE_CACHE_DIR=/cache \
    STRATA_BIND=0.0.0.0:5572 \
    STRATA_RCLONE_BIN=/usr/local/bin/rclone
EXPOSE 5572
# STRATA_AUTH_USER and STRATA_AUTH_PASS come from the environment; /health needs no auth.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD wget -qO- http://127.0.0.1:5572/health >/dev/null || exit 1
ENTRYPOINT ["/usr/local/bin/strata"]
