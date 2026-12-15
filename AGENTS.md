# AGENTS.md

Guidance for AI agents working in this repository (`strata`, branch `STA-001/feat-strata-rclone-tool`).

## What this is

Strata is a web GUI for [rclone](https://rclone.org). The UI is a fork of
[rclone/rclone-web](https://github.com/rclone/rclone-web) (MIT), rebranded and
kept in [`web/`](web). It runs in the browser and talks to the rclone remote
control API (`rclone rcd`). In production one container named `strata` runs
`rclone rcd --rc-files /web` on `orbit_orbit-network`, port `5572`. Orbit
embeds it at `https://orbit.circleit.dev/tools/strata/`, and its proxy injects
the rclone basic auth. `strata.circleit.dev` redirects to that URL. Remotes are
Google Drive accounts named by email. Their config lives at `/data/rclone/config`
on the VPS.

## Layout

| Path | Role |
| --- | --- |
| [`web/`](web) | React 19 + Vite + Tailwind + Biome app (the rclone-web fork). Source in `web/src`, entry `web/index.html`, dev proxy in `web/vite.config.ts` |
| `Dockerfile`, `docker/` | Container image that serves the built `web/dist` through `rclone rcd --rc-files` |
| `scripts/deploy-vps.sh` | VPS deploy entry point |
| `scripts/`, `.githooks/` | Branch and commit checks (`check-branch.sh`, `check-commit-msg.sh`, `new-branch.sh`) and git hooks |
| `docs/github/` | Commit, branch and PR rules |
| `.github/` | CI (`ci.yml`), PR title and branch lint (`lint_pr.yml`), PR template |

## Non-negotiables

1. **Never print or commit secrets.** rclone config, remote tokens, basic auth
   credentials and `/data/rclone/config` contents stay out of code, logs,
   screenshots and commit messages.
2. **Stage only the files you change.** Never run `git add -A` in this repo.
3. **Do not push, deploy or run VPS scripts** unless the user asks for that
   step in the current task.
4. **Keep the rclone-web attribution.** `web/` stays a fork of rclone/rclone-web
   (MIT). Keep its license notice and the attribution in `README.md`.
5. **Code in English.** UI copy follows the existing rclone-web i18n setup.

## Development

```bash
cd web && npm ci && npm run dev        # Vite dev server; starts a local `rclone rcd` (set RCLONE_BIN if rclone is not on PATH)
cd web && npm run build                # tsc -b && vite build
cd web && npx biome check src          # lint and format check
scripts/new-branch.sh feat-my-change   # cut STA-NNN/feat-my-change from origin/develop
```

Node 22 matches CI.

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
