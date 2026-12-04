#!/usr/bin/env bash
# Live Arti smoke test with PREBUILT binaries (no cargo). Runs inside a clean container.
# Usage: live-smoke-bin.sh <dir containing cirquora and cirquora-daemon>
# Needs: curl, python3 (any). Talks to the public Tor network.
set -euo pipefail
BIN="${1:?dir with cirquora + cirquora-daemon}"
DAEMON="$BIN/cirquora-daemon"; CLI="$BIN/cirquora"
"$CLI" --version; "$DAEMON" --version || true
TMP="$(mktemp -d /tmp/cq-smoke.XXXXXX)"; SOCK="$TMP/run/d.sock"; DPID=""
trap 'set +e; [ -n "$DPID" ] && kill -TERM "$DPID" 2>/dev/null; sleep 1; rm -rf "$TMP"' EXIT
rport() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }
P1=$(rport); P2=$(rport)
u() { python3 -c 'import uuid;print(uuid.uuid4())'; }
cat > "$TMP/profile.json" <<JSON
{"schema_version":1,"proxies":[
 {"id":"$(u)","name":"s1","listen_ip":"127.0.0.1","listen_port":$P1,"protocol":"socks5"},
 {"id":"$(u)","name":"s2","listen_ip":"127.0.0.1","listen_port":$P2,"protocol":"socks5"}]}
JSON
CIRQUORA_DATA_DIR="$TMP/data" RUST_LOG=info "$DAEMON" run --engine arti --data-dir "$TMP/data" --socket "$SOCK" >"$TMP/daemon.log" 2>&1 &
DPID=$!
for _ in $(seq 1 100); do "$CLI" --socket "$SOCK" status >/dev/null 2>&1 && break
  kill -0 "$DPID" 2>/dev/null || { echo "daemon died:"; cat "$TMP/daemon.log"; exit 1; }; sleep 0.2; done
C=("$CLI" --socket "$SOCK")
"${C[@]}" config import "$TMP/profile.json"
S=$(date +%s); "${C[@]}" --timeout 400 start --all; echo "serving after $(( $(date +%s)-S )) s"
rc=0
for P in $P1 $P2; do
  OUT=$(curl -sS --max-time 120 --socks5-hostname 127.0.0.1:$P https://check.torproject.org/api/ip) || { echo "curl failed on $P"; rc=1; continue; }
  echo "port $P -> $OUT"; echo "$OUT" | grep -q '"IsTor":true' || rc=1
done
"${C[@]}" stop --all --yes || true
echo "SMOKE_RESULT rc=$rc"; exit $rc
