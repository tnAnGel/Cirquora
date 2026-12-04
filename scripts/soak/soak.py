#!/usr/bin/env python3
"""Cirquora capacity ramp + soak harness over the REAL Tor network (Arti engine). Python 3 stdlib only.

Phases (see scripts/soak/soak.sh for the one-command wrapper):
  1. capacity ramp  (--steps 10,25,50[,100]): endpoints are added incrementally; per step it measures
     start time, time-to-all-healthy, unique-exit convergence, daemon RSS/fds/threads and a light
     request round through every endpoint (success rate, latency p50/p95).
  2. soak (--minutes N | --hours H): the first 50 endpoints (or --soak-endpoints) run with periodic light
     requests, periodic "New IP" rotations, and ONE injected outage (IPC engine_stop, wait, engine_start,
     start --all) at the middle of the soak; recovery is timed.
Every 5 s the daemon's RSS / fds / threads / CPU are sampled (ps + lsof). Raw CSVs and summary.json/md
are written to --out. The daemon runs from a private temp dir that is deleted on exit.
Be gentle on the public Tor network: traffic is light by design (a handful of requests per minute).
"""
import argparse, csv, json, os, random, shutil, signal, socket, ssl, statistics, subprocess, sys
import tempfile, threading, time, uuid, http.client
from concurrent.futures import ThreadPoolExecutor

T_START = time.time()
LOCK = threading.Lock()


# ----------------------------------------------------------------------------- helpers
def now(): return time.time()
def mask(ip): return ".".join(ip.split(".")[:2] + ["x", "x"]) if ip and "." in ip else ip
def pct(xs, p):
    xs = sorted(xs)
    if not xs: return None
    k = (len(xs) - 1) * p / 100.0; f = int(k); c = min(f + 1, len(xs) - 1)
    return round(xs[f] + (xs[c] - xs[f]) * (k - f), 1)

def slope(points):
    """Least squares slope of y over x (x in hours). Returns (slope, n) or (None, n)."""
    n = len(points)
    if n < 3: return None, n
    mx = sum(p[0] for p in points) / n; my = sum(p[1] for p in points) / n
    den = sum((p[0] - mx) ** 2 for p in points)
    if den == 0: return None, n
    return sum((p[0] - mx) * (p[1] - my) for p in points) / den, n


class Progress:
    def __init__(self): self.pct = 0.0; self.label = ""; self.last = 0; self.tty = sys.stderr.isatty()
    def set(self, pct, label=None):
        self.pct = max(0.0, min(100.0, pct)); self.label = label or self.label; self.draw()
    def draw(self, force=False):
        t = now()
        if not force and t - self.last < (0.5 if self.tty else 30): return
        self.last = t; w = 28; fill = int(w * self.pct / 100)
        el = int(t - T_START); bar = "#" * fill + "." * (w - fill)
        line = f"[{bar}] {self.pct:5.1f}%  {el // 3600:d}:{el % 3600 // 60:02d}:{el % 60:02d}  {self.label}"
        if self.tty: sys.stderr.write("\r\x1b[K" + line); sys.stderr.flush()
        else: sys.stderr.write(line + "\n"); sys.stderr.flush()
    def log(self, msg):
        if self.tty: sys.stderr.write("\r\x1b[K")
        sys.stderr.write(msg + "\n"); sys.stderr.flush(); self.draw(True)

PROG = Progress()


# ----------------------------------------------------------------------------- daemon control
class Daemon:
    def __init__(self, a):
        self.a = a
        self.tmp = tempfile.mkdtemp(prefix="cq-soak.", dir=os.environ.get("TMPDIR", "/tmp"))
        self.sock = os.path.join(self.tmp, "d.sock")
        self.proc = None
    def start(self):
        env = dict(os.environ, RUST_LOG=self.a.rust_log)
        self.log = open(os.path.join(self.tmp, "daemon.log"), "wb")
        self.proc = subprocess.Popen([self.a.daemon, "run", "--engine", self.a.engine, "--data-dir",
                                      os.path.join(self.tmp, "data"), "--socket", self.sock],
                                     stdout=self.log, stderr=subprocess.STDOUT, env=env)
        for _ in range(150):
            if self.proc.poll() is not None: raise SystemExit("daemon exited early:\n" + self.tail())
            if self.cli("status", timeout=10).returncode == 0: return
            time.sleep(0.2)
        raise SystemExit("daemon did not come up")
    def tail(self):
        try: return open(os.path.join(self.tmp, "daemon.log"), errors="replace").read()[-1500:]
        except Exception: return ""
    def cli(self, *args, timeout=400):
        return subprocess.run([self.a.cli, "--socket", self.sock, *args], capture_output=True, text=True, timeout=timeout)
    def ipc(self, method, params=None, timeout=300):
        """One newline-delimited JSON request over the unix socket (fresh connection each time)."""
        s = socket.socket(socket.AF_UNIX); s.settimeout(timeout); s.connect(self.sock)
        try:
            req = {"id": 1, "protocol_version": 1, "method": method}
            if params is not None: req["params"] = params
            s.sendall((json.dumps(req) + "\n").encode()); f = s.makefile("r")
            while True:
                line = f.readline()
                if not line: raise OSError("ipc closed")
                fr = json.loads(line)
                if fr.get("id") == 1: return fr
        finally: s.close()
    def view(self):
        fr = self.ipc("list_proxies", timeout=30)
        return fr.get("result") or []
    def stop(self):
        if self.proc and self.proc.poll() is None:
            try: self.cli("daemon", "stop", timeout=30)
            except Exception: pass
            for _ in range(100):
                if self.proc.poll() is not None: break
                time.sleep(0.2)
            if self.proc.poll() is None: self.proc.kill(); PROG.log("!! daemon did not stop gracefully: SIGKILL")
    def cleanup(self):
        self.stop(); shutil.rmtree(self.tmp, ignore_errors=True)


# ----------------------------------------------------------------------------- sampler
class Sampler(threading.Thread):
    def __init__(self, pid, path, period=5):
        super().__init__(daemon=True); self.pid, self.period = pid, period; self.stop_ev = threading.Event()
        self.rows = []; self.phase = "init"; self.f = open(path, "w", newline=""); self.w = csv.writer(self.f)
        self.w.writerow(["t_unix", "elapsed_s", "phase", "rss_kib", "fds", "threads", "cpu_pct"])
    def sample(self):
        try:
            o = subprocess.run(["ps", "-o", "rss=,%cpu=", "-p", str(self.pid)], capture_output=True, text=True).stdout.split()
            rss, cpu = int(o[0]), float(o[1])
            th = max(0, subprocess.run(["ps", "-M", "-p", str(self.pid)], capture_output=True, text=True).stdout.count("\n") - 1)
            fds = max(0, subprocess.run(["lsof", "-n", "-P", "-p", str(self.pid)], capture_output=True, text=True).stdout.count("\n") - 1)
        except Exception:
            return
        r = (round(now(), 1), round(now() - T_START, 1), self.phase, rss, fds, th, cpu)
        with LOCK: self.rows.append(r); self.w.writerow(r); self.f.flush()
    def run(self):
        while not self.stop_ev.is_set():
            self.sample(); self.stop_ev.wait(self.period)
    def last(self):
        with LOCK: return self.rows[-1] if self.rows else None
    def close(self): self.stop_ev.set(); self.join(timeout=15); self.f.close()


# ----------------------------------------------------------------------------- traffic client (socks5h)
def socks_connect(port, host, tport, timeout):
    s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
    try:
        s.sendall(b"\x05\x01\x00")
        if s.recv(2) != b"\x05\x00": raise OSError("socks auth")
        h = host.encode(); s.sendall(b"\x05\x01\x00\x03" + bytes([len(h)]) + h + tport.to_bytes(2, "big"))
        hdr = s.recv(4)
        if len(hdr) < 4 or hdr[1] != 0: raise OSError(f"socks reply {hdr!r}")
        n = 4 if hdr[3] == 1 else 16 if hdr[3] == 4 else 1 + s.recv(1)[0]
        need = n + 2
        while need > 0:
            d = s.recv(need)
            if not d: raise OSError("short socks reply")
            need -= len(d)
        return s
    except Exception: s.close(); raise

def fetch_ip(port, timeout=45):
    """Returns (ok, ms, ip_or_error). HTTPS GET of api.ipify.org through the endpoint (socks5h)."""
    t0 = now()
    try:
        s = socks_connect(port, "api.ipify.org", 443, timeout)
        t = ssl.create_default_context().wrap_socket(s, server_hostname="api.ipify.org")
        c = http.client.HTTPSConnection("api.ipify.org", timeout=timeout); c.sock = t
        c.request("GET", "/", headers={"Host": "api.ipify.org"}); r = c.getresponse(); b = r.read().decode().strip(); c.close()
        if r.status != 200: raise OSError(f"http {r.status}")
        return True, round((now() - t0) * 1000), b
    except Exception as e:
        return False, round((now() - t0) * 1000), f"{type(e).__name__}"


class Recorder:
    def __init__(self, path):
        self.f = open(path, "w", newline=""); self.w = csv.writer(self.f)
        self.w.writerow(["t_unix", "elapsed_s", "phase", "port", "ok", "ms", "detail"]); self.rows = []
    def round(self, phase, ports, workers=10, expect=None):
        out = []
        with ThreadPoolExecutor(max_workers=workers) as ex:
            for p, r in zip(ports, ex.map(fetch_ip, ports)):
                row = (round(now(), 1), round(now() - T_START, 1), phase, p, int(r[0]), r[1], mask(r[2]) if r[0] else r[2])
                out.append((p,) + r)
                with LOCK: self.rows.append(row); self.w.writerow(row)
        with LOCK: self.f.flush()
        return out
    def stats(self, phase=None, since=0):
        rs = [r for r in self.rows if (phase is None or r[2] == phase) and r[0] >= since]
        ok = [r[5] for r in rs if r[4]]
        return {"requests": len(rs), "ok": len(ok), "success_pct": round(100 * len(ok) / len(rs), 1) if rs else None,
                "p50_ms": pct(ok, 50), "p95_ms": pct(ok, 95), "max_ms": max(ok) if ok else None}
    def close(self): self.f.close()


# ----------------------------------------------------------------------------- state helpers
SERVING = ("ready", "healthy", "degraded")
def summarize(view):
    st = {}
    for v in view: st[v["status"]["state"]] = st.get(v["status"]["state"], 0) + 1
    ips = [(v["status"].get("exit") or {}).get("ip") for v in view if v["status"]["state"] in SERVING]
    ips = [i for i in ips if i]
    return {"n": len(view), "states": st, "healthy": st.get("healthy", 0), "serving": len(ips),
            "distinct": len(set(ips)), "unique_true": sum(v["status"].get("exit_unique") is True and v["status"]["state"] in SERVING for v in view),
            "dup": sum(v["status"].get("exit_unique") is False for v in view)}

def mkep(name, port):
    return {"id": str(uuid.uuid4()), "name": name, "listen_ip": "127.0.0.1", "listen_port": port,
            "protocol": "socks5", "unique_exit": True}


# ----------------------------------------------------------------------------- main run
def run(a, d, smp, rec):
    res = {"started_at": time.strftime("%Y-%m-%d %H:%M:%S %z"), "args": {k: v for k, v in vars(a).items() if k not in ("daemon", "cli")}}
    ver = d.cli("--json", "version")
    try: res["versions"] = json.loads(ver.stdout)
    except Exception: res["versions"] = ver.stdout.strip()
    # limits
    need = max(a.steps_list + [a.soak_endpoints]) + 5
    lim = d.cli("config", "get", "limits.max_endpoints").stdout.strip()
    try:
        if int(lim) < need: d.cli("config", "set", "limits.max_endpoints", str(need))
    except ValueError: pass

    eps = []; csv_steps = []
    plan_total = (len(a.steps_list) * 6 if not a.skip_capacity else 0) + (a.soak_secs / 60.0 if not a.skip_soak else 0) + 1
    done_units = [0.0]
    def prog(units, label): done_units[0] += units; PROG.set(100 * done_units[0] / plan_total, label)

    def import_all(new):
        path = os.path.join(d.tmp, "import.json"); eps.extend(new)
        open(path, "w").write(json.dumps({"schema_version": 1, "proxies": new}))  # import MERGES; only new ids
        r = d.cli("config", "import", path)
        n = len(d.view())
        if r.returncode not in (0, 10) or n < len(eps):
            raise SystemExit(f"import failed rc={r.returncode} have {n} want {len(eps)}: {r.stdout.strip()[:300]} {r.stderr.strip()[:300]}")

    def start_chunked(names, chunk=24):
        """`cirquora start` pipelines one IPC request per endpoint on ONE connection; the daemon caps that at 32 in flight
        (max_inflight_per_conn) and answers 'overloaded' beyond it (bug, see docs/soak-results.md), so start in chunks."""
        rc, t0 = 0, now()
        for i in range(0, len(names), chunk):
            r = d.cli("--timeout", "900", "start", *names[i:i + chunk], timeout=950); rc = rc or r.returncode
        return rc, round(now() - t0, 1)

    def converge(n, timeout, quiet=45):
        t0 = now(); last = None; last_change = t0
        while now() - t0 < timeout:
            s = summarize(d.view()); key = (s["distinct"], s["unique_true"], s["healthy"], s["serving"])
            if key != last: last, last_change = key, now()
            if s["unique_true"] >= n and s["healthy"] >= n: break
            if now() - last_change > quiet and s["serving"] >= n: break
            time.sleep(2)
        return round(now() - t0, 1), summarize(d.view())

    def wait_healthy(n, timeout):
        t0 = now()
        while now() - t0 < timeout:
            if summarize(d.view())["healthy"] >= n: return round(now() - t0, 1)
            time.sleep(2)
        return None

    # ---- 1. capacity ramp
    res["capacity"] = []
    if not a.skip_capacity:
        for step in a.steps_list:
            smp.phase = f"capacity-{step}"
            prev = len(eps)
            new = [mkep(f"ep-{i}", a.base_port + i) for i in range(prev, step)]
            import_all(new)
            PROG.set(PROG.pct, f"capacity {step}: starting {len(new)} new endpoints")
            t0 = now(); rc0, start_s = start_chunked([e["name"] for e in new])
            r = type("R", (), {"returncode": rc0, "stdout": "", "stderr": ""})
            ph = wait_healthy(step, 300)
            conv_s, s = converge(step, 300)
            conv_total = round(now() - t0, 1)  # start command issued -> all unique
            time.sleep(10)  # let the sampler see the settled state
            ports = [a.base_port + i for i in range(step)]
            t1 = now(); out = rec.round(f"capacity-{step}", ports, workers=10)
            for _ in range(a.cap_rounds - 1): out += rec.round(f"capacity-{step}", ports, workers=10)
            q = rec.stats(f"capacity-{step}", since=t1)
            real = {}
            for p, ok, ms, ip in out:
                if ok: real[p] = ip
            smp_last = smp.last() or (0, 0, "", 0, 0, 0, 0)
            row = {"endpoints": step, "added": len(new), "start_cmd_secs": start_s, "start_rc": r.returncode, "start_msg": ((r.stdout + r.stderr).strip()[-400:] if r.returncode else ""),
                   "to_all_healthy_secs": ph, "unique_converge_secs": conv_total, "healthy": s["healthy"],
                   "states": s["states"], "distinct_exit_ips": s["distinct"], "unique_true": s["unique_true"], "dup": s["dup"],
                   "traffic_distinct_ips": len(set(real.values())), "rss_mib": round(smp_last[3] / 1024, 1),
                   "fds": smp_last[4], "threads": smp_last[5], "cpu_pct": smp_last[6], **q}
            res["capacity"].append(row); csv_steps.append(row)
            PROG.log(f"capacity {step}: start {start_s}s, healthy {ph}s, unique {s['unique_true']}/{step} in {conv_s}s, "
                     f"ok {q['success_pct']}% p50 {q['p50_ms']} p95 {q['p95_ms']} ms, RSS {row['rss_mib']} MiB fds {row['fds']}")
            prog(6, f"capacity {step} done")
            healthy_frac = s["healthy"] / max(1, step)
            if healthy_frac < 0.9 or (q["success_pct"] or 0) < 85:
                PROG.log(f"!! step {step} unhealthy (healthy {healthy_frac:.0%}, success {q['success_pct']}%): stopping the ramp"); break
        with open(os.path.join(a.out, "capacity.csv"), "w", newline="") as f:
            if csv_steps:
                w = csv.DictWriter(f, fieldnames=list(csv_steps[0].keys())); w.writeheader()
                for r in csv_steps: w.writerow({k: json.dumps(v) if isinstance(v, dict) else v for k, v in r.items()})

    # ---- 2. soak
    res["soak"] = None
    if not a.skip_soak:
        smp.phase = "soak"
        n = a.soak_endpoints
        if len(eps) < n:
            new = [mkep(f"ep-{i}", a.base_port + i) for i in range(len(eps), n)]
            import_all(new)
        names = [e["name"] for e in eps[:n]]
        extra = [e["name"] for e in eps[n:]]
        if extra:  # a start still queued behind max_parallel_starts can outlive the first stop: repeat until quiet
            for _ in range(3):
                d.cli("--timeout", "300", "stop", *extra, timeout=320); time.sleep(5)
        start_chunked(names)
        wait_healthy(n, 300); converge(n, 300)
        soak = {"endpoints": n, "planned_secs": a.soak_secs}
        events, rotations, outage = [], [], None
        prev_state = {}; bad_since = {}; stuck = {}
        ports = {e["name"]: a.base_port + int(e["name"].split("-")[1]) for e in eps[:n]}
        t_soak = now(); t_end = t_soak + a.soak_secs
        t_out = t_soak + a.soak_secs * a.outage_at if a.outage else None
        nxt_req = nxt_rot = t_soak + 5; nxt_poll = t_soak; nxt_cd = t_soak
        sc = open(os.path.join(a.out, "status.csv"), "w", newline=""); sw = csv.writer(sc)
        sw.writerow(["t_unix", "elapsed_s", "healthy", "ready", "degraded", "failed", "stopped", "other", "distinct_ips", "unique_true", "dup", "active_conns"])
        rr = 0; rrng = random.Random(7)
        outage_done = False
        while now() < t_end:
            t = now()
            if t >= nxt_poll:
                nxt_poll = t + 30
                try: v = d.view()
                except Exception as e: events.append({"t": round(t - t_soak), "ev": f"list failed: {e}"}); v = []
                s = summarize(v); st = s["states"]
                sw.writerow([round(t, 1), round(t - T_START, 1), st.get("healthy", 0), st.get("ready", 0), st.get("degraded", 0),
                             st.get("failed", 0), st.get("stopped", 0),
                             s["n"] - sum(st.get(k, 0) for k in ("healthy", "ready", "degraded", "failed", "stopped")),
                             s["distinct"], s["unique_true"], s["dup"], sum(x["status"].get("active_connections", 0) for x in v)]); sc.flush()
                for x in v:
                    nm, state = x["config"]["name"], x["status"]["state"]
                    if prev_state.get(nm) not in (None, state):
                        events.append({"t": round(t - t_soak), "ep": nm, "from": prev_state[nm], "to": state, "err": x["status"].get("last_error")})
                    prev_state[nm] = state
                    if state != "healthy":
                        bad_since.setdefault(nm, t)
                        if t - bad_since[nm] > 300 and not (outage and outage.get("in_progress")):
                            stuck[nm] = {"state": state, "since_s": round(bad_since[nm] - t_soak), "err": x["status"].get("last_error")}
                    else: bad_since.pop(nm, None)
            if t >= nxt_req:
                nxt_req = t + a.req_every
                pick = [ports[names[(rr + i) % n]] for i in range(min(a.req_batch, n))]; rr = (rr + a.req_batch) % n
                rec.round("soak", pick, workers=min(5, len(pick)))
            if t >= nxt_rot and a.rot_every > 0:
                nxt_rot = t + a.rot_every
                tg = rrng.sample(names, min(a.rot_batch, n))
                t0 = now(); r = d.cli("--json", "--timeout", "180", "rotate", *tg, timeout=200)
                try: rs = json.loads(r.stdout).get("results", [])
                except Exception: rs = []
                rotations.append({"t": round(t0 - t_soak), "targets": tg, "secs": round(now() - t0, 1), "rc": r.returncode,
                                  "ok": sum(1 for x in rs if x.get("ok")), "changed": sum(1 for x in rs if x.get("old_ip") != x.get("new_ip")),
                                  "unique": sum(1 for x in rs if x.get("unique")), "attempts": [x.get("attempts") for x in rs]})
            if t_out and not outage_done and t >= t_out:
                outage_done = True; PROG.log("== injecting outage: engine_stop")
                outage = {"at_s": round(t - t_soak), "in_progress": True}
                t0 = now(); fr = d.ipc("engine_stop", timeout=200); outage["engine_stop_secs"] = round(now() - t0, 1); outage["engine_stop_err"] = fr.get("error")
                time.sleep(2)
                during = rec.round("outage", [ports[x] for x in names[:5]], workers=5)
                outage["requests_during_outage_ok"] = sum(1 for o in during if o[1]); outage["requests_during_outage"] = len(during)
                time.sleep(max(0, a.outage_secs - (now() - t0)))
                t1 = now(); fr = d.ipc("engine_start", timeout=300)
                outage["engine_start_secs"] = round(now() - t1, 1); outage["engine_start_err"] = fr.get("error")
                outage["engine_state"] = (fr.get("result") or {}).get("state")
                rc0, secs0 = start_chunked(names)
                outage["start_all_rc"] = rc0; outage["start_all_secs"] = secs0
                h = wait_healthy(n, 600)
                outage["recovery_to_all_healthy_secs"] = None if h is None else round(now() - t1, 1)
                cs, s = converge(n, 300)
                outage["unique_after_recovery"] = f"{s['unique_true']}/{n}"; outage["healthy_after"] = s["healthy"]
                after = rec.round("post-outage", [ports[x] for x in names[:10]], workers=5)
                outage["requests_after_ok"] = sum(1 for o in after if o[1]); outage["requests_after"] = len(after)
                outage["in_progress"] = False; bad_since.clear()
                PROG.log(f"== outage recovered: engine_start {outage['engine_start_secs']}s, all healthy after {outage['recovery_to_all_healthy_secs']}s")
            smp_last = smp.last()
            PROG.set(100 * (done_units[0] + (now() - t_soak) / 60.0) / plan_total,
                     f"soak {int(now() - t_soak) // 60}/{int(a.soak_secs // 60)} min  RSS {round(smp_last[3] / 1024) if smp_last else '?'} MiB fds {smp_last[4] if smp_last else '?'}")
            time.sleep(1)
        sc.close()
        soak.update({"rotations": rotations, "outage": outage, "state_events": events[-200:], "stuck_over_5min": stuck,
                     "final": summarize(d.view()), "traffic": rec.stats("soak")})
        res["soak"] = soak
        # slopes
        with LOCK: rows = [r for r in smp.rows if r[2] == "soak"]
        t0s = t_soak; warm = min(600, a.soak_secs * 0.15)
        def fit(rs, col):
            return slope([((r[0] - t0s) / 3600.0, r[col] / (1024.0 if col == 3 else 1)) for r in rs])
        segs = {"all_after_warmup": [r for r in rows if r[0] - t0s >= warm]}
        if outage:
            ot = t0s + outage["at_s"]
            segs["before_outage_after_warmup"] = [r for r in rows if warm <= r[0] - t0s < outage["at_s"]]
            rec_end = ot + (outage.get("recovery_to_all_healthy_secs") or 0) + 120
            segs["after_outage_recovery"] = [r for r in rows if r[0] >= rec_end]
        sl = {}
        for k, rs in segs.items():
            m, nn = fit(rs, 3); f, _ = fit(rs, 4); th, _ = fit(rs, 5)
            sl[k] = {"samples": nn, "rss_mib_per_hour": None if m is None else round(m, 2), "fds_per_hour": None if f is None else round(f, 2),
                     "threads_per_hour": None if th is None else round(th, 2)}
        if rows:
            res["soak"]["rss_mib"] = {"first": round(rows[0][3] / 1024, 1), "min": round(min(r[3] for r in rows) / 1024, 1),
                                      "max": round(max(r[3] for r in rows) / 1024, 1), "last": round(rows[-1][3] / 1024, 1)}
            res["soak"]["fds"] = {"first": rows[0][4], "min": min(r[4] for r in rows), "max": max(r[4] for r in rows), "last": rows[-1][4]}
            res["soak"]["threads"] = {"min": min(r[5] for r in rows), "max": max(r[5] for r in rows), "last": rows[-1][5]}
        res["soak"]["slopes"] = sl

    # ---- activity log errors/warnings
    smp.phase = "final"
    logs = {}
    for lvl in ("error", "warn"):
        r = d.cli("--json", "logs", "--level", lvl, "-n", "5000")
        try: doc = json.loads(r.stdout)
        except Exception: doc = [json.loads(l) for l in r.stdout.splitlines() if l.strip().startswith("{")]
        if isinstance(doc, dict): doc = doc.get("events", doc.get("entries", []))
        lv = [e for e in doc if str(e.get("level", "")).lower() == lvl] if lvl == "error" else \
             [e for e in doc if str(e.get("level", "")).lower() == "warn"]
        msgs = {}
        for e in lv:
            k = f"{e.get('component')}: {str(e.get('message'))[:140]}"
            # collapse digits/ips so repeats group together
            import re; k = re.sub(r"\d+(\.\d+){3}", "<ip>", re.sub(r"\b[0-9a-f]{8}-[0-9a-f-]{27}\b", "<id>", k))
            msgs[k] = msgs.get(k, 0) + 1
        logs[lvl] = {"count": len(lv), "top": sorted(msgs.items(), key=lambda x: -x[1])[:12]}
    res["activity_log"] = logs
    return res


def render_md(res, a):
    L = [f"## Run {res['started_at']}", ""]
    for r in res.get("capacity", []):
        pass
    if res.get("capacity"):
        L += ["### Capacity ramp", "", "| Endpoints | start cmd (s) | all healthy (s) | unique exits | start to all unique (s) | req ok % | p50 / p95 (ms) | RSS (MiB) | fds | threads | CPU % |", "|---|---|---|---|---|---|---|---|---|---|---|"]
        for r in res["capacity"]:
            L.append(f"| {r['endpoints']} (+{r['added']}) | {r['start_cmd_secs']} | {r['to_all_healthy_secs']} | {r['unique_true']}/{r['endpoints']} (distinct IPs {r['distinct_exit_ips']}) | {r['unique_converge_secs']} | {r['success_pct']} ({r['ok']}/{r['requests']}) | {r['p50_ms']} / {r['p95_ms']} | {r['rss_mib']} | {r['fds']} | {r['threads']} | {r['cpu_pct']} |")
        L.append("")
    s = res.get("soak")
    if s:
        L += [f"### Soak ({s['endpoints']} endpoints, {a.soak_secs / 60:.0f} min)", ""]
        L += [f"* RSS MiB first/min/max/last: {s.get('rss_mib')}; fds: {s.get('fds')}; threads: {s.get('threads')}", f"* Traffic: {s['traffic']}", f"* Final: {s['final']}"]
        for k, v in s["slopes"].items(): L.append(f"* Slope [{k}]: {v}")
        L += [f"* Rotations: {len(s['rotations'])} batches, ok {sum(r['ok'] for r in s['rotations'])}, ip changed {sum(r['changed'] for r in s['rotations'])}, median {statistics.median([r['secs'] for r in s['rotations']]) if s['rotations'] else None}s",
              f"* Outage: {s['outage']}", f"* Endpoints stuck non-healthy > 5 min: {s['stuck_over_5min'] or 'none'}"]
    L.append(f"* Activity log: {res['activity_log']}")
    return "\n".join(L) + "\n"


def main():
    root = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
    tgt = os.environ.get("CARGO_TARGET_DIR", os.path.join(root, "target")); prof = os.environ.get("LIVE_PROFILE", "release")
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--daemon", default=os.path.join(tgt, prof, "cirquora-daemon")); p.add_argument("--cli", default=os.path.join(tgt, prof, "cirquora"))
    p.add_argument("--engine", default="arti"); p.add_argument("--rust-log", default="info")
    p.add_argument("--steps", default="10,25,50,100", help="capacity ramp steps (100 only runs if every earlier step is healthy)")
    p.add_argument("--cap-rounds", type=int, default=3, help="request rounds through every endpoint per step")
    p.add_argument("--minutes", type=float, default=60); p.add_argument("--hours", type=float, default=None)
    p.add_argument("--soak-endpoints", type=int, default=50)
    p.add_argument("--skip-capacity", action="store_true"); p.add_argument("--skip-soak", action="store_true")
    p.add_argument("--base-port", type=int, default=41100)
    p.add_argument("--req-every", type=float, default=60, help="seconds between soak request batches")
    p.add_argument("--req-batch", type=int, default=5, help="endpoints per request batch (round robin)")
    p.add_argument("--rot-every", type=float, default=600, help="seconds between New-IP batches (0 = off)")
    p.add_argument("--rot-batch", type=int, default=2)
    p.add_argument("--no-outage", dest="outage", action="store_false"); p.add_argument("--outage-at", type=float, default=0.5, help="fraction of the soak")
    p.add_argument("--outage-secs", type=float, default=60)
    p.add_argument("--dry-run", action="store_true", help="print the plan for the requested duration, then run only a ~1 min smoke (5 endpoints, no capacity ramp, one rotation, short outage) to prove the flags work")
    p.add_argument("--out", default=None, help="results dir (default scripts/soak/results/<timestamp>)")
    a = p.parse_args()
    a.steps_list = [int(x) for x in a.steps.split(",") if x]
    a.soak_secs = (a.hours * 3600 if a.hours else a.minutes * 60)
    if a.dry_run:
        full = a.soak_secs
        print(f"DRY RUN: requested soak {full / 3600:.2f} h = {int(full // max(a.req_every, 1))} request batches, "
              f"{int(full // a.rot_every) if a.rot_every > 0 else 0} New-IP rounds, 1 outage at {a.outage_at:.0%}, "
              f"~{int(full // 5)} RSS/fd samples; running a 1 min smoke instead", file=sys.stderr)
        a.skip_capacity = True; a.soak_endpoints = 5; a.soak_secs = 60; a.req_every = 10; a.req_batch = 3
        a.rot_every = 20; a.outage_secs = 5; a.steps_list = [5]
    a.out = a.out or os.path.join(root, "scripts", "soak", "results", time.strftime("%Y%m%d-%H%M%S"))
    os.makedirs(a.out, exist_ok=True)
    for b in (a.daemon, a.cli):
        if not os.access(b, os.X_OK): raise SystemExit(f"binary not found: {b} (build with scripts/soak/soak.sh)")
    # private copies so a concurrent rebuild cannot replace the binaries mid-run
    d = Daemon(a); a.daemon = shutil.copy2(a.daemon, os.path.join(d.tmp, "cirquora-daemon")); a.cli = shutil.copy2(a.cli, os.path.join(d.tmp, "cirquora"))
    smp = rec = None
    def bye(*_): raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, bye)
    try:
        d.start(); PROG.log(f"daemon up (pid {d.proc.pid}), results in {a.out}")
        smp = Sampler(d.proc.pid, os.path.join(a.out, "samples.csv")); smp.start()
        rec = Recorder(os.path.join(a.out, "requests.csv"))
        res = run(a, d, smp, rec)
        res["ended_at"] = time.strftime("%Y-%m-%d %H:%M:%S %z")
        json.dump(res, open(os.path.join(a.out, "summary.json"), "w"), indent=1)
        open(os.path.join(a.out, "summary.md"), "w").write(render_md(res, a))
        PROG.set(100, "done"); PROG.log(f"== done; summary: {a.out}/summary.md")
    except KeyboardInterrupt:
        PROG.log("!! interrupted; cleaning up")
    finally:
        if smp: smp.close()
        if rec: rec.close()
        t0 = now(); d.stop(); stop_s = round(now() - t0, 1)
        left = d.proc.poll() is None
        PROG.log(f"== daemon stopped in {stop_s}s{' (STILL ALIVE)' if left else ''}")
        d.cleanup()


if __name__ == "__main__":
    main()
