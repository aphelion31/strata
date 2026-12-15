#!/usr/bin/env bash
# Purpose: Cut a work branch from the latest origin/develop.
# Caller: Developers and agents starting new work.
# Dependencies: bash, git, scripts/check-branch.sh.
# Main functions: Pick the next STA number, validate the name, switch to the new branch.
# Side effects: Fetches origin and creates a local branch.
#   scripts/new-branch.sh feat-rclone-remotes         -> STA-<next>/feat-rclone-remotes
#   scripts/new-branch.sh STA-002/fix-upload-retry    -> as given
set -euo pipefail
arg=${1:?usage: scripts/new-branch.sh <type>-<description> | STA-NNN/<type>-<description>}
if [[ -n "$(git status --porcelain)" ]]; then
  echo "✖ Working tree is not clean. Commit or stash first." >&2
  exit 1
fi
git fetch --prune origin
if [[ "$arg" == STA-* ]]; then
  name=$arg
else
  last=$({ git branch -a; git log -n 200 --format=%s origin/develop 2>/dev/null || true; } | grep -oE 'STA-[0-9]+' | sed 's/STA-//' | sort -n | tail -1 || true)
  next=$(printf '%03d' $(( 10#${last:-0} + 1 )))
  name="STA-$next/$arg"
fi
"$(dirname "$0")/check-branch.sh" "$name"
git switch -c "$name" origin/develop
echo "✔ On $name (from origin/develop)"
