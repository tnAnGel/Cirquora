#!/usr/bin/env bash
# Live smoke test of the REAL Tor path (Arti engine). NOT run in CI.
#
# What it does (gently, once):
#   1. builds cirquora-daemon (default features, i.e. with Arti) and cirquora,
#   2. starts the daemon in a temporary data dir with a temporary IPC socket,
#   3. creates 2 loopback SOCKS5 endpoints and starts them (one shared Tor client, bootstrap once),
#   4. fetches https://check.torproject.org/api/ip once through each endpoint (socks5h: DNS via Tor),
#   5. stops everything and deletes the temporary directory.
#
# It talks to the public Tor network: a single bootstrap plus two small HTTPS requests.
# Requirements: cargo, curl, python3 (port picking / JSON), outbound internet access.
# Usage: scripts/smoke-live-tor.sh            (env: CARGO_TARGET_DIR, SMOKE_PROFILE=debug|release)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="${SMOKE_PROFILE:-debug}"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
BUILD_FLAGS=()
[ "$PROFILE" = release ] && BUILD_FLAGS+=(--release)

command -v curl >/dev/null || { echo "curl is required" >&2; exit 2; }
command -v python3 >/dev/null || { echo "python3 is required" >&2; exit 2; }

echo "== building daemon (with Arti) and CLI ($PROFILE)"
(cd "$ROOT" && cargo build ${BUILD_FLAGS[@]+"${BUILD_FLAGS[@]}"} -p cirquora-daemon -p cirquora-cli)
DAEMON="$TARGET/$PROFILE/cirquora-daemon"
CLI="$TARGET/$PROFILE/cirquora"

# Short path: Unix socket paths are limited to ~104 bytes.
TMP="$(mktemp -d /tmp/cirquora-smoke.XXXXXX)"
SOCK="$TMP/run/d.sock"
DPID=""
cleanup() {
  set +e
  if [ -n "$DPID" ] && kill -0 "$DPID" 2>/dev/null; then
    kill -TERM "$DPID" 2>/dev/null
    for _ in $(seq 1 100); do kill -0 "$DPID" 2>/dev/null || break; sleep 0.2; done
    kill -KILL "$DPID" 2>/dev/null
  fi
  rm -rf "$TMP"
  echo "== cleaned up $TMP"
}
trap cleanup EXIT

read -r P1 P2 < <(python3 - <<'PY'
import socket
s=[socket.socket() for _ in range(2)]
for x in s: x.bind(("127.0.0.1",0))
print(*[x.getsockname()[1] for x in s])
PY
)

cat > "$TMP/profile.json" <<JSON
{"schema_version":1,"proxies":[
 {"id":"$(python3 -c 'import uuid;print(uuid.uuid4())')","name":"smoke-1","listen_ip":"127.0.0.1","listen_port":$P1,"protocol":"socks5"},
 {"id":"$(python3 -c 'import uuid;print(uuid.uuid4())')","name":"smoke-2","listen_ip":"127.0.0.1","listen_port":$P2,"protocol":"socks5"}
]}
JSON

echo "== starting daemon (arti) data=$TMP/data"
CIRQUORA_DATA_DIR="$TMP/data" RUST_LOG=info \
  "$DAEMON" run --engine arti --data-dir "$TMP/data" --socket "$SOCK" >"$TMP/daemon.log" 2>&1 &
DPID=$!
for _ in $(seq 1 100); do
  "$CLI" --socket "$SOCK" status >/dev/null 2>&1 && break
  kill -0 "$DPID" 2>/dev/null || { echo "daemon died:"; cat "$TMP/daemon.log"; exit 1; }
  sleep 0.2
done

C=("$CLI" --socket "$SOCK")
"${C[@]}" config import "$TMP/profile.json"
echo "== bootstrapping Tor and starting endpoints (can take up to a few minutes)"
START=$(date +%s)
"${C[@]}" --timeout 300 start --all
echo "   endpoints serving after $(( $(date +%s) - START )) s"

rc=0
for P in "$P1" "$P2"; do
  echo "== GET https://check.torproject.org/api/ip via 127.0.0.1:$P"
  if OUT=$(curl --silent --show-error --max-time 90 --socks5-hostname "127.0.0.1:$P" \
        https://check.torproject.org/api/ip); then
    echo "   $OUT"
    echo "$OUT" | grep -q '"IsTor":true' || { echo "   NOT a Tor exit according to the check service" >&2; rc=1; }
  else
    echo "   request failed" >&2; rc=1
  fi
done

echo "== inspect"
"${C[@]}" list || true
echo "== stopping"
"${C[@]}" stop --all --yes || true
exit "$rc"
