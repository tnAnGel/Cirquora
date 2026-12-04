#!/usr/bin/env bash
# Live test of 10 SOCKS5 endpoints over the REAL Tor network (Arti engine). NOT run in CI.
# Phases: (1) bootstrap + start 10 endpoints, (2) exit-IP rounds (stability/uniqueness),
# (3) 10 long-lived keep-alive TLS connections with periodic light requests,
# (4) geo policy: strict DE (country check) and strict unavailable country (must fail closed),
# (5) graceful shutdown + leftover check + cleanup.
# Env: ROUNDS (3), ROUND_GAP secs (60), HOLD_SECS (240), HOLD_PERIOD secs (15), BASE_PORT (39000),
#      CARGO_TARGET_DIR, LIVE_PROFILE=debug|release. Results (JSON) go to stdout's last block.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="${LIVE_PROFILE:-debug}"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
FLAGS=(); [ "$PROFILE" = release ] && FLAGS+=(--release)
command -v curl >/dev/null && command -v python3 >/dev/null || { echo "curl and python3 required" >&2; exit 2; }
(cd "$ROOT" && cargo build ${FLAGS[@]+"${FLAGS[@]}"} -p cirquora-daemon -p cirquora-cli)
export DAEMON="$TARGET/$PROFILE/cirquora-daemon" CLI="$TARGET/$PROFILE/cirquora"
export TMP="$(mktemp -d /tmp/cq-live.XXXXXX)"
export SOCK="$TMP/d.sock"
export BASE_PORT="${BASE_PORT:-39000}" ROUNDS="${ROUNDS:-3}" ROUND_GAP="${ROUND_GAP:-60}"
export HOLD_SECS="${HOLD_SECS:-240}" HOLD_PERIOD="${HOLD_PERIOD:-15}"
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
RUST_LOG=info "$DAEMON" run --engine arti --data-dir "$TMP/data" --socket "$SOCK" >"$TMP/daemon.log" 2>&1 &
DPID=$!; export DPID
for _ in $(seq 1 100); do "$CLI" --socket "$SOCK" status >/dev/null 2>&1 && break; sleep 0.2; done
python3 - <<'PY'
import os, json, subprocess, time, uuid, socket, ssl, http.client, threading, statistics, sys

CLI, SOCK, TMP = os.environ["CLI"], os.environ["SOCK"], os.environ["TMP"]
BASE = int(os.environ["BASE_PORT"]); ROUNDS = int(os.environ["ROUNDS"]); GAP = int(os.environ["ROUND_GAP"])
HOLD = int(os.environ["HOLD_SECS"]); PERIOD = int(os.environ["HOLD_PERIOD"]); DPID = int(os.environ["DPID"])
mask = lambda ip: ".".join(ip.split(".")[:2] + ["x", "x"]) if ip and "." in ip else ip
def cli(*a, timeout=330):
    return subprocess.run([CLI, "--socket", SOCK, *a], capture_output=True, text=True, timeout=timeout)
def view():
    return json.loads(cli("--json", "list").stdout)
res = {"started_at": time.strftime("%Y-%m-%d %H:%M:%S %z")}

# ---- phase 1: endpoints
def ep(name, port, geo=None):
    d = {"id": str(uuid.uuid4()), "name": name, "listen_ip": "127.0.0.1", "listen_port": port, "protocol": "socks5"}
    if geo: d["overrides"] = {"geo": geo}
    return d
eps = [ep(f"live-{i}", BASE + i) for i in range(10)]
open(f"{TMP}/p.json", "w").write(json.dumps({"schema_version": 1, "proxies": eps}))
r = cli("config", "import", f"{TMP}/p.json"); print(r.stdout, r.stderr)
t0 = time.time(); r = cli("--timeout", "300", "start", "--all"); res["start_all_secs"] = round(time.time() - t0, 1)
print("start --all:", r.returncode, r.stdout[-300:], r.stderr[-300:])
print("states:", [v["status"]["state"] for v in view()])
res["engine_status"] = json.loads(cli("--json", "status").stdout)["engine"]

# ---- socks5h client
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
def exit_ip(port):
    try: return https_get(port, "api.ipify.org", "/")
    except Exception as e: return f"ERR:{type(e).__name__}:{e}"

# ---- phase 2: rounds
rounds = []
for r_i in range(ROUNDS):
    if r_i: time.sleep(GAP)
    out = [None] * 10
    def w(i): out[i] = exit_ip(BASE + i)
    th = [threading.Thread(target=w, args=(i,)) for i in range(10)]
    [t.start() for t in th]; [t.join() for t in th]
    ok = [x for x in out if not x.startswith("ERR")]
    rounds.append(out)
    print(f"round {r_i+1}:", [mask(x) if not x.startswith("ERR") else x for x in out], "unique", len(set(ok)), "of", len(ok))
res["rounds_masked"] = [[mask(x) if not x.startswith("ERR") else x for x in rr] for rr in rounds]
res["unique_per_round"] = [len(set(x for x in rr if not x.startswith("ERR"))) for rr in rounds]
res["ok_per_round"] = [sum(not x.startswith("ERR") for x in rr) for rr in rounds]
res["stable_endpoints"] = sum(len({rr[i] for rr in rounds}) == 1 for i in range(10))
all_ips = [x for rr in rounds for x in rr if not x.startswith("ERR")]
res["unique_ips_all_rounds"] = len(set(all_ips))
from collections import Counter
res["duplicate_ips_round1"] = {mask(k): v for k, v in Counter(rounds[0]).items() if v > 1}

# ---- phase 3: hold
stats = [{"lat": [], "err": [], "reconnects": 0, "alive": True} for _ in range(10)]
stop = time.time() + HOLD
def hold(i):
    st = stats[i]; c = None
    def new():
        s = socks_connect(BASE + i, "api.ipify.org", 443)
        t = ssl.create_default_context().wrap_socket(s, server_hostname="api.ipify.org")
        cc = http.client.HTTPSConnection("api.ipify.org", timeout=60); cc.sock = t; return cc
    try: c = new()
    except Exception as e: st["err"].append(repr(e)); st["alive"] = False; return
    while time.time() < stop:
        t = time.time()
        try:
            c.request("GET", "/", headers={"Host": "api.ipify.org", "Connection": "keep-alive"})
            b = c.getresponse().read(); st["lat"].append((time.time() - t) * 1000)
        except Exception as e:
            st["err"].append(f"{type(e).__name__}: {e}"); st["reconnects"] += 1
            try: c = new()
            except Exception as e2: st["err"].append("reconnect failed " + repr(e2)); st["alive"] = False; return
        time.sleep(PERIOD)
    try: c.close()
    except Exception: pass
th = [threading.Thread(target=hold, args=(i,)) for i in range(10)]; [t.start() for t in th]
snaps = []
while time.time() < stop:
    time.sleep(30)
    v = view(); snaps.append({"t": round(HOLD - (stop - time.time())),
        "states": dict(Counter(x["status"]["state"] for x in v)),
        "active_connections": [x["status"]["active_connections"] for x in v]})
    print("snap", snaps[-1])
[t.join() for t in th]
lats = sorted(l for s in stats for l in s["lat"])
res["hold"] = {"secs": HOLD, "period": PERIOD, "alive_end": sum(s["alive"] for s in stats),
    "requests": len(lats), "p50_ms": round(statistics.median(lats)) if lats else None,
    "p95_ms": round(lats[int(len(lats) * .95) - 1]) if lats else None, "max_ms": round(max(lats)) if lats else None,
    "errors": [e for s in stats for e in s["err"]], "reconnects_total": sum(s["reconnects"] for s in stats),
    "snapshots": snaps}
v = view()
res["after_hold"] = [{"state": x["status"]["state"], "active": x["status"]["active_connections"], "exit_country": (x["status"].get("exit") or {}).get("country"), "last_error": x["status"]["last_error"]} for x in v]

# ---- phase 4: geo
geo = [ep("geo-de", BASE + 20, {"allow": ["DE"], "exclude": [], "strict": True}),
       ep("geo-zz", BASE + 21, {"allow": ["ZZ"], "exclude": [], "strict": True}),
       ep("geo-va", BASE + 22, {"allow": ["VA"], "exclude": [], "strict": True})]
open(f"{TMP}/g.json", "w").write(json.dumps({"schema_version": 1, "proxies": geo}))
print(cli("config", "import", f"{TMP}/g.json").stdout)
for g in geo:
    r = cli("--timeout", "120", "start", g["id"]); print("start", g["name"], r.returncode, r.stdout.strip()[-200:], r.stderr.strip()[-200:])
g = {}
for e in geo:
    t0 = time.time(); ip = exit_ip(e["listen_port"]); dt = round(time.time() - t0, 1)
    cc = None
    if not ip.startswith("ERR"):
        try: cc = https_get(BASE, "ipinfo.io", f"/{ip}/country")
        except Exception as ex: cc = f"lookup failed {ex}"
    g[e["name"]] = {"result": mask(ip) if not ip.startswith("ERR") else ip, "country_ipinfo": cc, "secs": dt}
    # fail-closed: a direct connection would have succeeded; any success from an impossible country is a bug
v = {x["config"]["name"]: x for x in view()}
for n in g: g[n]["daemon_state"] = v[n]["status"]["state"]; g[n]["daemon_exit_country"] = (v[n]["status"].get("exit") or {}).get("country"); g[n]["last_error"] = v[n]["status"]["last_error"]
res["geo"] = g

# ---- phase 5: shutdown
t0 = time.time(); r = cli("daemon", "stop"); res["daemon_stop_rc"] = r.returncode
for _ in range(100):
    try: os.kill(DPID, 0); time.sleep(0.2)
    except OSError: break
res["shutdown_secs"] = round(time.time() - t0, 1)
try: os.kill(DPID, 0); res["daemon_alive_after_stop"] = True
except OSError: res["daemon_alive_after_stop"] = False
left = []
for p in [BASE + i for i in range(10)] + [BASE + 20, BASE + 21, BASE + 22]:
    s = socket.socket(); s.settimeout(1)
    if s.connect_ex(("127.0.0.1", p)) == 0: left.append(p)
    s.close()
res["ports_still_listening"] = left
res["sock_exists"] = os.path.exists(SOCK)
print("RESULT_JSON", json.dumps(res, indent=1))
PY
echo "== daemon log tail"; tail -5 "$TMP/daemon.log" | cut -c1-200
pgrep -f "$TMP" >/dev/null && echo "!! processes left" || echo "== no processes left"
