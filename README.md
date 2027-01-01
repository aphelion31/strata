<div align="center">

<img src="static/strata-mark.svg" alt="Strata" width="128">

# Strata

<p>
  <strong>A web GUI for rclone remotes: browse, copy, mount and serve your cloud storage from one browser tab.</strong><br>
  One compiled Rust binary (axum + tokio) with an HTMX + Basecoat UI. It starts <code>rclone rcd</code> on loopback and serves the interface in front of it.
</p>

<p>
  <a href="https://github.com/aphelionhq/strata/actions/workflows/ci.yml"><img src="https://github.com/aphelionhq/strata/actions/workflows/ci.yml/badge.svg?branch=develop" alt="CI"></a>
  <a href="https://github.com/aphelionhq/strata/releases/latest"><img src="https://img.shields.io/github/v/release/aphelionhq/strata?style=flat-square&amp;logo=github" alt="Release"></a>
  <a href="https://github.com/aphelionhq/strata/commits/develop"><img src="https://img.shields.io/github/last-commit/aphelionhq/strata/develop?style=flat-square&amp;logo=github" alt="Last Commit"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/backend-Rust%20(axum%20%2B%20tokio)-orange?style=flat-square&amp;logo=rust" alt="Rust"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache%202.0-lightgrey?style=flat-square" alt="License"></a>
</p>

</div>

<div align="center">

  <a href="https://github.com/aphelionhq/strata/releases/download/readme-assets/strata-demo.mp4">
    <img src="https://github.com/aphelionhq/strata/releases/download/readme-assets/strata-demo.webp" alt="Strata demo: Dashboard, Explorer copy to Transfers, Remotes, Settings and dark mode" width="900">
  </a>

  <p><em>Strata demo with fake data, about 34 seconds. Click the preview to watch the full 1280×800 MP4.</em></p>

</div>

> **Note:** Strata is a port of the UI of [rclone/rclone-web](https://github.com/rclone/rclone-web), released under the MIT License. The pages, layout and English texts follow that project, rebuilt as server-rendered templates in Rust. The notice is in [`LICENSE-RCLONE-WEB`](LICENSE-RCLONE-WEB).
>
> Strata is not affiliated with rclone. rclone is a separate MIT-licensed project and is required at runtime. The UI uses [Basecoat UI](https://basecoatui.com) and [HTMX](https://htmx.org), both vendored under `static/vendor` and embedded in the binary.

---

<div align="center">

## Quick Start

</div>

Requires Rust (edition 2024), an `rclone` binary on `PATH` (or set `STRATA_RCLONE_BIN`) and a config file with at least one remote. Use a throwaway config for experiments.

```bash
export RCLONE_CONFIG=/path/to/test-rclone.conf
export STRATA_AUTH_USER=dev
export STRATA_AUTH_PASS=dev-pass-1234567890   # at least 16 characters
export STRATA_BIND=127.0.0.1:5572
export STRATA_RCLONE_URL=http://127.0.0.1:5573

cargo run                                   # open http://127.0.0.1:5572/ and sign in
curl -i http://127.0.0.1:5572/health        # 200 without auth
```

Strata starts `rclone rcd` on the host and port of `STRATA_RCLONE_URL` with `--rc-no-auth`, so only this process can reach it. Set `STRATA_RCLONE_SPAWN=false` to attach to an `rclone rcd` you already run.

---

<div align="center">

## Features

</div>

- **Dashboard.** Counters for remotes, mounts, serves and operations, the global transfer stats (bytes, speed, checks, deletes, errors, last error), and the rclone version, OS and architecture.
- **Explorer.** Browse local disks and remotes side by side. Create folders, upload, download, rename and delete. Pick files with *Add to list*, then *Copy here* or *Move here* in the destination folder.
- **Remotes.** List, add, edit and delete remotes. The form is generated from rclone's own provider options. Usage checks are opt-in in the app settings.
- **Mounts.** Mount a remote as a local path with `rclone mount`, and unmount it from the same page.
- **Serves.** Expose a remote over WebDAV, SFTP, HTTP and the other protocols `rclone serve` supports, and stop it again.
- **Transfers.** Start a new copy or move, and follow active and finished jobs with status, progress, speed and ETA. Stop a running job.
- **Settings.** rclone's global options for performance (parallel transfers, checkers, bandwidth, TPS) and logging, plus the config file view and a reset.
- **Dark mode.** Light and dark themes, switched from the app settings dialog that opens from the logo, or follows the system setting until you choose one.
- **Orbit-ready.** The path prefix is configurable, so the same binary runs at `/` or behind a reverse proxy at `/tools/strata`.

---

<div align="center">

## Architecture

</div>

```mermaid
flowchart LR
    B["Browser"] -- "HTTPS" --> O["Orbit proxy<br/>/tools/strata"]
    O -- "strips prefix,<br/>injects basic auth" --> S
    subgraph S["strata (one binary, axum)"]
        W["Pages, HTMX fragments,<br/>basic auth, CSRF, CSP"]
    end
    S -- "rc JSON calls<br/>127.0.0.1, no auth" --> R["rclone rcd<br/>child process"]
    R --> Z1["Google Drive"]
    R --> Z2["Other remotes"]
    R --> L["Local disks"]
```

| Module | Role |
| --- | --- |
| [`src/main.rs`](src/main.rs) | Starts `rclone rcd`, waits for it, serves the UI. Exits when rclone dies so the container restarts both |
| [`src/config.rs`](src/config.rs) | Reads the `STRATA_*` environment |
| [`src/rc.rs`](src/rc.rs) | rclone RC client: JSON calls, streamed uploads, downloads through `--rc-serve` |
| [`src/web.rs`](src/web.rs) | Router, basic auth, CSRF, CSP and security headers, embedded assets, page shell |
| `src/<page>.rs` | One module per page: `dashboard`, `explore`, `remotes`, `mounts`, `serves`, `transfers`, `settings` |
| [`templates/`](templates) | askama templates. `base.html` holds the header and navigation |
| [`static/`](static) | Shell CSS and JS, per-page assets, vendored Basecoat and HTMX, `strata-mark.svg` |

---

<div align="center">

## Configuration

</div>

Strata reads everything from the environment ([`src/config.rs`](src/config.rs)). It exits at startup when a required value is missing or invalid.

| Variable | Default | Purpose |
| --- | --- | --- |
| `STRATA_AUTH_USER` | none (required) | Basic auth user that the browser, or the Orbit proxy, must send |
| `STRATA_AUTH_PASS` | none (required) | Basic auth password, at least 16 characters |
| `STRATA_BASE_PATH` | empty | Path prefix the UI is served under, empty or starting with `/`, for example `/tools/strata` behind Orbit |
| `STRATA_BIND` | `0.0.0.0:5572` | Address the web UI listens on |
| `STRATA_RCLONE_URL` | `http://127.0.0.1:5573` | URL of the rclone RC API. With spawn on, rclone listens on this host and port |
| `STRATA_RCLONE_SPAWN` | on | Start `rclone rcd` as a child process. Set `false` or `0` to use an rcd that already runs |
| `STRATA_RCLONE_BIN` | `rclone` | rclone binary to start and to drive |
| `RCLONE_CONFIG` | rclone's default | rclone's own config file with the remotes. The Docker image uses `/config/rclone/rclone.conf` |

`/health` answers without auth for health checks. Everything else needs the basic auth credentials.

---

<div align="center">

## Deploy

</div>

- **Build on the VPS.** [`scripts/deploy-vps.sh`](scripts/deploy-vps.sh) `[git-ref]` ships the source archive to the VPS, builds the `strata:<rev>` image with Kiri Forge and capped `CARGO_BUILD_JOBS`, refuses to start when memory is short, keeps the previous image as `strata:prev`, recreates the container and checks its health. Read the script header before you run it. Do not run release builds on a workstation.
- **Compose.** [`docker/vps/docker-compose.yaml`](docker/vps/docker-compose.yaml) runs one `strata` service on the external Orbit network, read-only with dropped capabilities, `mem_limit: 1g`. Remotes live in a mounted rclone config volume, and credentials come from `.env`.
- **Image.** The [`Dockerfile`](Dockerfile) compiles `strata` in a Rust stage and copies it onto the `rclone/rclone` image. It sets `STRATA_BIND=0.0.0.0:5572` and listens on port 5572.
- **Orbit embedding.** Orbit serves Strata at `https://orbit.circleit.dev/tools/strata/`. Orbit strips the prefix and injects the basic auth credentials, and Strata runs with `STRATA_BASE_PATH=/tools/strata` so its links keep the prefix.

---

<div align="center">

## Screenshots

Demo data only. The screenshots use fake folders and files and a throwaway rclone config.

| Page | Light | Dark |
| --- | --- | --- |
| **Dashboard** | <a href="docs/screenshots/dashboard-light.png"><img src="docs/screenshots/dashboard-light.png" alt="Dashboard in light mode" width="420"></a> | <a href="docs/screenshots/dashboard-dark.png"><img src="docs/screenshots/dashboard-dark.png" alt="Dashboard in dark mode" width="420"></a> |
| **Explorer** (`/local`) | <a href="docs/screenshots/explorer-light.png"><img src="docs/screenshots/explorer-light.png" alt="Explorer in light mode" width="420"></a> | <a href="docs/screenshots/explorer-dark.png"><img src="docs/screenshots/explorer-dark.png" alt="Explorer in dark mode" width="420"></a> |
| **Remotes** (`/remotes`) | <a href="docs/screenshots/remotes-light.png"><img src="docs/screenshots/remotes-light.png" alt="Remotes in light mode" width="420"></a> | <a href="docs/screenshots/remotes-dark.png"><img src="docs/screenshots/remotes-dark.png" alt="Remotes in dark mode" width="420"></a> |
| **Mounts** (`/mounts`) | <a href="docs/screenshots/mounts-light.png"><img src="docs/screenshots/mounts-light.png" alt="Mounts in light mode" width="420"></a> | <a href="docs/screenshots/mounts-dark.png"><img src="docs/screenshots/mounts-dark.png" alt="Mounts in dark mode" width="420"></a> |
| **Serves** (`/serves`) | <a href="docs/screenshots/serves-light.png"><img src="docs/screenshots/serves-light.png" alt="Serves in light mode" width="420"></a> | <a href="docs/screenshots/serves-dark.png"><img src="docs/screenshots/serves-dark.png" alt="Serves in dark mode" width="420"></a> |
| **Transfers** (`/transfers`) | <a href="docs/screenshots/transfers-light.png"><img src="docs/screenshots/transfers-light.png" alt="Transfers in light mode" width="420"></a> | <a href="docs/screenshots/transfers-dark.png"><img src="docs/screenshots/transfers-dark.png" alt="Transfers in dark mode" width="420"></a> |
| **Settings** (`/settings`) | <a href="docs/screenshots/settings-light.png"><img src="docs/screenshots/settings-light.png" alt="Settings in light mode" width="420"></a> | <a href="docs/screenshots/settings-dark.png"><img src="docs/screenshots/settings-dark.png" alt="Settings in dark mode" width="420"></a> |

</div>

---

<div align="center">

## Development

</div>

Branches are `STA-NNN/<type>-<description>` cut from `develop` with `scripts/new-branch.sh`. Commits and PR titles follow Conventional Commits in English, without AI co-author trailers. See [`docs/github/`](docs/github/) for the full flow.

```bash
git config core.hooksPath .githooks   # once per clone
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

CI ([`ci.yml`](.github/workflows/ci.yml)) runs the same three checks and builds the Docker image. [`AGENTS.md`](AGENTS.md) lists the rules for agents and contributors.

---

<div align="center">

## Attribution

</div>

The UI is a port of [rclone/rclone-web](https://github.com/rclone/rclone-web), MIT licensed. Its notice is kept in [`LICENSE-RCLONE-WEB`](LICENSE-RCLONE-WEB). rclone itself is MIT licensed by its authors, and Strata is not affiliated with it.

---

<div align="center">

## License

Copyright 2026 Aphelion Cordova. Licensed under the [Apache License 2.0](LICENSE). Releases published before this change remain available under the MIT License.

</div>
