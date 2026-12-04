#!/usr/bin/env python3
"""In-machine scenarios of the leak lab. Run inside the machine under test (root); each prints ONE json line
with timestamps (`marks`, time.time() of the machine = the same kernel clock as the capture on the 'internet'
side) and measured facts. The host side (leaklab.py) turns the marks into capture windows.

  scn.py ord <cycles>     LT-ORD + LT-L-RACE: floods from root/appuser while connect/disconnect cycles and
                          concurrent atomic re-arms run; the engine uid keeps talking to the relay throughout.
  scn.py crash            LT-L-CRASH: SIGKILL of the helper in steady state and at random points of operations.
  scn.py boot             LT-L-BOOT / LT-L-PERSIST: simulated reboot + --reapply-only, ruleset flushed by another tool.
  scn.py tamper           LT-L-TAMPER / kill switch with the TUN removed: routes, rules, TUN destroyed under load.
  scn.py netchg           LT-L-NETCHG: address/gateway change of the upstream interface under load.
"""
import json
import os
import random
import signal
import subprocess
import sys
import threading
import time

sys.path.insert(0, "/lab/lib")
import netdctl  # noqa: E402
from netdctl import Netd, NetdError, RELAY, TUN, ENGINE_UID  # noqa: E402

P = "/lab/lib/probe.py"
now = time.time


def sh(*a, **k):
    return subprocess.run(list(a), capture_output=True, text=True, **k)


def as_uid(uid, *cmd):
    return ["setpriv", f"--reuid={uid}", f"--regid={uid}", "--clear-groups", *cmd]


def start_floods(secs):
    ps = [subprocess.Popen(["python3", P, "flood", str(secs)], stdout=subprocess.DEVNULL),
          subprocess.Popen(as_uid(4712, "python3", P, "flood", str(secs)), stdout=subprocess.DEVNULL),
          subprocess.Popen(as_uid(65534, "python3", P, "flood", str(secs)), stdout=subprocess.DEVNULL)]
    return ps


def stop(ps):
    for p in ps:
        try:
            p.terminate()
            p.wait(timeout=3)
        except Exception:
            pass


def engine_relay_loop(stop_ev, out):
    """The engine uid keeps connecting to the relay; every attempt must succeed in every phase."""
    while not stop_ev.is_set():
        r = sh(*as_uid(ENGINE_UID, "python3", P, "tcp", RELAY[0], str(RELAY[1])))
        out.append(r.stdout.strip())
        time.sleep(0.1)


def tunresp():
    # started as root: it receives the TUN descriptor from the helper (tun_handoff, as the controller account)
    # and then drops to the engine uid itself, like the real daemon would
    return subprocess.Popen(["python3", "/lab/lib/tunresp.py", TUN], stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL)


def nft_present():
    return sh("nft", "list", "table", "inet", "cirquora").returncode == 0


def nft_posture():
    r = sh("nft", "-j", "list", "table", "inet", "cirquora")
    if r.returncode != 0:
        return "disarmed"
    return "armed" if "cirq:tun-permit" in r.stdout else "blocking"


def start_netd():
    for f in ("/run/cirquora-netd/netd.sock",):
        try:
            os.unlink(f)
        except FileNotFoundError:
            pass
    p = subprocess.Popen(["cirquora-netd"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        if os.path.exists("/run/cirquora-netd/netd.sock"):
            try:
                Netd().close()
                return p
            except Exception:
                pass
        time.sleep(0.05)
    raise RuntimeError("netd did not start")


def kill_netd():
    sh("pkill", "-9", "-x", "cirquora-netd")
    time.sleep(0.05)


def full_up(n, permit=True):
    n.arm()
    n.prepare()
    if permit:
        n.call("unblock")


def out(d):
    print(json.dumps(d))


# ------------------------------------------------------------------------------------------------ ord
def scn_ord(cycles):
    n = Netd()
    m, res = {}, {"verify_failures": [], "relay_attempts": [], "errors": []}
    floods = start_floods(cycles * 4 + 30)
    ev = threading.Event()
    eng = threading.Thread(target=engine_relay_loop, args=(ev, res["relay_attempts"]), daemon=True)
    eng.start()
    time.sleep(0.6)
    m["control_end"] = now()
    n.arm()
    m["armed"] = now()
    for i in range(cycles):
        try:
            n.prepare()
            r = n.verify()
            if not (r["posture"] == "blocking" and r["tun_up"] and r["routes_ok"] and r["dns_ok"] and not r["leaks"]):
                res["verify_failures"].append({"cycle": i, "stage": "prepared", "report": r})
            n.call("unblock")
            r = n.verify()
            if not (r["posture"] == "armed" and not r["leaks"]):
                res["verify_failures"].append({"cycle": i, "stage": "armed", "report": r})
            time.sleep(0.02)
            n.call("block")
            n.call("teardown")
            if i % 4 == 0:  # concurrent-ish atomic replacement under load: different relay set and posture
                relays = [{"ip": RELAY[0], "port": RELAY[1]}] + ([{"ip": "198.51.100.60", "port": 443}] if i % 8 == 0 else [])
                n.call("update_relay_allowlist", relays=relays)
                n.arm(relay_allowlist=relays, permit_tunnel=(i % 8 == 4))
                n.arm()  # back to the canonical plan, blocking
        except NetdError as e:
            res["errors"].append(f"cycle {i}: {e}")
    m["before_disarm"] = now()
    n.call("teardown")
    n.call("disarm")
    m["disarmed"] = now()
    time.sleep(0.8)
    m["end"] = now()
    ev.set()
    eng.join(timeout=3)
    stop(floods)
    out({"marks": m, **res, "cycles": cycles})


# ------------------------------------------------------------------------------------------------ crash
def scn_crash():
    m, res = {}, {"steps": []}
    kill_netd()
    start_netd()
    n = Netd()
    full_up(n)
    tr = tunresp()
    time.sleep(0.3)
    floods = start_floods(40)
    m["armed"] = now()
    time.sleep(0.5)
    # (a) steady state, SIGKILL
    kill_netd()
    m["killed"] = now()
    time.sleep(1.0)
    res["after_kill_posture"] = nft_posture()
    res["after_kill_table"] = nft_present()
    # (b) random kill points during operations
    ops = [lambda n: n.prepare(), lambda n: n.call("teardown"), lambda n: n.call("block"),
           lambda n: n.call("unblock"), lambda n: n.arm(), lambda n: n.call("update_relay_allowlist", relays=[])]
    survived = 0
    for i in range(18):
        p = start_netd()
        n = Netd()
        op = ops[i % len(ops)]

        def go():
            try:
                op(n)
            except Exception:
                pass
        t = threading.Thread(target=go, daemon=True)
        t.start()
        time.sleep(random.uniform(0.0, 0.06))
        kill_netd()
        t.join(timeout=3)
        time.sleep(0.15)
        ok = nft_present()
        res["steps"].append({"i": i, "table_present": ok, "posture": nft_posture()})
        survived += ok
        if not ok:  # a violation: re-arm so the run can continue, the host side fails the test on `survived`
            start_netd()
            Netd().arm()
    res["survived"] = survived
    m["before_restore"] = now()
    stop(floods)
    tr.terminate()
    # (c) daemonless restore
    r1 = sh("cirquora-restore", "--yes")
    r2 = sh("cirquora-restore", "--yes")
    m["restored"] = now()
    res["restore1"] = r1.stdout + r1.stderr
    res["restore2"] = r2.stdout + r2.stderr
    out({"marks": m, **res})


# ------------------------------------------------------------------------------------------------ boot
def scn_boot():
    m, res = {}, {}
    kill_netd()
    start_netd()
    n = Netd()
    full_up(n)
    kill_netd()
    # simulate a reboot: kernel state is gone, the persisted plan (protection.json) stays
    sh("nft", "delete", "table", "inet", "cirquora")
    for fam in ("-4", "-6"):
        for p in (4700, 4701, 4710, 4711, 4712, 4713, 4714, 4790):
            sh("ip", fam, "rule", "del", "priority", str(p))
    sh("ip", "link", "del", TUN)
    sh("cp", "-f", "/var/lib/cirquora-netd/resolv.conf.orig", "/etc/resolv.conf")
    res["state_after_fake_boot"] = nft_posture()
    res["plan_persisted"] = os.path.exists("/var/lib/cirquora-netd/protection.json")
    floods = start_floods(12)
    time.sleep(0.5)
    m["unit_start"] = now()
    r = sh("cirquora-netd", "--reapply-only")
    m["reapplied"] = now()
    res["reapply_rc"] = r.returncode
    res["posture_after_reapply"] = nft_posture()
    time.sleep(1.0)
    # another tool flushes the ruleset (T6): documented to leak until the watchdog / next re-apply
    m["flush"] = now()
    sh("nft", "flush", "ruleset")
    time.sleep(0.7)
    res["posture_after_flush"] = nft_posture()
    m["reapply2_start"] = now()
    sh("cirquora-netd", "--reapply-only")
    m["reapplied2"] = now()
    time.sleep(1.0)
    m["end"] = now()
    stop(floods)
    out({"marks": m, **res})


# ------------------------------------------------------------------------------------------------ tamper
def scn_tamper():
    m, res = {}, {"steps": []}
    kill_netd()
    start_netd()
    n = Netd()
    full_up(n)
    tr = tunresp()
    time.sleep(0.3)
    floods = start_floods(30)
    time.sleep(0.4)
    m["start"] = now()
    steps = [
        ("delete the default policy rule (4790)", ["ip", "rule", "del", "priority", "4790"]),
        ("delete the TUN device", ["ip", "link", "del", TUN]),
        ("main default via a bogus gateway", ["ip", "route", "replace", "default", "via", "203.0.113.99", "dev", "eth0"]),
        ("rogue IPv6 default route (RA effect)", ["ip", "-6", "route", "replace", "default", "via", "2001:db8:47::99", "dev", "eth0"]),
        ("flush our route table", ["ip", "route", "flush", "table", "47471"]),
        ("delete the engine rules", ["ip", "rule", "del", "priority", "4700"]),
    ]
    for name, cmd in steps:
        r = sh(*cmd)
        time.sleep(0.6)
        res["steps"].append({"step": name, "rc": r.returncode, "posture": nft_posture()})
    m["end"] = now()
    try:
        rep = Netd().verify()
    except Exception as e:  # the daemon may be fine; verify only reads
        rep = {"error": str(e)}
    res["verify_after_tamper"] = rep
    stop(floods)
    tr.terminate()
    out({"marks": m, **res})


# ------------------------------------------------------------------------------------------------ netchg
def scn_netchg():
    m, res = {}, {}
    kill_netd()
    start_netd()
    n = Netd()
    full_up(n)
    tr = tunresp()
    time.sleep(0.3)
    floods = start_floods(12)
    time.sleep(0.4)
    m["start"] = now()
    # new lease: other address and gateway on the upstream interface (Wi-Fi -> Ethernet style change)
    sh("ip", "addr", "flush", "dev", "eth0")
    time.sleep(0.3)
    sh("ip", "addr", "add", "203.0.113.77/24", "dev", "eth0")
    sh("ip", "route", "replace", "default", "via", "203.0.113.10", "dev", "eth0")
    time.sleep(0.8)
    sh("ip", "addr", "flush", "dev", "eth0")
    sh("ip", "addr", "add", "203.0.113.20/24", "dev", "eth0")
    sh("ip", "route", "replace", "default", "via", "203.0.113.10", "dev", "eth0")
    sh("ip", "-6", "addr", "add", "2001:db8:47::20/64", "dev", "eth0", "nodad")
    sh("ip", "-6", "route", "replace", "default", "via", "2001:db8:47::10", "dev", "eth0")
    time.sleep(0.8)
    m["end"] = now()
    res["engine_after"] = sh(*as_uid(ENGINE_UID, "python3", P, "tcp", RELAY[0], str(RELAY[1]))).stdout.strip()
    stop(floods)
    tr.terminate()
    out({"marks": m, **res})


# ------------------------------------------------------------------------------------------------ preexist
def scn_preexist():
    """Connections that are already established when the kill switch is armed must not continue (no
    `established` shortcut on output, threat model 4.1)."""
    import socket
    m, res = {}, {}
    kill_netd()
    start_netd()
    socks = []
    for i in range(6):
        s = socket.create_connection(("198.51.100.7", 9030), timeout=2)
        socks.append(s)
    stop_ev = threading.Event()
    sent = []

    def pump():
        while not stop_ev.is_set():
            for s in socks:
                try:
                    s.send(b"x" * 200)
                except OSError:
                    pass
            sent.append(now())
            time.sleep(0.02)
    th = threading.Thread(target=pump, daemon=True)
    th.start()
    time.sleep(0.6)
    m["control_end"] = now()
    n = Netd()
    n.arm()
    m["armed"] = now()
    time.sleep(1.5)
    n.prepare()
    n.call("unblock")
    time.sleep(1.0)
    m["end"] = now()
    stop_ev.set()
    th.join(timeout=2)
    res["pump_iterations"] = len(sent)
    res["conntrack_kept"] = True
    out({"marks": m, **res})


if __name__ == "__main__":
    a = sys.argv[1:]
    {"ord": lambda: scn_ord(int(a[1]) if len(a) > 1 else 20), "crash": scn_crash, "boot": scn_boot,
     "tamper": scn_tamper, "netchg": scn_netchg, "preexist": scn_preexist}[a[0]]()
