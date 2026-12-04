#!/usr/bin/env bash
# Live uniqueness validation on REAL Tor (Arti). NOT run in CI. Small and modest by design.
# Scenarios (one daemon, run sequentially, endpoints stopped+removed between them):
#   S1 pool of POOL_N (30) unconstrained, unique_exit on
#   S2 pool of DE_N   (20) strict allow=[DE]
#   S3 pool of SMALL_N (10) strict allow=[SMALL_CC] (IS)  -> honest Degraded path
# Reports per scenario: time to all-unique / quiet, distinct IPs, degraded count, last_error, rotation-log attempts.
# (temp dir is under /tmp on purpose: unix socket paths are limited to ~100 bytes.)
# Env: BASE_PORT (42500), POOL_N, DE_N, SMALL_N, SMALL_CC, ENGINE (arti|mock), CARGO_TARGET_DIR, BIN_DIR (use prebuilt binaries),
#      OUT (json path), CONVERGE_TIMEOUT (300), QUIET (60).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
BIN_DIR="${BIN_DIR:-$TARGET/debug}"
if [ -z "${NO_BUILD:-}" ]; then (cd "$ROOT" && cargo build -p cirquora-daemon -p cirquora-cli); fi
command -v python3 >/dev/null || { echo "python3 required" >&2; exit 2; }
export DAEMON="$BIN_DIR/cirquora-daemon" CLI="$BIN_DIR/cirquora"
export TMP="$(mktemp -d "/tmp/cq-uniq.XXXXXX")" SOCK
SOCK="$TMP/d.sock"; export SOCK
export BASE_PORT="${BASE_PORT:-42500}" POOL_N="${POOL_N:-30}" DE_N="${DE_N:-20}" SMALL_N="${SMALL_N:-10}" SMALL_CC="${SMALL_CC:-IS}"
export CONVERGE_TIMEOUT="${CONVERGE_TIMEOUT:-300}" QUIET="${QUIET:-60}" OUT="${OUT:-}"
DPID=""
cleanup() {
  set +e
  if [ -n "$DPID" ] && kill -0 "$DPID" 2>/dev/null; then
    "$CLI" --socket "$SOCK" daemon stop >/dev/null 2>&1
    for _ in $(seq 1 50); do kill -0 "$DPID" 2>/dev/null || break; sleep 0.2; done
    kill -0 "$DPID" 2>/dev/null && kill -KILL "$DPID"
  fi
  rm -rf "$TMP"; echo "== cleaned $TMP"
}
trap cleanup EXIT
RUST_LOG=info "$DAEMON" run --engine "${ENGINE:-arti}" --data-dir "$TMP/data" --socket "$SOCK" >"$TMP/daemon.log" 2>&1 &
DPID=$!
for _ in $(seq 1 100); do "$CLI" --socket "$SOCK" status >/dev/null 2>&1 && break; sleep 0.2; done
python3 - <<'PY'
import os, json, re, subprocess, time, uuid
from collections import Counter
CLI, SOCK, TMP = os.environ["CLI"], os.environ["SOCK"], os.environ["TMP"]
BASE = int(os.environ["BASE_PORT"]); TO = int(os.environ["CONVERGE_TIMEOUT"]); QUIET = int(os.environ["QUIET"])
mask = lambda ip: ".".join(ip.split(".")[:2] + ["x", "x"]) if ip and "." in ip else ip
def cli(*a, timeout=400): return subprocess.run([CLI, "--socket", SOCK, *a], capture_output=True, text=True, timeout=timeout)
def view(): return json.loads(cli("--json", "list").stdout)
def ip_of(v): return (v["status"].get("exit") or {}).get("ip")
def logs():
    r = cli("--json", "logs", "--component", "rotation", "-n", "5000")
    try: doc = json.loads(r.stdout)
    except Exception: doc = [json.loads(l) for l in r.stdout.splitlines() if l.strip().startswith("{")]
    if isinstance(doc, dict): doc = doc.get("events", [])
    return [e.get("message", "") for e in doc]
def ep(name, port, geo=None):
    d = {"id": str(uuid.uuid4()), "name": name, "listen_ip": "127.0.0.1", "listen_port": port, "protocol": "socks5", "unique_exit": True}
    if geo: d["overrides"] = {"geo": geo}
    return d
def snap(ids):
    v = [x for x in view() if x["config"]["id"] in ids]
    ips = [ip_of(x) for x in v if ip_of(x) and x["status"]["state"] in ("ready", "healthy", "degraded")]
    return {"serving": len(ips), "distinct": len(set(ips)),
            "unique_true": sum(x["status"].get("exit_unique") is True for x in v),
            "dup": sum(x["status"].get("exit_unique") is False for x in v),
            "degraded": sum(x["status"]["state"] == "degraded" for x in v)}, v
def scenario(tag, n, port0, geo, quiet=QUIET):
    eps = [ep(f"{tag}-{i}", port0 + i, geo) for i in range(n)]; ids = {e["id"] for e in eps}
    p = f"{TMP}/{tag}.json"; open(p, "w").write(json.dumps({"schema_version": 1, "proxies": eps})); cli("config", "import", p)
    log0 = len(logs()); t0 = time.time()
    r = cli("--timeout", "300", "start", *[e["id"] for e in eps]); t_start = round(time.time() - t0, 1)
    last = None; lc = time.time(); tl = []; t_all_unique = None
    while time.time() - t0 < TO:
        s, v = snap(ids); key = tuple(sorted(s.items()))
        if key != last: last, lc = key, time.time(); tl.append({"t": round(time.time() - t0, 1), **s})
        if s["unique_true"] == n and s["serving"] == n: t_all_unique = round(time.time() - t0, 1); break
        if time.time() - lc > quiet and s["serving"] >= max(1, n - 2): break
        time.sleep(2)
    s, v = snap(ids)
    new = logs()[log0:] if len(logs()) >= log0 else logs()
    found = [int(m.group(1)) for x in new if (m := re.search(r"unique exit IP found after (\d+) attempt", x))]
    res = {"n": n, "geo": geo, "start_cmd_secs": t_start, "secs_total": round(time.time() - t0, 1), "t_all_unique": t_all_unique,
           "final": s, "countries": dict(Counter((x["status"].get("exit") or {}).get("country") for x in v)),
           "states": dict(Counter(x["status"]["state"] for x in v)),
           "last_errors": dict(Counter(x["status"].get("last_error") for x in v if x["status"].get("last_error"))),
           "converged_runs": len(found), "attempts_total_converged": sum(found), "attempts_max": max(found, default=0),
           "gave_up_runs": sum("no unique exit IP after" in x for x in new), "timeline": tl[-12:],
           "masked_ips": sorted({mask(ip_of(x)) for x in v if ip_of(x)})[:60]}
    print(tag, json.dumps({k: res[k] for k in res if k not in ("timeline", "masked_ips")}), flush=True)
    cli("--timeout", "200", "stop", "--all", "--yes"); time.sleep(2)
    return res
R = {"started_at": time.strftime("%Y-%m-%d %H:%M:%S %z")}
R["engine"] = json.loads(cli("--json", "status").stdout).get("engine")
R["S1_unconstrained"] = scenario("s1", int(os.environ["POOL_N"]), BASE, None)
R["S2_strict_DE"] = scenario("s2", int(os.environ["DE_N"]), BASE + 100, {"allow": ["DE"], "exclude": [], "strict": True}, quiet=90)
cc = os.environ["SMALL_CC"]
R["S3_strict_" + cc] = scenario("s3", int(os.environ["SMALL_N"]), BASE + 200, {"allow": [cc], "exclude": [], "strict": True}, quiet=90)
print("RESULT_JSON", json.dumps(R, indent=1))
if os.environ.get("OUT"): open(os.environ["OUT"], "w").write(json.dumps(R, indent=1))
PY
echo "== daemon log tail"; tail -3 "$TMP/daemon.log" | cut -c1-200
