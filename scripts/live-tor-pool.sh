#!/usr/bin/env bash
# Live test of the UNIQUE-EXIT POOL over the REAL Tor network (Arti engine). NOT run in CI.
# Tor does not guarantee distinct exits; Cirquora enforces uniqueness best-effort. This measures how well:
#   A. pool of POOL_N (20) unconstrained endpoints, unique_exit on: unique IPs, rotation attempts,
#      time to converge, and that real traffic exits at the IP the daemon reports;
#   B. "New IP" on one endpoint (its IP changes, the others stay);
#   C. auto-rotation (interval 30 s = the minimum) for ~3 cycles;
#   D. pool of GEO_N (10) endpoints with strict allow=[DE] (few exits): honest uniqueness report;
#   E. graceful shutdown + leftover check + cleanup.
# Env: ENGINE (arti; mock = offline smoke test of this script), POOL_N (20), GEO_N (10), BASE_PORT (39100), AUTO_SECS (110), CARGO_TARGET_DIR, LIVE_PROFILE=debug|release.
# Uses a temp dir (deleted on exit). Results (JSON) are printed as the last block; IPs are masked to /16.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="${LIVE_PROFILE:-debug}"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
FLAGS=(); [ "$PROFILE" = release ] && FLAGS+=(--release)
command -v curl >/dev/null && command -v python3 >/dev/null || { echo "curl and python3 required" >&2; exit 2; }
(cd "$ROOT" && cargo build ${FLAGS[@]+"${FLAGS[@]}"} -p cirquora-daemon -p cirquora-cli)
export DAEMON="$TARGET/$PROFILE/cirquora-daemon" CLI="$TARGET/$PROFILE/cirquora"
export TMP="$(mktemp -d "${TMPDIR:-/tmp}/cq-pool.XXXXXX")"
export SOCK="$TMP/d.sock"
export BASE_PORT="${BASE_PORT:-39100}" POOL_N="${POOL_N:-20}" GEO_N="${GEO_N:-10}" AUTO_SECS="${AUTO_SECS:-110}"
DPID=""
cleanup() {
  set +e
  if [ -n "$DPID" ] && kill -0 "$DPID" 2>/dev/null; then
    "$CLI" --socket "$SOCK" daemon stop >/dev/null 2>&1
    for _ in $(seq 1 50); do kill -0 "$DPID" 2>/dev/null || break; sleep 0.2; done
    kill -0 "$DPID" 2>/dev/null && { echo "!! daemon did not exit gracefully, SIGKILL"; kill -KILL "$DPID"; }
  fi
  rm -rf "$TMP"; echo "== cleaned $TMP"
}
trap cleanup EXIT
RUST_LOG=info "$DAEMON" run --engine "${ENGINE:-arti}" --data-dir "$TMP/data" --socket "$SOCK" >"$TMP/daemon.log" 2>&1 &
DPID=$!; export DPID
for _ in $(seq 1 100); do "$CLI" --socket "$SOCK" status >/dev/null 2>&1 && break; sleep 0.2; done
python3 - <<'PY'
import os, json, re, subprocess, time, uuid, socket, ssl, http.client, threading
from collections import Counter

CLI, SOCK, TMP = os.environ["CLI"], os.environ["SOCK"], os.environ["TMP"]
BASE = int(os.environ["BASE_PORT"]); POOL_N = int(os.environ["POOL_N"]); GEO_N = int(os.environ["GEO_N"])
AUTO_SECS = int(os.environ["AUTO_SECS"]); DPID = int(os.environ["DPID"])
mask = lambda ip: ".".join(ip.split(".")[:2] + ["x", "x"]) if ip and "." in ip else ip
def cli(*a, timeout=400):
    return subprocess.run([CLI, "--socket", SOCK, *a], capture_output=True, text=True, timeout=timeout)
def view():
    return json.loads(cli("--json", "list").stdout)
def by_name():
    return {v["config"]["name"]: v for v in view()}
def ip_of(v): return (v["status"].get("exit") or {}).get("ip")
def rot_logs():
    r = cli("--json", "logs", "--component", "rotation", "-n", "5000")
    try: doc = json.loads(r.stdout)
    except Exception: doc = [json.loads(l) for l in r.stdout.splitlines() if l.strip().startswith("{")]
    if isinstance(doc, dict): doc = doc.get("events", [])
    return [e.get("message", "") for e in doc]
res = {"started_at": time.strftime("%Y-%m-%d %H:%M:%S %z"), "pool_n": POOL_N, "geo_n": GEO_N}

def ep(name, port, geo=None, rotation=None, unique=True):
    d = {"id": str(uuid.uuid4()), "name": name, "listen_ip": "127.0.0.1", "listen_port": port,
         "protocol": "socks5", "unique_exit": unique}
    if geo: d["overrides"] = {"geo": geo}
    if rotation: d["rotation"] = rotation
    return d
def import_eps(eps, tag):
    path = f"{TMP}/{tag}.json"
    open(path, "w").write(json.dumps({"schema_version": 1, "proxies": eps}))
    r = cli("config", "import", path); print(tag, r.stdout.strip(), r.stderr.strip())

# ---- real-traffic client (socks5h)
def socks_connect(port, host, tport, timeout=60):
    s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
    s.sendall(b"\x05\x01\x00"); assert s.recv(2) == b"\x05\x00", "socks auth"
    h = host.encode(); s.sendall(b"\x05\x01\x00\x03" + bytes([len(h)]) + h + tport.to_bytes(2, "big"))
    hdr = s.recv(4)
    if len(hdr) < 4 or hdr[1] != 0: raise OSError(f"socks reply {hdr!r}")
    n = 4 if hdr[3] == 1 else 16 if hdr[3] == 4 else 1 + s.recv(1)[0]
    need = n + 2
    while need > 0: need -= len(s.recv(need) or (_ for _ in ()).throw(OSError('short socks reply')))
    return s
def https_get(port, host, path, timeout=60):
    s = socks_connect(port, host, 443, timeout)
    t = ssl.create_default_context().wrap_socket(s, server_hostname=host)
    c = http.client.HTTPSConnection(host, timeout=timeout); c.sock = t
    c.request("GET", path, headers={"Host": host}); b = c.getresponse().read().decode().strip(); c.close(); return b
def real_ip(port):
    try: return https_get(port, "api.ipify.org", "/")
    except Exception as e: return f"ERR:{type(e).__name__}"
def real_ips(ports):
    out = {}
    def w(p): out[p] = real_ip(p)
    th = [threading.Thread(target=w, args=(p,)) for p in ports]
    [t.start() for t in th]; [t.join() for t in th]
    return out

def snapshot():
    v = view()
    ips = [ip_of(x) for x in v if ip_of(x) and x["status"]["state"] in ("ready", "healthy", "degraded")]
    return {"serving": len(ips), "distinct": len(set(ips)),
            "unique_true": sum(x["status"].get("exit_unique") is True for x in v),
            "dup": sum(x["status"].get("exit_unique") is False for x in v),
            "degraded": sum(x["status"]["state"] == "degraded" for x in v)}

def converge(label, n, timeout, quiet_secs=20):
    """Poll until all n endpoints are unique, or the picture stops changing for quiet_secs."""
    t0 = time.time(); last = None; last_change = t0; timeline = []
    while time.time() - t0 < timeout:
        s = snapshot(); key = tuple(sorted(s.items()))
        if key != last: last, last_change = key, time.time(); timeline.append({"t": round(time.time() - t0, 1), **s})
        if s["unique_true"] == n and s["serving"] == n: break
        if time.time() - last_change > quiet_secs and s["serving"] == n: break
        time.sleep(2)
    return {"secs": round(time.time() - t0, 1), "final": snapshot(), "timeline": timeline}

def attempts_from_logs():
    msgs = rot_logs(); got = []; gave_up = 0
    for m in msgs:
        mm = re.search(r"unique exit IP found after (\d+) attempt", m)
        if mm: got.append(int(mm.group(1)))
        if "no unique exit IP after" in m: gave_up += 1
    return {"converged_runs": len(got), "attempts_total": sum(got), "attempts_max": max(got, default=0),
            "gave_up_runs": gave_up, "ip_changes_logged": sum(1 for m in msgs if "exit IP changed" in m)}

# ================= A. pool of POOL_N, unique_exit on
pool = [ep(f"pool-{i}", BASE + i) for i in range(POOL_N)]
import_eps(pool, "pool")
t0 = time.time(); r = cli("--timeout", "300", "start", "--all"); res["A_start_all_secs"] = round(time.time() - t0, 1)
print("start --all:", r.returncode, r.stdout[-200:], r.stderr[-200:])
res["engine"] = json.loads(cli("--json", "status").stdout)["engine"]
a = converge("A", POOL_N, 300)
res["A_converge"] = {"secs_from_start_returned": a["secs"], "final": a["final"], "timeline": a["timeline"]}
res["A_attempts"] = attempts_from_logs()
v = by_name(); daemon_ips = {n: ip_of(x) for n, x in v.items() if n.startswith("pool-")}
real = real_ips([BASE + i for i in range(POOL_N)])
res["A_real_traffic"] = {
    "requests_ok": sum(not x.startswith("ERR") for x in real.values()),
    "real_unique": len({x for x in real.values() if not x.startswith("ERR")}),
    "matches_daemon_ip": sum(real[BASE + i] == daemon_ips.get(f"pool-{i}") for i in range(POOL_N)),
    "real_masked": [mask(real[BASE + i]) for i in range(POOL_N)]}
print("A:", json.dumps({k: res[k] for k in ("A_converge", "A_attempts", "A_real_traffic")}, indent=1)[:1500])

# ================= B. "New IP" on one endpoint
v0 = by_name(); target = "pool-3"
others = [f"pool-{i}" for i in (0, 7, 12) if i < POOL_N]
real0 = real_ips([BASE + 3] + [BASE + int(o.split("-")[1]) for o in others])
t0 = time.time(); r = cli("--json", "--timeout", "120", "rotate", target); dt = round(time.time() - t0, 1)
rot = json.loads(r.stdout)["results"][0]
v1 = by_name()
real1 = real_ips([BASE + 3] + [BASE + int(o.split("-")[1]) for o in others])
res["B_new_ip"] = {"secs": dt, "ok": rot["ok"], "attempts": rot["attempts"], "unique": rot["unique"],
    "old": mask(rot["old_ip"]), "new": mask(rot["new_ip"]), "ip_changed": rot["old_ip"] != rot["new_ip"],
    "daemon_ip_matches_result": ip_of(v1[target]) == rot["new_ip"],
    "real_traffic_changed": real0[BASE + 3] != real1[BASE + 3], "real_matches_daemon": real1[BASE + 3] == ip_of(v1[target]),
    "others_daemon_unchanged": all(ip_of(v0[o]) == ip_of(v1[o]) for o in others),
    "others_real_unchanged": all(real0[BASE + int(o.split('-')[1])] == real1[BASE + int(o.split('-')[1])] for o in others)}
print("B:", json.dumps(res["B_new_ip"]))

# ================= C. auto-rotation, 30 s interval
auto = ep("auto", BASE + 50, rotation={"interval_secs": 30, "sticky": False})
import_eps([auto], "auto"); cli("--timeout", "120", "start", "auto")
seen = []; t0 = time.time(); last = None; stamps = []
while time.time() - t0 < AUTO_SECS:
    x = by_name()["auto"]; ip = ip_of(x)
    if ip and ip != last:
        seen.append({"t": round(time.time() - t0), "ip": mask(ip)}); last = ip; stamps.append(x["status"].get("ip_changed_at"))
    time.sleep(2)
res["C_auto_rotation"] = {"interval_secs": 30, "observed_secs": AUTO_SECS, "distinct_ips_seen": len({s["ip"] for s in seen}),
    "changes": len(seen) - 1, "timeline": seen, "ip_changed_at_deltas": [b - a for a, b in zip(stamps, stamps[1:]) if a and b],
    "pool_still_unique": snapshot()}
print("C:", json.dumps(res["C_auto_rotation"]))

# ================= D. strict DE pool (few exits)
cli("--timeout", "200", "stop", "--all", "--yes")
time.sleep(3)
de = {"allow": ["DE"], "exclude": [], "strict": True}
geo = [ep(f"de-{i}", BASE + 60 + i, geo=de) for i in range(GEO_N)]
import_eps(geo, "geo")
dev_ids = [g["id"] for g in geo]
t0 = time.time(); r = cli("--timeout", "300", "start", *dev_ids); res["D_start_secs"] = round(time.time() - t0, 1)
print("start de:", r.returncode, r.stderr[-300:])
d = converge("D", GEO_N, 240, quiet_secs=45)
v = [x for x in view() if x["config"]["name"].startswith("de-")]
res["D_strict_de"] = {"secs": d["secs"], "final": d["final"], "timeline": d["timeline"],
    "countries": dict(Counter((x["status"].get("exit") or {}).get("country") for x in v)),
    "states": dict(Counter(x["status"]["state"] for x in v)),
    "degraded_last_error": next((x["status"]["last_error"] for x in v if x["status"]["state"] == "degraded"), None),
    "uniqueness_achieved": d["final"]["unique_true"] == GEO_N, "attempts": attempts_from_logs()}
print("D:", json.dumps(res["D_strict_de"])[:1200])

# ================= E. shutdown
t0 = time.time(); r = cli("daemon", "stop"); res["daemon_stop_rc"] = r.returncode
for _ in range(100):
    try: os.kill(DPID, 0); time.sleep(0.2)
    except OSError: break
res["shutdown_secs"] = round(time.time() - t0, 1)
try: os.kill(DPID, 0); res["daemon_alive_after_stop"] = True
except OSError: res["daemon_alive_after_stop"] = False
ports = [BASE + i for i in range(POOL_N)] + [BASE + 50] + [BASE + 60 + i for i in range(GEO_N)]
left = []
for p in ports:
    s = socket.socket(); s.settimeout(1)
    if s.connect_ex(("127.0.0.1", p)) == 0: left.append(p)
    s.close()
res["ports_still_listening"] = left; res["sock_exists"] = os.path.exists(SOCK)
print("RESULT_JSON", json.dumps(res, indent=1))
PY
echo "== daemon log tail"; tail -5 "$TMP/daemon.log" | cut -c1-200
pgrep -f "$TMP" >/dev/null && echo "!! processes left" || echo "== no processes left"
