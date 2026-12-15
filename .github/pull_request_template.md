# Pull Request Template

## Description

Summary of the change and the issue it fixes, with any context or dependencies.
Fixes # (issue)

## Type of change

- [ ] Bug fix (non-breaking change which fixes an issue)
- [ ] New feature (non-breaking change which adds functionality)
- [ ] Breaking change (fix or feature that would cause existing functionality not to work as expected)
- [ ] This change requires a documentation update

## How has this been tested?

Commands run and what they showed (`npm run build`, `npx biome check src` in `web/`, and any manual check against a remote).

## Checklist

- [ ] Branch is `STA-<number>/<type>-<description>`, cut from `develop`
- [ ] PR title follows Conventional Commits (`feat: ...`, `fix: ...`)
- [ ] No AI co-author lines in commits (AI use may be disclosed here instead)
- [ ] No secrets, rclone config or remote tokens in the diff, logs or screenshots
- [ ] Attribution to rclone/rclone-web (MIT) is kept in `README.md` and `LICENSE`
- [ ] I have performed a self-review of my code
- [ ] I have updated the documentation where needed
- [ ] Build and lint pass locally
