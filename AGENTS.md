# AGENTS.md

Guidance for AI agents working in this repository (`strata`).

## What this is

Strata is a web GUI for [rclone](https://rclone.org): one Rust binary (axum +
tokio + askama templates + HTMX + Basecoat UI) that starts `rclone rcd` on
`127.0.0.1` without auth and serves the UI in front of it with basic auth. The
pages, layout and texts are a port of the rclone-web fork that Strata v0.1.0
shipped as a React app (MIT, see `LICENSE-RCLONE-WEB`); the original lives in
git history (`git show v0.1.0:web/src/pages/Dashboard.tsx`). In production one
container named `strata` runs on `orbit_orbit-network`, port `5572`. Orbit
embeds it at `https://orbit.circleit.dev/tools/strata/` (it strips the prefix
and injects the basic auth; Strata gets `STRATA_BASE_PATH=/tools/strata` so its
links keep the prefix). `strata.circleit.dev` redirects to that URL. Remotes are
Google Drive accounts named by email; their config lives at
`/data/rclone/config` on the VPS.

## Layout

| Path | Role |
| --- | --- |
| `src/main.rs` | Entry: spawn `rclone rcd`, wait for it, serve; exits when rclone dies |
| `src/config.rs` | `STRATA_*` environment (auth, bind, base path, rclone URL/binary) |
| `src/rc.rs` | rclone RC client: JSON calls, streamed upload, download through `--rc-serve`, spawn |
| `src/web.rs` | Router, basic auth, CSRF, CSP and security headers, embedded assets, page shell, toasts |
| `src/<page>.rs` | One module per page of the original UI: `dashboard`, `explore`, `remotes` (+ `options` form renderer), `mounts`, `serves`, `transfers`, `settings` |
| `templates/` | askama templates, `base.html` is the original header and nav |
| `static/` | `app.css`/`app.js` (shell), `pages/<page>.css|js`, vendored Basecoat and HTMX, `strata-mark.svg` |
| `Dockerfile`, `docker/vps/` | Rust build stage, runtime on `rclone/rclone`; VPS compose file |
| `scripts/deploy-vps.sh` | VPS deploy entry point (builds on the VPS with capped Cargo jobs) |
| `scripts/`, `.githooks/` | Branch and commit checks and git hooks |
| `docs/github/` | Commit, branch and PR rules |
| `.github/` | CI (`ci.yml`), PR title and branch lint (`lint_pr.yml`), PR template |

## Non-negotiables

1. **Never print or commit secrets.** rclone config, remote tokens, basic auth
   credentials and `/data/rclone/config` contents stay out of code, logs,
   screenshots and commit messages.
2. **Stage only the files you change.** Never run `git add -A` in this repo.
3. **Do not push, deploy or run VPS scripts** unless the user asks for that
   step in the current task.
4. **Keep the rclone-web attribution.** The UI is a port of rclone/rclone-web
   (MIT). Keep `LICENSE-RCLONE-WEB` and the attribution in `README.md`.
5. **Code and UI copy in English**, the texts of the original `en.json`.
6. **No Rust release builds on the Mac** (it overheats). Release images build
   on the VPS through `scripts/deploy-vps.sh`.

## Development

```bash
RCLONE_CONFIG=/path/to/test-rclone.conf STRATA_AUTH_USER=dev STRATA_AUTH_PASS=dev-pass-1234567890 \
  STRATA_BIND=127.0.0.1:5572 STRATA_RCLONE_URL=http://127.0.0.1:5573 cargo run
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
scripts/new-branch.sh feat-my-change   # cut STA-NNN/feat-my-change from origin/develop
```

Needs Rust stable and an `rclone` binary on `PATH` (or `STRATA_RCLONE_BIN`).

## Conventions

Branches are `STA-NNN/<type>-<description>` cut from `origin/develop`
(`scripts/new-branch.sh`). Commits follow Conventional Commits in English
without AI co-author trailers (subject `<= 72` chars). Both are enforced by
`.githooks/` and checked by `scripts/check-branch.sh` and
`scripts/check-commit-msg.sh`. See [`docs/github/`](docs/github/).

Install the hooks once per clone:

```bash
git config core.hooksPath .githooks
```
