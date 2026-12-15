#!/usr/bin/env bash
# Purpose: Validate a branch name against docs/github/02.GIT-BRANCH.md.
# Caller: .githooks/pre-commit, .githooks/pre-push, scripts/new-branch.sh.
# Dependencies: bash, git.
# Main functions: Accept develop, master, release/X.Y.Z, hotfix/X.Y.Z, STA-<3+ digits>/<type>-<kebab-description>.
# Side effects: None. Exits 1 with a hint when the name is invalid.
set -euo pipefail
branch=${1:-$(git rev-parse --abbrev-ref HEAD)}
types='feat|fix|refactor|perf|docs|test|build|ci|chore|core|style|revert'
if [[ "$branch" =~ ^(develop|master|HEAD)$ ]] \
  || [[ "$branch" =~ ^(release|hotfix)/[0-9]+\.[0-9]+\.[0-9]+$ ]] \
  || [[ "$branch" =~ ^STA-[0-9]{3,}/($types)-[a-z0-9]+(-[a-z0-9]+)*$ ]]; then
  exit 0
fi
echo "✖ Branch '$branch' does not match STA-<number>/<type>-<description>" >&2
echo "  types: ${types//|/, }    example: STA-001/feat-strata-rclone-tool" >&2
echo "  create one with: scripts/new-branch.sh feat-<description>" >&2
exit 1
