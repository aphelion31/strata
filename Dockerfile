# Purpose: Strata image: the web/ UI built with Node, served with the rclone RC API by `rclone rcd`.
# Caller: scripts/deploy-vps.sh (built on the VPS), docker/vps/docker-compose.yaml.
# Dependencies: web/ (package-lock.json), rclone/rclone base image.
# Main functions: Build the SPA, copy it to /web, run `rclone rcd --rc-files /web` on :5572.
# Side effects: Remotes are read from and token refreshes written to /config/rclone/rclone.conf (volume).

FROM node:22-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rclone/rclone:1.76.1
COPY --from=web /web/dist /web
ENV HOME=/config \
    RCLONE_CONFIG=/config/rclone/rclone.conf \
    RCLONE_CACHE_DIR=/cache
EXPOSE 5572
# RCLONE_RC_USER and RCLONE_RC_PASS come from the environment; rcd refuses requests without them.
ENTRYPOINT ["rclone", "rcd", "--rc-addr", ":5572", "--rc-files", "/web", "--log-level", "NOTICE"]
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD wget -qO- --post-data= --header "Authorization: Basic $(printf '%s:%s' "$RCLONE_RC_USER" "$RCLONE_RC_PASS" | base64)" http://127.0.0.1:5572/rc/noop >/dev/null || exit 1
