#!/bin/sh
# Purpose: Build the Strata image on the VPS with Kiri Forge and swap it into the running stack.
# Caller: Operators on a workstation, `sh scripts/deploy-vps.sh [git-ref]`.
# Dependencies: git, ssh access to the VPS, Docker and Kiri Forge (kfg) on the VPS.
# Main functions: Ship a source archive, guard on free memory, build strata:<rev> (Cargo jobs capped, log in ~/deploy-logs), keep strata:prev, recreate, health check.
# Side effects: Retags strata:latest on the VPS (previous image at strata:prev) and recreates the strata container.
set -eu

ref=${1:-HEAD}
host=${STRATA_VPS_HOST:-vps-circleit}
min_free_mb=${STRATA_BUILD_MIN_FREE_MB:-2000}
jobs=${STRATA_CARGO_BUILD_JOBS:-2}
stack=${STRATA_VPS_STACK:-/home/circleit/developments/config-docker/orchestrator/strata}

case "$min_free_mb" in *[!0-9]*) echo 'STRATA_BUILD_MIN_FREE_MB must be a number' >&2; exit 2 ;; esac
case "$jobs" in ''|*[!0-9]*) echo 'STRATA_CARGO_BUILD_JOBS must be a number' >&2; exit 2 ;; esac
case "$stack" in /*) ;; *) echo 'STRATA_VPS_STACK must be an absolute path' >&2; exit 2 ;; esac
case "$stack" in *[!A-Za-z0-9/._-]*) echo 'STRATA_VPS_STACK has unsupported characters' >&2; exit 2 ;; esac

cd "$(git rev-parse --show-toplevel)"
rev=$(git rev-parse --short "$ref")
run() { ssh -o ControlMaster=no -o ControlPath=none -o BatchMode=yes "$host" "$@"; }

echo "shipping $rev to $host"
git archive --format=tar.gz "$ref" | run 'rm -rf "$HOME/.cache/strata-build/src" && mkdir -p "$HOME/.cache/strata-build/src" && tar -xzf - -C "$HOME/.cache/strata-build/src"'

run sh -s -- "$rev" "$min_free_mb" "$stack" "$jobs" <<'REMOTE'
set -eu
rev=$1 min_free_mb=$2 stack=$3 jobs=$4

free_mb=$(awk '/^MemAvailable:/ {print int($2 / 1024)}' /proc/meminfo)
if [ "$free_mb" -lt "$min_free_mb" ]; then
  echo "only ${free_mb} MB of memory available, need ${min_free_mb} MB. Nothing was changed." >&2
  exit 3
fi

cd "$HOME/.cache/strata-build/src"
# Capped Cargo jobs so the build never starves the other stacks on the VPS.
mkdir -p "$HOME/deploy-logs"
nice -n 10 kfg build --standalone --load --build-arg CARGO_BUILD_JOBS="$jobs" --tag "strata:$rev" . >"$HOME/deploy-logs/strata-build-$rev.log" 2>&1 \
  || { echo "build failed, see ~/deploy-logs/strata-build-$rev.log" >&2; exit 5; }
if docker image inspect strata:latest >/dev/null 2>&1; then
  docker tag strata:latest strata:prev
fi
docker tag "strata:$rev" strata:latest

cd "$stack"
docker compose up --detach --force-recreate >/dev/null 2>&1
state=starting
i=0
while [ "$i" -lt 30 ]; do
  state=$(docker inspect strata --format '{{.State.Health.Status}}' 2>/dev/null || echo missing)
  [ "$state" = healthy ] && break
  i=$((i + 1))
  sleep 2
done
echo "image strata:$rev"
echo "health $state"
if [ "$state" != healthy ]; then
  echo 'Strata did not become healthy. Restore with: docker tag strata:prev strata:latest && docker compose up -d --force-recreate' >&2
  exit 4
fi
REMOTE
