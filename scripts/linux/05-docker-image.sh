#!/usr/bin/env bash
# Build and test the headless Docker image (root Dockerfile) for one platform.
# Usage: 05-docker-image.sh [linux/amd64|linux/arm64] [extra docker run args for the hardened run, e.g. "-e TMPDIR=/run/cirquora"]
# Build context: `git archive HEAD` (SYNC_MODE=worktree uses the working tree). Scenarios: A) plain run as shipped; B) hardened: --read-only --cap-drop ALL, tmpfs for /run/cirquora.
. "$(dirname "$0")/common.sh"
PL="${1:-linux/amd64}"; EXTRA="${2:-}"; TAG="$P-daemon:${PL#linux/}"; N="$P-daemon-${PL#linux/}"
cleanup() { docker rm -f "$N-a" "$N-b" >/dev/null 2>&1 || true; docker volume rm "$N-da" "$N-db" >/dev/null 2>&1 || true; }
trap cleanup EXIT; cleanup
echo "== build $PL"; if [ "${SYNC_MODE:-head}" = worktree ]; then CTX=(docker build --platform "$PL" -t "$TAG" "$ROOT")
else CTX=(sh -c "git -C '$ROOT' archive HEAD | docker build --platform '$PL' -t '$TAG' -"); fi   # committed snapshot: immune to half-edited working trees
"${CTX[@]}" >/tmp/$N-build.log 2>&1 || { tail -20 /tmp/$N-build.log; exit 1; }
docker image inspect "$TAG" --format 'image: user={{.Config.User}} size={{.Size}} arch={{.Architecture}}'
health() { for i in $(seq 1 24); do s=$(docker inspect -f '{{.State.Health.Status}}' "$1" 2>/dev/null); st=$(docker inspect -f '{{.State.Status}}' "$1"); [ "$s" = healthy ] && break; [ "$st" != running ] && break; sleep 5; done; echo "health=$s state=$st"; }
echo "== A: as shipped (writable rootfs, non-root)"
docker run -d --name "$N-a" --platform "$PL" -v "$N-da:/var/lib/cirquora" "$TAG" >/dev/null
health "$N-a"; docker exec "$N-a" id; docker exec "$N-a" cirquora --socket /run/cirquora/cirquora.sock status | head -3
docker logs "$N-a" 2>&1 | tail -3 | cut -c1-200
echo "== B: --read-only --cap-drop ALL --security-opt no-new-privileges, tmpfs /run/cirquora, extra: ${EXTRA:-none}"
# shellcheck disable=SC2086
docker run -d --name "$N-b" --platform "$PL" --read-only --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 -v "$N-db:/var/lib/cirquora" $EXTRA "$TAG" >/dev/null
health "$N-b"; docker exec "$N-b" cirquora --socket /run/cirquora/cirquora.sock status 2>&1 | head -3
docker logs "$N-b" 2>&1 | tail -4 | cut -c1-200
docker exec "$N-b" sh -c 'touch /x' 2>&1 | head -1 || true
