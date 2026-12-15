# Strata

Strata is a web GUI for [rclone](https://rclone.org). It lets you browse and
move files between cloud remotes, starting with Google Drive accounts, from a
browser. It is served as the `strata` service behind Orbit at
`https://orbit.circleit.dev/tools/strata/`.

## Layout

| Path | What it is |
| --- | --- |
| [`web/`](web) | The React + Vite web UI (a fork of rclone-web) |
| `Dockerfile`, `docker/` | Container image that serves the built UI through `rclone rcd --rc-files` |
| `scripts/` | Deploy script (`scripts/deploy-vps.sh`) and git branch and commit checks |
| `.githooks/` | Git hooks for branch, commit and lint checks |
| `docs/github/` | Commit, branch and pull request rules |
| `.github/` | CI and PR title lint workflows, PR template |

## Development

Requirements: Node 22 and an rclone binary on `PATH` (or set `RCLONE_BIN`).

```bash
git config core.hooksPath .githooks   # once per clone
cd web
npm ci
npm run dev                           # Vite dev server; starts a local rclone rcd
npm run build                         # type-check and production build
npx biome check src                   # lint and format check
```

Work branches follow `STA-<number>/<type>-<description>`. See
[docs/github/02.GIT-BRANCH.md](docs/github/02.GIT-BRANCH.md) and
[docs/github/01.GIT-COMMIT.md](docs/github/01.GIT-COMMIT.md).

## Deploy

Deployment to the VPS runs through [`scripts/deploy-vps.sh`](scripts/deploy-vps.sh).
Read the script header before you run it.

## Attribution

The UI in `web/` is a fork of [rclone/rclone-web](https://github.com/rclone/rclone-web),
which is released under the MIT License. Strata keeps that license notice and
rebrands the interface. The rclone project itself is MIT licensed.

## License

MIT. See [LICENSE](LICENSE).
