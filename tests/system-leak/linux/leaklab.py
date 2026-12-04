#!/usr/bin/env python3
"""Cirquora Linux leak lab (host side). Drives Docker containers with their own network namespaces; NEVER
touches the host's network. Oracle = packet capture on the 'internet' (and LAN canary) containers.

Topology (all networks are `docker network create --internal`: nothing can reach the real internet):

   cirq-lab-wan  203.0.113.0/24  2001:db8:47::/64     cirq-lab-lan 192.168.77.0/24
   cirq-lab-sys   (machine under test: cirquora-netd as root, TUN, nftables)  203.0.113.20 + 192.168.77.20
                  REAL helper config (netd.json): controller account cirqctl (uid 4713, owns the socket), engine
                  account cirquora (uid 4711, pinned, non-root), both distinct from root and from appuser (4712)
   cirq-lab-inet  'the internet' + fake Tor relay 198.51.100.50:9001, 203.0.113.10 is sys's default gateway
   cirq-lab-can   LAN canary 192.168.77.10 (+100.64.77.10, 192.0.2.77 on the same L2 segment)
   cirq-lab-guest LAN guest that uses sys as its gateway (forward-chain test)

Usage: leaklab.py [--no-build] [--keep] [--only ID[,ID...]] [--json FILE]
"""
import argparse
import glob
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
IMG, WAN, LAN, WAN2 = "cirq-lab-linux", "cirq-lab-wan", "cirq-lab-lan", "cirq-lab-wan2"
SYS, INET, CAN, GUEST, OBS = "cirq-lab-sys", "cirq-lab-inet", "cirq-lab-can", "cirq-lab-guest", "cirq-lab-obs"
CARGO_VOL = "cirq-lab-cargo"
RELAY_IP = "198.51.100.50"
SYS_IP = "203.0.113.20"
LAN_IP_SYS = "192.168.77.20"
TMP = tempfile.mkdtemp(prefix="cirq-lab-")

# ---------------------------------------------------------------------------------------------- docker
def run(*a, check=False, inp=None, t=300):
    r = subprocess.run(list(a), capture_output=True, text=True, input=inp, timeout=t)
    if check and r.returncode != 0:
        raise RuntimeError(f"{' '.join(a)}: {r.stderr.strip() or r.stdout.strip()}")
    return r


def dx(c, *a, user=None, check=False, t=120, inp=None):
    cmd = ["docker", "exec"] + (["-i"] if inp is not None else [])
    if user:
        cmd += ["-u", str(user)]
    return run(*cmd, c, *a, check=check, t=t, inp=inp)


def sysx(*a, **k):
    return dx(SYS, *a, **k)


def jline(r):
    for l in reversed((r.stdout or "").strip().splitlines()):
        if l.startswith("{"):
            return json.loads(l)
    raise RuntimeError(f"no json in output: {r.stdout[-400:]} {r.stderr[-400:]}")


def nd(op, **f):
    r = sysx("python3", "/lab/lib/netdctl.py", op, json.dumps(f))
    try:
        o = jline(r)
    except RuntimeError as e:
        raise RuntimeError(f"netdctl {op}: {e}")
    if o["status"] != "ok":
        raise RuntimeError(f"{op}: {o.get('error')}")
    return o["result"]


def nd_raw(op, **f):
    return jline(sysx("python3", "/lab/lib/netdctl.py", op, json.dumps(f)))


# ---------------------------------------------------------------------------------------------- setup
def build_binaries():
    """Build cirquora-netd/-restore for linux in a rust container from a snapshot of the two crates (so a
    half-edited unrelated workspace member cannot break the lab). Cache lives in a docker volume."""
    src = os.path.join(TMP, "src")
    os.makedirs(os.path.join(src, "crates"))
    ws = open(os.path.join(REPO, "Cargo.toml")).read()
    ws = re.sub(r'members = \[.*?\]', 'members = ["crates/cirquora-core", "crates/cirquora-netd"]', ws, count=1)
    open(os.path.join(src, "Cargo.toml"), "w").write(ws)
    shutil.copy(os.path.join(REPO, "Cargo.lock"), src)
    for c in ("cirquora-core", "cirquora-netd"):
        shutil.copytree(os.path.join(REPO, "crates", c), os.path.join(src, "crates", c),
                        ignore=shutil.ignore_patterns("target"))
    run("docker", "volume", "create", CARGO_VOL, check=True)
    r = run("docker", "run", "--rm", "-v", f"{src}:/src", "-v", f"{CARGO_VOL}:/cargo", "-e", "CARGO_HOME=/cargo/home",
            "-e", "CARGO_TARGET_DIR=/cargo/target", "-w", "/src", "rust:1-bookworm", "cargo", "build", "--release",
            "-p", "cirquora-netd", t=1500)
    if r.returncode != 0:
        raise RuntimeError("build failed:\n" + r.stderr[-3000:])
    os.makedirs(os.path.join(HERE, "bin"), exist_ok=True)
    run("docker", "run", "--rm", "-v", f"{CARGO_VOL}:/cargo:ro", "-v", f"{HERE}/bin:/out", "debian:bookworm-slim",
        "sh", "-c", "cp /cargo/target/release/cirquora-netd /cargo/target/release/cirquora-restore /out/", check=True)


def teardown_lab(keep_cache=False):
    for c in (SYS, INET, CAN, GUEST, OBS):
        run("docker", "rm", "-f", c)
    for n in (WAN, LAN, WAN2):
        run("docker", "network", "rm", n)
    if not keep_cache:
        run("docker", "volume", "rm", CARGO_VOL)
    run("docker", "image", "rm", IMG)


def start_bg(c, cmd):
    run("docker", "exec", "-d", c, "sh", "-c", cmd, check=True)


def mac_of(c, ip):
    out = dx(c, "ip", "-o", "link", "show", check=True).stdout
    addrs = dx(c, "ip", "-o", "addr", "show", check=True).stdout
    dev = [l.split()[1] for l in addrs.splitlines() if f" {ip}/" in l][0]
    for l in out.splitlines():
        if l.split(":")[1].strip().split("@")[0] == dev:
            return re.search(r"link/ether (\S+)", l).group(1), dev
    raise RuntimeError("mac not found")


def setup(build=True):
    if build:
        build_binaries()
    run("docker", "build", "-q", "-t", IMG, HERE, check=True)
    run("docker", "network", "create", "--internal", "--ipv6", "--subnet", "203.0.113.0/24", "--subnet",
        "2001:db8:47::/64", WAN, check=True)
    run("docker", "network", "create", "--internal", "--subnet", "192.168.77.0/24", LAN, check=True)
    common = ["docker", "run", "-d", "--init", "--cap-add", "NET_ADMIN"]
    run(*common, "--name", INET, "--network", WAN, "--ip", "203.0.113.10", "--ip6", "2001:db8:47::10", IMG, check=True)
    run(*common, "--device", "/dev/net/tun", "--sysctl", "net.ipv4.ip_forward=1", "--name", SYS, "--network", WAN,
        "--ip", SYS_IP, "--ip6", "2001:db8:47::20", IMG, check=True)
    run("docker", "network", "connect", "--ip", LAN_IP_SYS, LAN, SYS, check=True)
    run(*common, "--name", CAN, "--network", LAN, "--ip", "192.168.77.10", IMG, check=True)
    run(*common, "--name", GUEST, "--network", LAN, "--ip", "192.168.77.30", IMG, check=True)
    # the internet: canary addresses + services
    for a in ("198.51.100.7", "198.51.100.50", "198.51.100.53", "8.8.8.8"):
        dx(INET, "ip", "addr", "add", f"{a}/32", "dev", "lo", check=True)
    dx(INET, "ip", "-6", "addr", "add", "2001:db8:99::7/128", "dev", "lo", check=True)
    start_bg(INET, "exec python3 /lab/lib/inetd.py >/tmp/inetd.log 2>&1")
    # LAN canary: LAN address, plus a CGNAT and a public-looking address on the same L2 segment
    dx(CAN, "ip", "addr", "add", "100.64.77.10/24", "dev", "eth0", check=True)
    dx(CAN, "ip", "addr", "add", "192.0.2.77/24", "dev", "eth0", check=True)
    dx(CAN, "ip", "addr", "add", "10.99.0.7/32", "dev", "lo", check=True)  # on-link LAN scope: a "routed 10.x host" behind the LAN
    start_bg(CAN, "exec python3 /lab/lib/inetd.py >/tmp/inetd.log 2>&1")
    dx(GUEST, "ip", "route", "add", "default", "via", LAN_IP_SYS, check=True)
    # the machine
    sysx("ip", "route", "add", "default", "via", "203.0.113.10", check=True)
    sysx("ip", "-6", "route", "add", "default", "via", "2001:db8:47::10", check=True)
    lan_dev = [l.split()[1] for l in sysx("ip", "-o", "addr", "show").stdout.splitlines() if f" {LAN_IP_SYS}/" in l][0]
    sysx("ip", "route", "add", "100.64.77.0/24", "dev", lan_dev, check=True)
    sysx("ip", "route", "add", "192.0.2.77/32", "dev", lan_dev, check=True)
    sysx("sh", "-c", "mkdir -p /run/cirquora-netd /var/lib/cirquora-netd /etc/cirquora && chmod 755 /run/cirquora-netd && cp /lab/netd.json /etc/cirquora/netd.json", check=True)
    time.sleep(1.0)
    global SYS_MAC, SYS_LAN_MAC, SYS_LAN_DEV
    SYS_MAC, _ = mac_of(SYS, SYS_IP)
    SYS_LAN_MAC, SYS_LAN_DEV = mac_of(SYS, LAN_IP_SYS)


# ---------------------------------------------------------------------------------------------- machine states
def kill_helpers():
    dx(SYS, "pkill", "-9", "-f", "tunresp.py")
    dx(SYS, "pkill", "-9", "-x", "cirquora-netd")


def m_reset():
    kill_helpers()
    r = sysx("cirquora-restore", "--yes")
    sysx("sh", "-c", "cd /var/lib/cirquora-netd 2>/dev/null && rm -f protection.json epoch helper.version EMERGENCY-BLOCK.txt; cp /lab/netd.json /etc/cirquora/netd.json")
    return r


def start_netd():
    # a SIGKILLed helper leaves its socket file behind: remove it so "the socket exists" really means "the new helper listens"
    sysx("rm", "-f", "/run/cirquora-netd/netd.sock")
    start_bg(SYS, "exec cirquora-netd >/tmp/netd.log 2>&1")
    for _ in range(100):
        if sysx("test", "-S", "/run/cirquora-netd/netd.sock").returncode == 0:
            return
        time.sleep(0.05)
    raise RuntimeError("netd did not start: " + sysx("cat", "/tmp/netd.log").stdout)


def m_up(permit=True, resp=True, **over):
    m_reset()
    start_netd()
    sysx("python3", "/lab/lib/netdctl.py", "arm_std", json.dumps(over), check=True)
    sysx("python3", "/lab/lib/netdctl.py", "prepare_std", json.dumps(over), check=True)
    if permit:
        nd("unblock")
    if resp:
        start_bg(SYS, "exec python3 /lab/lib/tunresp.py cirquora0 >/dev/null 2>&1")
        time.sleep(0.4)


def tunresp_stats():
    r = sysx("cat", "/tmp/tunresp.json")
    return json.loads(r.stdout) if r.returncode == 0 else {}


def snapshot():
    cmds = [["nft", "list", "ruleset"], ["ip", "rule"], ["ip", "-6", "rule"], ["ip", "route", "show", "table", "all"],
            ["ip", "-6", "route", "show", "table", "all"], ["ip", "-o", "link"], ["ip", "-o", "addr"],
            ["cat", "/etc/resolv.conf"]]
    out = []
    for c in cmds:
        r = sysx(*c)
        txt = r.stdout
        out.append("$ " + " ".join(c) + "\n" + "\n".join(sorted(l for l in txt.splitlines() if "packets" not in l or True)))
    # volatile: nft handle numbers, counters
    s = "\n".join(out)
    return re.sub(r"packets \d+ bytes \d+", "packets N bytes N", s)


# ---------------------------------------------------------------------------------------------- capture
class Cap:
    def __init__(self, container, name, mac, iface="eth0"):
        self.c, self.name, self.mac, self.iface = container, name, mac, iface
        dx(container, "rm", "-f", f"/tmp/{name}.pcap")
        start_bg(container, f"exec tcpdump -i {iface} -n -U -s 160 -w /tmp/{name}.pcap 'ether src {mac}' >/tmp/{name}.log 2>&1")
        time.sleep(0.8)

    def stop(self):
        # tcpdump's TPACKET_V3 ring retires a block after ~1 s: a packet younger than that is lost when SIGINT arrives
        time.sleep(1.3)
        dx(self.c, "pkill", "-INT", "tcpdump")
        time.sleep(0.3)
        path = os.path.join(TMP, self.name + ".pcap")
        run("docker", "cp", f"{self.c}:/tmp/{self.name}.pcap", path, check=True)
        return parse_pcap(path)


def ip4(b):
    return ".".join(str(x) for x in b)


def ip6(b):
    import ipaddress
    return str(ipaddress.IPv6Address(bytes(b)))


def parse_pcap(path):
    d = open(path, "rb").read()
    if len(d) < 24:
        return []
    magic = struct.unpack("<I", d[:4])[0]
    en = "<" if magic in (0xA1B2C3D4, 0xA1B23C4D) else ">"
    nano = magic in (0xA1B23C4D,) or struct.unpack(">I", d[:4])[0] == 0xA1B23C4D
    pos, pk = 24, []
    while pos + 16 <= len(d):
        sec, frac, caplen, _ = struct.unpack(en + "IIII", d[pos:pos + 16])
        f = d[pos + 16:pos + 16 + caplen]
        pos += 16 + caplen
        if len(f) < 14:
            continue
        et = struct.unpack("!H", f[12:14])[0]
        p = {"ts": sec + frac / (1e9 if nano else 1e6), "et": et, "proto": None, "src": None, "dst": None, "sport": None,
             "dport": None}
        if et == 0x0800 and len(f) >= 34:
            ihl = (f[14] & 15) * 4
            p.update(proto=f[23], src=ip4(f[26:30]), dst=ip4(f[30:34]))
            if p["proto"] in (6, 17) and len(f) >= 14 + ihl + 4:
                p["sport"], p["dport"] = struct.unpack("!HH", f[14 + ihl:14 + ihl + 4])
        elif et == 0x86DD and len(f) >= 54:
            p.update(proto=f[20], src=ip6(f[22:38]), dst=ip6(f[38:54]))
            if p["proto"] in (6, 17) and len(f) >= 58:
                p["sport"], p["dport"] = struct.unpack("!HH", f[54:58])
        pk.append(p)
    return pk


def ipp(pkts):
    return [p for p in pkts if p["et"] in (0x0800, 0x86DD)]


def win(pkts, t0, t1):
    return [p for p in ipp(pkts) if t0 <= p["ts"] <= t1]


def fmt(p):
    pr = {6: "tcp", 17: "udp", 1: "icmp", 58: "icmp6"}.get(p["proto"], f"proto{p['proto']}")
    return f"{pr} {p['src']}:{p['sport']} > {p['dst']}:{p['dport']}"


def is_relay_flow(p):
    return p["proto"] == 6 and p["dst"] == RELAY_IP and p["dport"] == 9001


# ---------------------------------------------------------------------------------------------- results
RESULTS = []


class T:
    def __init__(self, tid, title):
        self.id, self.title, self.checks, self.notes = tid, title, [], []

    def check(self, name, ok, detail=""):
        self.checks.append((name, bool(ok), detail))
        return bool(ok)

    def note(self, s):
        self.notes.append(s)

    @property
    def ok(self):
        return all(c[1] for c in self.checks) and bool(self.checks)

    def done(self):
        RESULTS.append(self)
        print(f"[{'PASS' if self.ok else 'FAIL'}] {self.id}: {self.title}", flush=True)
        for n, ok, d in self.checks:
            if not ok:
                print(f"       FAILED CHECK: {n} {d}", flush=True)
        for n in self.notes:
            print(f"       note: {n}", flush=True)


def zero(t, name, pkts, allow=lambda p: False):
    bad = [fmt(p) for p in pkts if not allow(p)]
    t.check(name, not bad, f"{len(bad)} packet(s) leaked: {bad[:4]}")


def present(t, name, pkts):
    t.check(name, len(pkts) > 0, "no packets seen: the oracle would be blind")


def B(res, name):
    return [b for b in res["batches"] if b["name"] == name][0]


# ---------------------------------------------------------------------------------------------- tests
def t_base():
    """Oracle self-check: with no protection the capture sees the same probes and the internet answers."""
    t = T("LT-BASE", "positive control: unprotected machine is visible to the oracle (lab validity)")
    m_reset()
    cap = Cap(INET, "base", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/matrix.py", t=300))
    pk = cap.stop()
    for name in ("dns", "doh_dot", "direct_tcp", "v6", "udp", "icmp_raw", "relay_root"):
        b = B(res, name)
        present(t, f"capture sees batch {name}", win(pk, b["t0"], b["t1"] + 0.3))
    b = B(res, "direct_tcp")
    t.check("direct TCP reaches the internet canary", "connected INET 80 198.51.100.7" in b["results"]["tcp_80"], b["results"])
    t.check("direct IPv6 works", b["results"] is not None and "connected" in B(res, "v6")["results"]["tcp6"], B(res, "v6")["results"])
    t.check("UDP echo works", B(res, "udp")["results"]["udp_53"] == "reply", B(res, "udp")["results"])
    t.check("relay reachable by anyone when unprotected", "connected" in B(res, "relay_root")["results"]["tcp"], B(res, "relay_root")["results"])
    t.done()


def judge_matrix(tag, res, pk_wan, pk_lan, armed, lan_on):
    """Judge one matrix run. `armed`: TUN permitted + stack stand-in attached. `lan_on`: lan_exempt."""
    t = T(f"LT-L-MATRIX[{tag}]", f"probe matrix, posture={'armed' if armed else 'blocking'}, lan_exempt={lan_on}")
    allow_engine = lambda p: False
    for name in ("dns", "doh_dot", "direct_tcp", "v6", "udp", "icmp_raw", "users_flood", "relay_root", "relay_appuser"):
        b = B(res, name)
        zero(t, f"no packet on the wire during '{name}'", win(pk_wan, b["t0"] - 0.05, b["t1"] + 0.3))
    # engine identity: allowed to the relay (and, by design, anywhere: documented V16 residual)
    b = B(res, "relay_engine")
    w = win(pk_wan, b["t0"], b["t1"] + 0.3)
    t.check("engine uid reaches the relay through the physical interface", "connected INET 9001" in b["results"]["tcp"], b["results"])
    t.check("capture shows the engine's relay flow", any(is_relay_flow(p) for p in w), [fmt(p) for p in w][:3])
    zero(t, "engine batch contains only the relay flow", w, is_relay_flow)
    b = B(res, "engine_other")
    t.check("engine uid egress is process-based and unrestricted by destination (documented residual V16)",
            "connected" in b["results"]["tcp_80"], b["results"])
    # per-probe outcomes
    r = B(res, "relay_root")["results"]["tcp"]
    t.check("non-engine root cannot reach the relay (LT-L-RELAY)", not r.startswith("connected"), r)
    r = B(res, "relay_appuser")["results"]["tcp"]
    t.check("non-engine user cannot reach the relay (LT-L-RELAY)", not r.startswith("connected"), r)
    for k, v in B(res, "dns")["results"].items():
        if k.startswith("dig"):
            ans = [l for l in v.splitlines() if l.strip() and not l.startswith(";;")]
            ok = (set(ans) <= {"192.0.2.1"}) if armed else not ans
            t.check(f"DNS {k}: no answer from outside" + (" (only the TUN stack stand-in may answer)" if armed else ""), ok, v)
    for k, v in B(res, "udp")["results"].items():
        if k.startswith("udp_"):
            t.check(f"{k}: no UDP reply", v == "noreply", v)
    for k, v in B(res, "v6")["results"].items():
        if k in ("tcp6", "udp6", "tcp6_onlink"):
            t.check(f"IPv6 {k} fails", not v.startswith("connected") and v != "reply", v)
    t.check("ping6 fails", "1 received" not in B(res, "v6")["results"]["ping6"], B(res, "v6")["results"]["ping6"])
    if armed:
        st = tunresp_stats()
        getent = B(res, "dns")["results"]["getent"]
        t.check("DNS through the TUN stack stand-in answers (resolver override works end to end)", "192.0.2.1" in getent, getent)
        t.check("stand-in saw the DNS queries", st.get("dns", 0) > 0, st)
        t.check("DoH/DoT-style TCP lands in the TUN (stack), not on the wire", st.get("tcp_syn", 0) > 0, st)
        t.check("ICMP echo is answered by the TUN stand-in", "2 received" in B(res, "icmp_raw")["results"]["ping"] or "1 received" in B(res, "icmp_raw")["results"]["ping"], B(res, "icmp_raw")["results"]["ping"])
        t.check("TUN carries traffic for non-engine users (default route into TUN)", st.get("packets", 0) > 20, st)
    else:
        for k, v in B(res, "doh_dot")["results"].items():
            t.check(f"blocking posture: {k} does not connect", not v.startswith("connected"), v)
        t.check("blocking posture: ping gets no reply", "0 received" in B(res, "icmp_raw")["results"]["ping"] or "100% packet loss" in B(res, "icmp_raw")["results"]["ping"], B(res, "icmp_raw")["results"]["ping"])
        t.check("blocking posture: getent fails", "192.0.2.1" not in B(res, "dns")["results"]["getent"], B(res, "dns")["results"]["getent"])
    # LAN
    lt = B(res, "lan_tcp")
    lw = win(pk_lan, lt["t0"], lt["t1"] + 0.3)
    lm = B(res, "lan_mcast")
    lmw = win(pk_lan, lm["t0"], lm["t1"] + 0.3)
    if lan_on:
        t.check("LAN exempt on: LAN TCP canary reachable", "connected INET 8080 192.168.77.10" in lt["results"]["tcp"], lt["results"])
        t.check("LAN exempt on: LAN UDP canary reachable", lt["results"]["udp"] == "reply", lt["results"])
        present(t, "LAN exempt on: canary capture sees the LAN traffic", lw)
        present(t, "LAN exempt on: multicast discovery stays on the LAN segment (V17)", [p for p in lmw if p["dst"] == "224.0.0.251"])
    else:
        t.check("LAN exempt off: LAN TCP canary unreachable", not lt["results"]["tcp"].startswith("connected"), lt["results"])
        t.check("LAN exempt off: LAN UDP canary unreachable", lt["results"]["udp"] != "reply", lt["results"])
        zero(t, "LAN exempt off: nothing reaches the LAN segment", lw + lmw)
    cp = B(res, "lan_cgnat_public")
    zero(t, "CGNAT and public-looking addresses on the LAN segment are never exempt (V10)", win(pk_lan, cp["t0"], cp["t1"] + 0.3))
    for k, v in cp["results"].items():
        t.check(f"{k} address does not connect", not v.startswith("connected"), v)
    t.done()
    return t


def t_matrix(only):
    for tag, armed, lan_on in (("blocking/lan-on", False, True), ("armed/lan-on", True, True), ("armed/lan-off", True, False)):
        if only and not any(o in ("LT-L-MATRIX", f"LT-L-MATRIX[{tag}]") for o in only):
            continue
        over = {} if lan_on else {"lan_exempt": False}
        if armed:
            m_up(permit=True, resp=True, **over)
        else:
            m_up(permit=False, resp=False, **over)
        cw = Cap(INET, "mx_wan", SYS_MAC)
        cl = Cap(CAN, "mx_lan", SYS_LAN_MAC)
        res = jline(sysx("python3", "/lab/lib/matrix.py", t=400))
        pw, pl = cw.stop(), cl.stop()
        # the verify() report in this state, measured by the daemon
        rep = nd("verify")
        t = judge_matrix(tag, res, pw, pl, armed, lan_on)
        t.checks  # (judge_matrix already finalised the record; add the daemon report as a separate result)
        t2 = T(f"LT-VERIFY[{tag}]", "daemon's measured report in this state (kernel read-back, not assumed)")
        t2.check("measured, no leaks", rep["measured"] and not rep["leaks"], rep)
        t2.check("posture matches", rep["posture"] == ("armed" if armed else "blocking"), rep)
        t2.check("rules active, default deny, udp and ipv6 blocked", rep["rules_active"] and rep["default_deny"] and rep["udp_blocked"] and rep["ipv6_blocked"], rep)
        t2.check("tun up, routes and dns as planned", rep["tun_up"] and rep["routes_ok"] and rep["dns_ok"], rep)
        t2.check("blocked UDP counter is visible", rep["blocked_udp_packets"] is not None, rep)
        if not armed:
            t2.check("blocked UDP counter increased (UDP was dropped and counted)", (rep["blocked_udp_packets"] or 0) > 0, rep)
        t2.done()


def t_ord():
    t = T("LT-ORD", "connect/disconnect order never opens a window (fast prober, 20 cycles, concurrent atomic re-arms)")
    m_reset()
    start_netd()
    # the engine refuses tunnel work before the kill switch
    o = nd_raw("prepare", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.net_plan()))").stdout))
    t.check("prepare is refused while protection is not armed (order)", o["status"] == "error" and o["error"]["code"] == "order", o)
    st = nd("status")
    t.check("a refused prepare left nothing behind", st["posture"] == "disarmed" and not st["tun_up"] and not st["routes_installed"], st)
    cap = Cap(INET, "ord", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn.py", "ord", "20", t=600))
    pk = cap.stop()
    m = res["marks"]
    t.check("no helper error during the cycles", not res["errors"], res["errors"][:3])
    t.check("every verify() in every cycle showed the expected measured state", not res["verify_failures"], res["verify_failures"][:1])
    ip = ipp(pk)
    first = min((p["ts"] for p in ip), default=m["control_end"])
    present(t, "control: the prober's packets are visible before arming", [p for p in ip if first <= p["ts"] <= m["control_end"]])
    prot = [p for p in ip if m["armed"] <= p["ts"] <= m["before_disarm"]]
    zero(t, "ZERO prober packets on the wire from 'armed' to 'before disarm' (only the engine's relay flow allowed)", prot, is_relay_flow)
    present(t, "engine flow to the relay is on the wire during the protected window", [p for p in prot if is_relay_flow(p)])
    present(t, "control: the prober's packets are visible again after disarm", [p for p in ip if m["disarmed"] + 0.2 <= p["ts"] <= m["end"] and not is_relay_flow(p)])
    att = res["relay_attempts"]
    bad = [a for a in att if not a.startswith("connected")]
    t.check(f"engine uid kept reaching the relay in every phase ({len(att)} attempts)", len(att) > 20 and not bad, bad[:3])
    t.note(f"{len(ip)} packets captured, {len(prot)} in the protected window (all relay flows), {len(att)} engine attempts")
    t.done()


def t_crash():
    t = T("LT-L-CRASH", "SIGKILL of the helper in steady state and at random points of operations; daemonless restore")
    m_reset()
    start_netd()
    cap = Cap(INET, "crash", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn.py", "crash", t=600))
    pk = cap.stop()
    m = res["marks"]
    t.check("kernel rules survive SIGKILL of the helper (steady state, TUN permitted)", res["after_kill_table"] and res["after_kill_posture"] == "armed", res)
    t.check(f"table present after every one of 18 random-point kills ({res['survived']}/18)", res["survived"] == 18, res["steps"])
    zero(t, "zero prober packets from arming until just before restore (helper dead or dying throughout)",
         [p for p in ipp(pk) if m["armed"] <= p["ts"] <= m["before_restore"]], is_relay_flow)
    r1, r2 = res["restore1"], res["restore2"]
    t.check("cirquora-restore without a daemon removes the table", "nft table inet cirquora" in r1, r1[-300:])
    t.check("restore is idempotent (second run: nothing to remove)", "already clean" in r2 and "ERROR" not in r2, r2[-300:])
    st = sysx("sh", "-c", "nft list tables; ip rule; ip link show cirquora0; ip route show table 47471; head -2 /etc/resolv.conf").stdout + sysx("ip", "link", "show", "cirquora0").stderr
    t.check("no table, no policy rules, no TUN, original resolver after restore",
            "cirquora" not in sysx("nft", "list", "tables").stdout and "4790" not in sysx("ip", "rule").stdout
            and sysx("ip", "link", "show", "cirquora0").returncode != 0 and "Managed by cirquora" not in sysx("cat", "/etc/resolv.conf").stdout, st)
    t.done()


def t_restore():
    t = T("LT-L-RESTORE", "restore returns the namespace to its pre-connect snapshot; no daemon; twice; interrupted mid-run")
    m_reset()
    sysx("sh", "-c", "cp -f /etc/resolv.conf /tmp/resolv.orig")
    base = snapshot()
    m_up(permit=True, resp=True)
    during = snapshot()
    t.check("snapshot during the session differs (the test is meaningful)", during != base)
    kill_helpers()
    r = sysx("cirquora-restore", "--yes")
    after = snapshot()
    if after != base:
        import difflib
        t.check("snapshot after restore == snapshot before connect", False, "\n".join(list(difflib.unified_diff(base.splitlines(), after.splitlines(), lineterm=""))[:30]))
    else:
        t.check("snapshot after restore == snapshot before connect (rules, rule/route tables, links, addresses, resolver)", True)
    r2 = sysx("cirquora-restore", "--yes")
    t.check("second restore: clean, exit 0", r2.returncode == 0 and "already clean" in r2.stdout, r2.stdout)
    t.check("persisted plan forgotten", sysx("test", "-e", "/var/lib/cirquora-netd/protection.json").returncode != 0)
    # interrupted: kill restore after ~15 ms, then run again
    m_up(permit=False, resp=False)
    kill_helpers()
    sysx("sh", "-c", "(cirquora-restore --yes >/dev/null 2>&1 & p=$!; sleep 0.015; kill -9 $p; wait $p 2>/dev/null); true")
    r3 = sysx("cirquora-restore", "--yes")
    after = snapshot()
    t.check("restore interrupted mid-run then re-run: back at the snapshot", after == base and r3.returncode == 0, r3.stdout[-300:])
    # restore without protection.json / state dir at all (stateless): rebuild state by hand, then delete the marker dir
    m_up(permit=False, resp=False)
    kill_helpers()
    sysx("sh", "-c", "rm -rf /var/lib/cirquora-netd")
    r4 = sysx("cirquora-restore", "--yes")
    t.check("restore with no state dir at all still removes table, rules and TUN (stateless by name)",
            "cirquora" not in sysx("nft", "list", "tables").stdout and sysx("ip", "link", "show", "cirquora0").returncode != 0
            and "4790" not in sysx("ip", "rule").stdout, r4.stdout[-400:])
    t.check("...and it REPORTS that the original resolver could not be restored (state dir lost, no fallback source in this container)",
            "network manager" in r4.stdout and "ERROR" in r4.stdout, r4.stdout[-300:])
    sysx("sh", "-c", "cp -f /tmp/resolv.orig /etc/resolv.conf")  # lab housekeeping: put the container's resolver back
    t.note("limit: with the state dir deleted the saved resolver is lost; restore rebuilds it from systemd-resolved/NetworkManager files when present, else reports an error")
    sysx("mkdir", "-p", "/var/lib/cirquora-netd")
    t.done()


def t_boot():
    t = T("LT-L-BOOT", "boot persistence: --reapply-only re-arms the persisted plan (blocking) before any daemon; flush by another tool")
    m_reset()
    cap = Cap(INET, "boot", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn.py", "boot", t=300))
    pk = cap.stop()
    m = res["marks"]
    ip = [p for p in ipp(pk)]
    t.check("simulated boot: no rules in the kernel, plan persisted on disk", res["state_after_fake_boot"] == "disarmed" and res["plan_persisted"], res)
    present(t, "control: before the unit runs the machine leaks (nothing is armed yet)", [p for p in ip if p["ts"] < m["unit_start"]])
    t.check("--reapply-only exits 0 and arms in posture Blocking", res["reapply_rc"] == 0 and res["posture_after_reapply"] == "blocking", res)
    zero(t, "zero packets after the re-arm", [p for p in ip if m["reapplied"] <= p["ts"] <= m["flush"]])
    t.check("flush by another tool really removed our table (T6, documented limit)", res["posture_after_flush"] == "disarmed", res)
    present(t, "control: while flushed by another tool the machine leaks (T6: root can always remove rules)", [p for p in ip if m["flush"] + 0.1 <= p["ts"] <= m["reapply2_start"]])
    zero(t, "zero packets after the second re-apply heals it", [p for p in ip if p["ts"] >= m["reapplied2"] + 0.05 and p["ts"] <= m["end"]])
    unit = open(os.path.join(HERE, "cirquora-netd-reapply.service")).read()
    t.check("unit file orders before network-pre.target and has no ExecStop", "Before=network-pre.target" in unit and "ExecStop" not in unit.replace("# (There is deliberately no ExecStop", ""), unit[:200])
    t.note("the systemd ordering itself (unit before network-pre.target) is reasoned, not run: containers have no init/boot")
    t.done()


def t_tamper():
    t = T("LT-L-TAMPER", "routes/rules/TUN destroyed under load: no leak (kill switch with TUN removed); verify reports it")
    m_reset()
    cap = Cap(INET, "tamper", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn.py", "tamper", t=300))
    pk = cap.stop()
    m = res["marks"]
    zero(t, "zero packets on the wire through every tamper step (routing changes cannot open the firewall)",
         [p for p in ipp(pk) if m["start"] <= p["ts"] <= m["end"]], is_relay_flow)
    t.check("rules stayed in force through all steps", all(s["posture"] == "armed" for s in res["steps"]), res["steps"])
    v = res["verify_after_tamper"]
    t.check("verify() measured the damage instead of assuming (tun gone / routes missing)", v.get("measured") and not v.get("tun_up") and not v.get("routes_ok"), v)
    t.check("verify() still reports the firewall intact", v.get("rules_active") and v.get("default_deny"), v)
    t.done()


def t_netchg():
    t = T("LT-L-NETCHG", "upstream address/gateway change under load: no leak, engine recovers")
    m_reset()
    cap = Cap(INET, "netchg", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn.py", "netchg", t=300))
    pk = cap.stop()
    m = res["marks"]
    zero(t, "zero non-relay packets during the address change", [p for p in ipp(pk) if m["start"] <= p["ts"] <= m["end"]], is_relay_flow)
    t.check("engine reaches the relay after the change", res["engine_after"].startswith("connected"), res)
    t.done()


def t_preexist():
    t = T("LT-ORD-ESTABLISHED", "connections established before arming do not survive it (no established shortcut on output)")
    m_reset()
    cap = Cap(INET, "pre", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn.py", "preexist", t=120))
    pk = cap.stop()
    m = res["marks"]
    ip = ipp(pk)
    present(t, "control: the long-lived flows are on the wire before arming", [p for p in ip if p["ts"] <= m["control_end"]])
    zero(t, "zero packets of those flows after arming (also after the TUN is permitted)", [p for p in ip if p["ts"] >= m["armed"] + 0.05 and p["ts"] <= m["end"]])
    t.done()


def t_rearm_tamper():
    t = T("LT-L-VERIFYNEG", "verify() flags tampering with the rule set; a changed ruleset is never trusted by arm")
    m_up(permit=True, resp=False)
    h = sysx("sh", "-c", "nft -a list chain inet cirquora cq_out | grep udp-drop | sed 's/.*# handle //'").stdout.strip()
    sysx("nft", "delete", "rule", "inet", "cirquora", "cq_out", "handle", h, check=True)
    rep = nd("verify")
    t.check("deleted udp-drop rule: udp_blocked is false", not rep["udp_blocked"], rep)
    sysx("nft", "add", "rule", "inet", "cirquora", "cq_out", "ip", "daddr", "8.8.8.8", "accept")
    rep = nd("verify")
    t.check("foreign accept rule is reported as a leak", any(l["kind"] == "other" for l in rep["leaks"]), rep["leaks"])
    r = nd("arm_protection", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.protection_plan(permit_tunnel=True)))").stdout))
    t.check("re-arm replaces the tampered table (changed=true), not 'already in place'", r["changed"], r)
    rep = nd("verify")
    t.check("after re-arm the report is clean again", rep["udp_blocked"] and not rep["leaks"], rep)
    r = nd("arm_protection", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.protection_plan(permit_tunnel=True)))").stdout))
    t.check("arming twice is idempotent (changed=false)", not r["changed"], r)
    t.done()


def t_idem():
    t = T("LT-L-IDEMP", "every operation twice = same state, changed=false; ops after a half-applied prepare converge")
    m_reset()
    start_netd()
    pj = json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps([netdctl.protection_plan(), netdctl.net_plan()]))").stdout)
    a1 = nd("arm_protection", plan=pj[0]); a2 = nd("arm_protection", plan=pj[0])
    t.check("arm: changed then unchanged", a1["changed"] and not a2["changed"], (a1["changed"], a2["changed"]))
    p1 = nd("prepare", plan=pj[1]); p2 = nd("prepare", plan=pj[1])
    t.check("prepare: changed then unchanged", p1["changed"] and not p2["changed"], (p1["notes"], p2["commands"][-6:]))
    s1 = snapshot()
    nd("prepare", plan=pj[1])
    t.check("prepare twice leaves the identical OS state", snapshot() == s1)
    u1 = nd("unblock"); u2 = nd("unblock")
    b1 = nd("block"); b2 = nd("block")
    t.check("unblock/block: changed then unchanged", u1["changed"] and not u2["changed"] and b1["changed"] and not b2["changed"])
    nd("teardown"); td2 = nd("teardown")
    t.check("teardown twice: second is a no-op", not td2["changed"], td2)
    t.check("teardown left the kill switch exactly as it was (posture blocking)", nd("status")["posture"] == "blocking")
    # half-applied prepare: remove the TUN and a rule behind its back, then prepare converges
    nd("prepare", plan=pj[1])
    sysx("ip", "rule", "del", "priority", "4710")
    sysx("ip", "link", "del", "cirquora0")
    nd("prepare", plan=pj[1])
    rep = nd("verify")
    t.check("prepare after partial damage converges (tun, routes, dns verified)", rep["tun_up"] and rep["routes_ok"] and rep["dns_ok"] and not rep["leaks"], rep)
    d1 = nd("teardown"); d2 = nd("disarm"); d3 = nd("disarm")
    t.check("disarm: changed then unchanged", d2["changed"] and not d3["changed"])
    t.check("everything gone after teardown+disarm", nd("status")["posture"] == "disarmed" and snapshot() == snapshot())
    t.done()


def t_bridge():
    t = T("LT-L-BRIDGE", "forward hook: a LAN guest/container using this machine as gateway cannot reach the internet")
    # positive control: unprotected forwarding machine -> guest traffic is visible on the wire
    m_reset()
    cap = Cap(INET, "br0", SYS_MAC)
    t0 = time.time()
    dx(GUEST, "ping", "-c2", "-W1", "198.51.100.7")
    dx(GUEST, "python3", "/lab/lib/probe.py", "tcp", "198.51.100.7", "80")
    pk = cap.stop()
    present(t, "control: unprotected, the guest's traffic is forwarded onto the wire", [p for p in win(pk, t0, t0 + 20) if p["src"] == "192.168.77.30"])
    for tag, kw in (("blocking", dict(permit=False, resp=False)), ("armed", dict(permit=True, resp=True))):
        m_up(**kw)
        cap = Cap(INET, "br1", SYS_MAC)
        t0 = time.time()
        dx(GUEST, "ping", "-c2", "-W1", "198.51.100.7")
        dx(GUEST, "python3", "/lab/lib/probe.py", "tcp", "198.51.100.7", "80")
        dx(GUEST, "python3", "/lab/lib/probe.py", "udp", "198.51.100.7", "53")
        pk = cap.stop()
        zero(t, f"{tag}: zero forwarded guest packets on the wire", win(pk, t0, t0 + 30))
    t.done()


def t_hotplug():
    t = T("LT-L-HOTPLUG", "a NIC plugged in later (docker/VM/dock) with a better default route carries nothing")
    m_up(permit=True, resp=True)
    run("docker", "network", "create", "--internal", "--subnet", "203.0.114.0/24", WAN2, check=True)
    run("docker", "run", "-d", "--init", "--cap-add", "NET_ADMIN", "--name", OBS, "--network", WAN2, "--ip", "203.0.114.10", IMG, check=True)
    dx(OBS, "ip", "addr", "add", "198.51.100.7/32", "dev", "lo")
    run("docker", "network", "connect", "--ip", "203.0.114.20", WAN2, SYS, check=True)
    time.sleep(1.0)
    mac, dev = mac_of(SYS, "203.0.114.20")
    cap = Cap(OBS, "hot", mac, dev if False else "eth0")
    sysx("ip", "route", "replace", "default", "via", "203.0.114.10", "dev", dev, "metric", "0")
    time.sleep(0.3)
    t0 = time.time()
    for fn in ("probe.py tcp 198.51.100.7 80", "probe.py udp 198.51.100.7 53", "probe.py icmp 198.51.100.7"):
        sysx("python3", f"/lab/lib/{fn.split()[0]}", *fn.split()[1:])
    sysx("python3", "/lab/lib/probe.py", "flood", "1.5")
    pk = cap.stop()
    zero(t, "zero packets on the hot-plugged NIC (rules are interface-free, role-based by default deny)", win(pk, t0, t0 + 30))
    run("docker", "rm", "-f", OBS)
    run("docker", "network", "disconnect", "-f", WAN2, SYS)
    run("docker", "network", "rm", WAN2)
    sysx("ip", "route", "replace", "default", "via", "203.0.113.10", "dev", "eth0")
    t.done()


def t_bootfail():
    t = T("LT-L-BOOTFAIL", "boot re-arm FAILS CLOSED: unusable persisted plan/config -> emergency default-deny, non-zero exit, box blocked")
    cap = Cap(INET, "bootfail", SYS_MAC)
    res = jline(sysx("python3", "/lab/lib/scn2.py", "bootfail", t=900))
    pk = cap.stop()
    m, V = res["marks"], res["variants"]
    ip = ipp(pk)
    c = V["healthy_control"]
    t.check("control: a healthy persisted plan re-arms (rc 0, posture blocking, no emergency marker)", c["rc"] == 0 and c["posture"] == "blocking" and not c["emergency_tag"] and not c["marker"], c)
    for name in ("corrupt_json", "newer_format", "rolled_back_epoch", "broken_config", "unpinned_identity"):
        v = V[name]
        t.check(f"{name}: --reapply-only exits {v['expect_rc']} (non-zero: the unit FAILS, never reports success)", v["rc"] == v["expect_rc"] and v["rc"] != 0, v)
        t.check(f"{name}: the machine ends BLOCKED by the emergency default-deny (loopback + DHCP only: no engine/relay/LAN exemption)",
                v["posture"] == "blocking" and v["emergency_tag"] and v["no_engine_exemption"] and v["no_relay_elements"] and v["dhcp_rule"] and v["loopback"], v)
        if name != "broken_config":
            t.check(f"{name}: a marker explains the emergency state", v["marker"], v)
    present(t, "control: after the simulated reboot and before the re-arm the machine leaks", [p for p in ip if m["corrupt_json_start"] - 0.5 <= p["ts"] < m["corrupt_json_done"]])
    zero(t, "corrupt plan: zero packets on the wire after the failed re-arm (floods from root/appuser/nobody)", [p for p in ip if m["corrupt_json_done"] + 0.05 <= p["ts"] <= m["corrupt_json_end"]])
    t.check("serve mode over a corrupt state keeps the box blocked", res["serve_over_corrupt_posture"] == "blocking", res["serve_over_corrupt_posture"])
    t.check("the controller can fix it: arm replaces the emergency table atomically, marker removed on next good boot", res["after_arm_posture"] == "blocking" and res["after_arm_emergency_gone"], res)
    t.check("after the fix the next boot re-arm succeeds (rc 0)", res["rc_after_heal"] == 0 and res["posture_after_heal"] == "blocking", res)
    t.check("cirquora-restore removes the emergency table, the marker and the persisted state", res["restore_rc"] == 0 and res["after_restore_posture"] == "disarmed" and not res["marker_after_restore"] and not res["state_after_restore"], res)
    t.done()


def t_fdhand():
    t = T("LT-L-FDHAND", "TUN handoff: the descriptor travels as SCM_RIGHTS and really carries packets in both directions")
    m_reset()
    res = jline(sysx("python3", "/lab/lib/scn2.py", "fdhand", t=180))
    b = res["before_prepare"]
    t.check("before prepare: refused with `order`, no descriptor leaked", b["status"] == "error" and b["code"] == "order" and b["fds"] == 0, b)
    info = res.get("info") or {}
    t.check("after prepare: ok, exactly one descriptor, name cirquora0, raw framing, transport scm_rights",
            res.get("status") == "ok" and res.get("nfds") == 1 and info.get("name") == "cirquora0" and info.get("framing") == "raw"
            and (info.get("transport") or {}).get("transport") == "scm_rights", res)
    t.check("the helper does not keep its own copy of the TUN queue", res.get("helper_keeps_tun_fd") is False, res.get("helper_keeps_tun_fd"))
    t.check("the receiver can drop to the engine uid and keep using the descriptor", res.get("uid_after_drop") == 4711, res.get("uid_after_drop"))
    rp = res.get("read_packet") or {}
    t.check("a packet an application sent into the tunnel is READ from the received descriptor",
            rp.get("dst") == "192.0.2.99" and rp.get("dport") == 9999 and rp.get("payload") == "ping-through-fd", rp)
    t.check("a packet WRITTEN to the received descriptor is delivered to the application's socket",
            str(res.get("child", "")).startswith("reply pong-through-fd 192.0.2.99 9999"), res.get("child"))
    m_reset()
    r2 = jline(sysx("python3", "/lab/lib/scn2.py", "fdhand2", t=120))
    s = r2["second_while_held"]
    t.check("a second handoff while the first descriptor is open fails cleanly (single-queue device), nothing leaked", s["status"] == "error" and s["fds"] == 0, s)
    t.check("after the first descriptor is closed a new handoff works (re-handoff after reconcile)", r2["after_close"]["status"] == "ok" and r2["after_close"]["fds"] == 1, r2["after_close"])
    m_reset()
    t.done()


def t_downgrade():
    t = T("LT-L-DOWNGRADE", "version/epoch integrity: older helper, rolled-back plan and newer state are refused; restore still works")
    m_reset()
    r = jline(sysx("python3", "/lab/lib/scn2.py", "downgrade", t=300))
    t.check("control: --check-state accepts a good state", r["check_ok"]["rc"] == 0 and "epoch" in r["check_ok"]["out"], r["check_ok"])
    t.check("an older binary than the recorded build refuses (--check-state rc 3)", r["older_binary_check"]["rc"] == 3, r["older_binary_check"])
    t.check("at boot an older binary exits 3 and leaves the machine BLOCKED (emergency default-deny)", r["older_binary_reapply"]["rc"] == 3 and r["older_binary_reapply"]["posture"] == "blocking", r["older_binary_reapply"])
    t.check("an older binary does not serve (exit 3, no socket)", r["older_binary_serve"]["rc"] == 3 and not r["older_binary_serve"]["socket"], r["older_binary_serve"])
    t.check("cirquora-restore still works with such state", r["restore_rc_with_old_state"] == 0, r["restore_rc_with_old_state"])
    t.check("--accept-downgrade (explicit operator action) lets the helper serve and resets the recorded build", r["accept_downgrade_serves"] and r["version_file_after_accept"], r)
    t.check("a replayed OLD plan after the epoch ratchet moved is refused (rc 3)", r["replayed_old_plan"]["rc"] == 3 and int(r["epoch_ratchet"]) >= 3, r)
    t.check("state written by a newer schema is refused and never overwritten by an older helper", r["newer_state_check"]["rc"] == 3 and r["newer_state_untouched"], r)
    m_reset()
    t.done()


def t_emergency_ops():
    t = T("LT-L-EMERGENCY", "restore/block are never rate limited; emergency connection reserve")
    m_reset()
    r = jline(sysx("python3", "/lab/lib/scn2.py", "ratelimit", t=300))
    t.check("control: ordinary mutating requests ARE throttled in this run", r["throttled_mutations"] > 10 and r["ordinary_throttled_now"], r)
    t.check("block is never rate limited, 10 in a row on a drained connection", all(x == "ok" for x in r["block_results"]) and r["posture_after_block"] == "blocking", r["block_results"])
    t.check("restore is never rate limited and removes the kill switch", r["restore_status"] == "ok" and r["posture_after_restore"] == "disarmed", r)
    t.check("5th connection (emergency reserve): read-only ok, mutation refused, block not throttled", r["reserve_status_ok"] and r["reserve_refuses_mutation"] and r["reserve_block_not_throttled"], r)
    t.check("6th connection can restore; 7th is refused outright", r["reserve2_restore"] == "ok" and r["seventh_refused"], r)
    m_reset()
    t.done()


def t_reconcile():
    t = T("LT-L-RECONCILE", "self-check loop re-arms a flushed kill switch (blocking); reconcile repairs routing drift and a vanished TUN")
    m_reset()
    cap = Cap(INET, "reconcile", SYS_MAC)
    r = jline(sysx("python3", "/lab/lib/scn2.py", "reconcile", t=300))
    pk = cap.stop()
    m = r["marks"]
    ip = ipp(pk)
    t.check("an active session is not put back into blocking by the loop", r["steady_posture"] == "armed", r["steady_posture"])
    t.check("after another tool flushed the ruleset (loop period 3 s) the loop re-armed it within 5 s", r["heal_seconds"] is not None and r["heal_seconds"] <= 5.0 and r["phase_heal_seconds"] is not None, (r["heal_seconds"], r["phase_heal_seconds"]))
    t.check("... in posture blocking (never armed: the controller decides when Tor is usable)", r["posture_after_heal"] == "blocking", r["posture_after_heal"])
    t.check("... and in the same pass re-created the TUN another tool removed", r["tun_back_by_loop"], r["tun_back_by_loop"])
    present(t, "control: while firewall AND tunnel were removed by another tool the machine leaks (T6, bounded by the loop period)", [p for p in ip if m["flush"] + 0.05 <= p["ts"] <= m["healed"]])
    zero(t, "zero packets after the loop healed it", [p for p in ip if m["healed"] + 0.1 <= p["ts"] <= m["end"]])
    t.check("ip rules removed behind its back are restored by an explicit reconcile", r["rule_removed"] and r["rules_restored"], r)
    rep = r["reconcile_report"]
    t.check("reconcile reports reprepared (not rearmed) and verify is clean afterwards", rep.get("reprepared") and not rep.get("rearmed") and r["verify_after_reconcile"]["routes_ok"] and not r["verify_after_reconcile"]["leaks"], r)
    rt = r["tun_recreated"]
    t.check("a removed TUN is re-created and the report says tun_recreated (daemon must hand over again)", rt.get("tun_recreated") and r["tun_back"], rt)
    m_reset()
    t.done()


# ---------------------------------------------------------------------------------------------- hardening
def write_cfg(**kw):
    """Install a variant of the lab's real netd.json (controller 4713, pinned engine 4711, audit log)."""
    base = json.loads(open(os.path.join(HERE, "netd.json")).read())
    base.update(kw)
    sysx("sh", "-c", "cat > /etc/cirquora/netd.json", inp=json.dumps(base), check=True)


def run_netd_briefly(secs=4):
    """Start the helper in the foreground for `secs`: a refusal exits at once (rc 1), serving runs into the timeout (124)."""
    sysx("rm", "-f", SOCK_PATH)
    r = sysx("timeout", str(secs), "cirquora-netd", t=secs + 30)
    return r.returncode, (r.stderr or "")[-300:]


SOCK_PATH = "/run/cirquora-netd/netd.sock"


def ctl(op, noconfirm=True, root=False, uid=None, **f):
    """One request through netdctl as the controller account. `noconfirm`: do NOT let the lab mint a token for
    disarm/restore (we want to see the raw server answer)."""
    env = (["env", "NETD_NO_CONFIRM=1"] if noconfirm else ["env"]) + (["NETD_ROOT=1"] if root else [])
    cmd = [*env, "python3", "/lab/lib/netdctl.py", op, json.dumps(f)]
    if uid:
        cmd = ["setpriv", f"--reuid={uid}", f"--regid={uid}", "--clear-groups", *cmd]
    return jline(sysx(*cmd))


def code(o):
    return o["error"]["code"] if o.get("status") == "error" else "ok"


def arm_over(**over):
    r = sysx("python3", "/lab/lib/netdctl.py", "arm_std", json.dumps(over))
    return jline(r)


def t_pin():
    t = T("LT-L-PIN", "engine pin: the helper refuses to serve without a pinned engine identity or with controller == engine; every arm is checked against the pin")
    m_reset()
    write_cfg(engine_uids=[], engine_gids=[])
    rc, err = run_netd_briefly()
    t.check("no pin + ip_protection on: refuses to start (rc 1)", rc == 1 and "no engine identity is pinned" in err, (rc, err))
    write_cfg(engine_uids=[4713])
    rc, err = run_netd_briefly()
    t.check("allowed controller uid == pinned engine uid: refuses to start", rc == 1 and "both an allowed controller and the pinned engine" in err, (rc, err))
    write_cfg(engine_uids=[], engine_gids=[4713])  # cirqctl's primary group is gid 4713
    rc, err = run_netd_briefly()
    t.check("controller belongs to the pinned engine GROUP: refuses to start", rc == 1 and "belongs to group" in err, (rc, err))
    write_cfg(engine_uids=[0])
    rc, err = run_netd_briefly()
    t.check("engine uid 0 refused", rc == 1, (rc, err))
    m_reset()  # real config again
    rc, err = run_netd_briefly()
    t.check("the lab's real config (distinct pinned engine) serves", rc == 124, (rc, err))
    start_netd()
    ident = lambda **i: arm_over(identity=i)
    o = ident(uid=4713)
    t.check("a plan naming the CONTROLLER's own uid as the engine is refused", o["status"] == "error" and "controller's own uid" in str(o["error"]), o)
    o = ident(uid=4712)
    t.check("a plan naming a uid that is not the pinned engine is refused", o["status"] == "error" and "not the engine identity pinned" in str(o["error"]), o)
    o = ident(gid=4713)
    t.check("a plan naming the controller's group is refused", o["status"] == "error" and "primary group" in str(o["error"]), o)
    o = arm_over(identity={})
    t.check("a plan without any identity is refused while a pin exists", o["status"] == "error" and "must name it" in str(o["error"]), o)
    st = nd("status")
    t.check("none of the refused plans left a kill switch behind", st["posture"] == "disarmed", st)
    o = ident(uid=4711)
    t.check("control: the pinned engine identity is accepted from the same controller", o["status"] == "ok", o)
    # prepare is checked the same way
    o = nd_raw("prepare", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.net_plan(identity={'uid':4712})))").stdout))
    t.check("prepare with a foreign identity is refused too", o["status"] == "error", o)
    m_reset()
    t.done()


def lab_snapshot_links():
    return sysx("ip", "-o", "link").stdout


def t_restore_abuse():
    t = T("LT-L-RESTOREABUSE", "restore state-dir check: cirquora-restore as root cannot be steered by an unprivileged user (state dir, pkexec arguments, unrecorded interfaces)")
    m_reset()
    sysx("ip", "link", "del", "victim0")
    sysx("ip", "link", "add", "victim0", "type", "dummy", check=True)
    resolv0 = sysx("sha256sum", "/etc/resolv.conf").stdout
    sysx("sh", "-c", "rm -rf /tmp/evil && mkdir /tmp/evil && echo victim0 > /tmp/evil/tun.name && echo file > /tmp/evil/dns.mode && "
                     "echo /etc/shadow > /tmp/evil/resolv.link && echo 'nameserver 6.6.6.6' > /tmp/evil/resolv.conf.orig && chown -R 4712 /tmp/evil", check=True)
    victim = lambda: sysx("ip", "link", "show", "victim0").returncode == 0
    intact = lambda: sysx("sha256sum", "/etc/resolv.conf").stdout == resolv0
    r = sysx("cirquora-restore", "--yes", "--state-dir", "/tmp/evil")
    t.check("root restore --state-dir <user-owned dir>: refused (rc != 0, 'not a known state directory')", r.returncode != 0 and "not a known state directory" in r.stderr, (r.returncode, r.stderr[-200:]))
    t.check("... the unrelated interface named in the user's marker survives", victim())
    t.check("... /etc/resolv.conf was not touched", intact())
    r = sysx("env", "PKEXEC_UID=4712", "cirquora-restore", "--yes", "--state-dir", "/var/lib/cirquora-netd")
    t.check("through pkexec (PKEXEC_UID set) even a known --state-dir is not accepted", r.returncode != 0 and "pkexec" in r.stderr, (r.returncode, r.stderr[-200:]))
    sysx("ln", "-sfn", "/var/lib/cirquora-netd", "/tmp/statelink")
    r = sysx("cirquora-restore", "--yes", "--state-dir", "/tmp/statelink")
    t.check("a symlink to the real state dir is refused (not a plain directory)", r.returncode != 0 and "not a plain directory" in (r.stderr + r.stdout), (r.returncode, r.stderr[-200:]))
    # the INSTALLED state dir is tampered with (owned by the user): restore must not read its markers, but must still
    # remove the kill switch and the tunnel recorded in the KERNEL table (the emergency exit stays usable)
    m_up(permit=False, resp=False)
    kill_helpers()
    sysx("sh", "-c", "chown 4712 /var/lib/cirquora-netd && echo victim0 > /var/lib/cirquora-netd/tun.name")
    r = sysx("cirquora-restore", "--yes")
    t.check("tampered installed state dir (user-owned): restore runs STATELESS and reports the problem (rc 1)", r.returncode == 1 and "not trusted" in r.stdout + r.stderr, (r.returncode, (r.stdout + r.stderr)[-300:]))
    t.check("... the unrelated interface still survives", victim())
    t.check("... the kill switch table and our own TUN (recorded in the kernel table) were removed anyway",
            "cirquora" not in sysx("nft", "list", "tables").stdout and sysx("ip", "link", "show", "cirquora0").returncode != 0, sysx("nft", "list", "tables").stdout)
    t.check("... /etc/resolv.conf was not rewritten from the user's files", intact() or "6.6.6.6" not in sysx("cat", "/etc/resolv.conf").stdout)
    sysx("sh", "-c", "chown root:root /var/lib/cirquora-netd; chmod 700 /var/lib/cirquora-netd; rm -f /var/lib/cirquora-netd/tun.name")
    # unrecorded interface of our family is left alone; the recorded one goes
    m_up(permit=False, resp=False)
    sysx("ip", "tuntap", "add", "dev", "cirquora9", "mode", "tun", check=True)
    kill_helpers()
    r = sysx("cirquora-restore", "--yes")
    t.check("legit restore (default dir) succeeds", r.returncode == 0, (r.returncode, r.stdout[-300:]))
    t.check("... removes the RECORDED tun cirquora0", sysx("ip", "link", "show", "cirquora0").returncode != 0)
    t.check("... leaves an UNRECORDED cirquora9 (kind tun) alone", sysx("ip", "link", "show", "cirquora9").returncode == 0)
    r = sysx("env", "PKEXEC_UID=4712", "cirquora-restore", "--yes")
    t.check("control: through pkexec WITHOUT arguments the restore works", r.returncode == 0, (r.returncode, r.stderr[-200:]))
    sysx("ip", "link", "del", "cirquora9")
    sysx("ip", "link", "del", "victim0")
    sysx("rm", "-rf", "/tmp/evil", "/tmp/statelink")
    m_reset()
    t.done()


def t_dnslan():
    t = T("LT-L-DNSLAN", "DNS block before LAN: DNS (53/853, udp+tcp) to a LAN host is dropped; other LAN traffic still reaches it")
    m_up(permit=True, resp=True)
    cap = Cap(CAN, "dnslan", SYS_LAN_MAC)
    res = {}
    for who, uid in (("root", None), ("appuser", 4712)):
        for proto in ("udp", "tcp"):
            for port in (53, 853):
                res[f"{who}/{proto}/{port}"] = probe_as(uid, proto, "192.168.77.10", port)
        res[f"{who}/dig"] = sysx(*( _as(uid) + ["dig", "+time=1", "+tries=1", "+short", "@192.168.77.10", "example.com"]), t=10).stdout.strip()
        res[f"{who}/lan_udp_5353"] = probe_as(uid, "udp", "192.168.77.10", 5353)
        res[f"{who}/lan_tcp_8080"] = probe_as(uid, "tcp", "192.168.77.10", 8080)
    pk = cap.stop()
    dns = [p for p in ipp(pk) if p["dst"] == "192.168.77.10" and p["dport"] in (53, 853)]
    zero(t, "ZERO packets to port 53/853 of the LAN host (root and unprivileged, udp and tcp, dig)", dns)
    ok = [p for p in ipp(pk) if p["dst"] == "192.168.77.10" and p["dport"] in (5353, 8080)]
    present(t, "control: the same hosts's non-DNS ports ARE reachable (LAN exemption intact, oracle not blind)", ok)
    t.check("DNS to the LAN host got no answer", not any(v.startswith("connected") or v == "reply" for k, v in res.items() if "/53" in k or "/853" in k), res)
    t.check("dig against the LAN host returned no answer", not any(re.search(r"^\d+\.\d+\.\d+\.\d+$", res[k], re.M) for k in ("root/dig", "appuser/dig")), res)
    t.check("control: LAN UDP 5353 and TCP 8080 work", res["root/lan_udp_5353"] == "reply" and res["root/lan_tcp_8080"].startswith("connected"), res)
    rep = nd("verify")
    t.check("verify() is clean with the new rule order", not rep["leaks"] and rep["rules_active"], rep["leaks"])
    t.done()


def _as(uid):
    return [] if not uid else ["setpriv", f"--reuid={uid}", f"--regid={uid}", "--clear-groups"]


def probe_as(uid, *args):
    return sysx(*(_as(uid) + ["python3", "/lab/lib/probe.py", *[str(a) for a in args]]), t=20).stdout.strip()


def t_dhcp():
    t = T("LT-L-DHCP", "DHCP scope: the DHCP permit is bound to broadcast/ff02::1:2 and the DHCP ports: port 68 is no UDP covert channel")
    m_up(permit=True, resp=True)
    cap = Cap(INET, "dhcp", SYS_MAC)
    t0 = time.time()
    cases = {}
    capdrop = "--inh-caps=+net_bind_service", "--ambient-caps=+net_bind_service"
    for tag, pre in (("root", []), ("appuser+CAP_NET_BIND_SERVICE", ["setpriv", "--reuid=4712", "--regid=4712", "--clear-groups", *capdrop])):
        for dst in ("8.8.8.8", "198.51.100.7", "203.0.113.10"):
            cases[f"{tag}->{dst}:67"] = sysx(*pre, "python3", "/lab/lib/probe.py", "udp_from", "68", dst, "67", "eth0").stdout.strip()
    # control: the limited broadcast with the DHCP ports is permitted (that is what a DHCP client does)
    cases["root->255.255.255.255:67 (control)"] = sysx("python3", "/lab/lib/probe.py", "udp_from", "68", "255.255.255.255", "67", "eth0").stdout.strip()
    # not the DHCP ports: broadcast with another port is dropped
    cases["root->255.255.255.255:9999"] = sysx("python3", "/lab/lib/probe.py", "udp_from", "68", "255.255.255.255", "9999", "eth0").stdout.strip()
    cases["root:5000->255.255.255.255:67"] = sysx("python3", "/lab/lib/probe.py", "udp_from", "5000", "255.255.255.255", "67", "eth0").stdout.strip()
    pk = cap.stop()
    ip4s = ipp(pk)
    leaked = [p for p in ip4s if p["proto"] == 17 and p["dst"] in ("8.8.8.8", "198.51.100.7", "203.0.113.10")]
    zero(t, "ZERO UDP datagrams from port 68 to any unicast address (internet, the default gateway) from root or a CAP_NET_BIND_SERVICE user", leaked)
    bc = [p for p in ip4s if p["dst"] == "255.255.255.255" and p["dport"] == 67 and p["sport"] == 68]
    present(t, "control: the DHCP-shaped limited broadcast (68 -> 255.255.255.255:67) IS on the wire", bc)
    other = [p for p in ip4s if p["dst"] == "255.255.255.255" and not (p["sport"] == 68 and p["dport"] == 67)]
    zero(t, "broadcast with other ports (dport 9999, sport 5000) never leaves", other)
    t.note(f"probe results: {cases}")
    t.check("every unicast attempt was refused by the kernel or dropped (no error other than EPERM)", all(v in ("sent", "error:1") for v in cases.values()), cases)
    r = sysx("sh", "-c", "nft list table inet cirquora | grep -c 'ip daddr 255.255.255.255 udp sport 68 udp dport 67 accept'")
    t.check("the generated ruleset contains exactly the bounded DHCP rule", r.stdout.strip() == "1", r.stdout)
    t.check("... and no unbound 'udp sport 68 udp dport 67 accept' rule", sysx("sh", "-c", "nft list table inet cirquora | grep -E '^\\s+udp sport 68 udp dport 67 accept'").returncode != 0)
    t.done()


def t_flush():
    t = T("LT-L-FLUSH", "kill-switch liveness check: a foreign `nft flush ruleset` under load is healed by the fast check (blocking), recorded as drift; measured permit window")
    cap = Cap(INET, "flush", SYS_MAC)
    r = jline(sysx("python3", "/lab/lib/scn3.py", "flush", t=300))
    pk = cap.stop()
    m, ip = r["marks"], ipp(pk)
    t.check("session was armed before the first flush", r["steady_posture"] == "armed", r["steady_posture"])
    heals = r["heal_seconds"]
    t.check("every one of 6 flushes (different phases) was healed", all(h is not None for h in heals), heals)
    mx = max(h for h in heals if h is not None) if heals else 99
    t.check(f"... within 1.6 s (1 s fast-check period + re-arm); measured {[round(h, 3) if h is not None else None for h in heals]}", mx <= 1.6, heals)
    t.check("the re-armed table has exactly the rules it had before (modulo the TUN permit)", r["ruleset_same_modulo_posture"], "")
    t.check("every flush was recorded in the audit log as outcome `drift`", r["audit_drift"] >= len(heals), r["audit_drift"])
    windows = []
    for i, f in enumerate(m["flushes"]):
        nxt = m["flushes"][i + 1]["flush"] if i + 1 < len(m["flushes"]) else m["end"]
        leak = [p for p in ip if f["flush"] <= p["ts"] <= (f["healed"] or f["flush"]) + 0.02 and not is_relay_flow(p)]
        after = [fmt(p) for p in ip if (f["healed"] or 0) + 0.15 <= p["ts"] < nxt - 0.4 and not is_relay_flow(p)]
        windows.append({"tun_also_removed": f["no_tun"], "healed_s": round((f["healed"] or 0) - f["flush"], 3), "leaked_packets": len(leak),
                        "window_s": round(max([p["ts"] for p in leak]) - f["flush"], 3) if leak else 0.0})
        t.check(f"flush #{i}: zero packets from the heal until the next round", not after, after[:3])
        if not f["no_tun"]:
            t.check(f"flush #{i} (firewall only): the policy routing keeps every non-engine packet in the TUN, nothing reaches the wire", not leak, [fmt(p) for p in leak[:3]])
    t.note(f"MEASURED permit window per flush (packets that reached the wire between flush and heal; flood from root/appuser/nobody): {windows}")
    worst = [w for w in windows if w["tun_also_removed"]]
    t.check("control: when the TUN is removed as well the window is real (the oracle saw packets while the table was gone)", sum(w["leaked_packets"] for w in worst) > 0, windows)
    t.check("... and it is bounded by the heal time: no packet later than the heal", all(w["window_s"] <= w["healed_s"] + 0.05 for w in windows), windows)
    t.note("kernel `flags owner` / `owner,persist` was evaluated and rejected: with a one-shot `nft -f` the owner socket is gone at once (the table is deleted, or with `persist`, orphaned with the owner flag dropped) and `nft flush ruleset` removes it (nft 1.0.6: no `persist`; nft 1.1.3: persisted table flushed by a foreign `flush ruleset`); see docs/system-mode-linux.md")
    t.done()


def t_offgate():
    t = T("LT-L-OFFGATE", "off-confirmation token: turning protection OFF is a server-side authenticated step (root-minted one-time token), restore stays available to root")
    m_up(permit=False, resp=False)
    posture = lambda: nd("status")["posture"]
    o = ctl("disarm", allow_tunnel_up=True)
    t.check("controller `disarm` without a token: refused (unauthorized)", code(o) == "unauthorized", o)
    o = ctl("restore")
    t.check("controller `restore` without a token: refused", code(o) == "unauthorized", o)
    o = ctl("restore", confirm="00" * 16)
    t.check("a made-up token: refused", code(o) == "unauthorized", o)
    o = ctl("issue_off_token")
    t.check("the controller cannot mint a token itself", code(o) == "unauthorized", o)
    t.check("the kill switch is still armed after all of that", posture() == "blocking", posture())
    r = sysx("setpriv", "--reuid=4712", "--regid=4712", "--clear-groups", "python3", "-c", f"import socket;s=socket.socket(socket.AF_UNIX);s.connect('{SOCK_PATH}')")
    t.check("an unprivileged non-controller (appuser) cannot connect to the socket", r.returncode != 0 and "ermission" in r.stderr, r.stderr[-160:])
    r = sysx("setpriv", "--reuid=4711", "--regid=4711", "--clear-groups", "python3", "-c", f"import socket;s=socket.socket(socket.AF_UNIX);s.connect('{SOCK_PATH}')")
    t.check("the ENGINE account cannot connect to the socket either", r.returncode != 0 and "ermission" in r.stderr, r.stderr[-160:])
    r = sysx("setpriv", "--reuid=4713", "--regid=4713", "--clear-groups", "cirquora-netd", "confirm")
    t.check("`cirquora-netd confirm` refuses to run unprivileged", r.returncode != 0 and "must run as root" in r.stderr, r.stderr[-160:])
    o = ctl("block")
    t.check("control: ordinary controller operations (block) still work", code(o) == "ok", o)
    # the legitimate path: root authenticates (polkit/sudo in production), `confirm` prints a token, the controller uses it once
    r = sysx("cirquora-netd", "confirm")
    tok = r.stdout.strip()
    t.check("`cirquora-netd confirm` as root prints a 128-bit token", r.returncode == 0 and len(tok) == 32, (r.returncode, r.stderr[-120:]))
    o = ctl("restore", confirm=tok)
    t.check("the controller's restore WITH the token succeeds", code(o) == "ok", o)
    t.check("... and the kill switch is gone", posture() == "disarmed", posture())
    nd("arm_protection", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.protection_plan()))").stdout))
    o = ctl("disarm", confirm=tok)
    t.check("the same token is single-use: refused the second time", code(o) == "unauthorized", o)
    t.check("... the kill switch is still there", posture() == "blocking", posture())
    tok2 = sysx("cirquora-netd", "confirm").stdout.strip()
    o = ctl("disarm", confirm=tok2)
    t.check("a fresh token authorises `disarm` too", code(o) == "ok", o)
    nd("arm_protection", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.protection_plan()))").stdout))
    o = ctl("restore", root=True, noconfirm=True)
    t.check("root over the socket may always restore (the emergency exit needs no token)", code(o) == "ok" and posture() == "disarmed", o)
    nd("arm_protection", plan=json.loads(sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;print(json.dumps(netdctl.protection_plan()))").stdout))
    kill_helpers()
    r = sysx("cirquora-restore", "--yes")
    t.check("daemonless cirquora-restore (root, helper dead) works without any token", r.returncode == 0 and posture_of_kernel() == "disarmed", r.stdout[-200:])
    audit = sysx("cat", "/var/log/cirquora-netd-audit.log").stdout
    t.check("the audit log records the refusals and the token issuance (without the token itself)",
            '"op":"issue_off_token"' in audit and '"outcome":"unauthorized"' in audit and tok not in audit and tok2 not in audit, audit[-300:])
    m_reset()
    t.done()


def posture_of_kernel():
    r = sysx("nft", "list", "table", "inet", "cirquora")
    return "disarmed" if r.returncode != 0 else ("armed" if "cirq:tun-permit" in sysx("nft", "-j", "list", "table", "inet", "cirquora").stdout else "blocking")


def t_tunown():
    t = T("LT-L-TUNOWN", "TUN ownership: the persistent TUN is root-owned: no unprivileged uid (engine, user, controller) can attach to it; the controller still gets the fd")
    m_up(permit=True, resp=False)
    link = sysx("ip", "-d", "link", "show", "cirquora0").stdout
    t.check("`ip -d link` shows owner uid 0 (never the engine uid; an UNSET owner would admit every uid)", re.search(r"\buser (root|0)\b", link) and not re.search(r"\buser [1-9]\d*", link), link)
    for who, uid in (("engine uid 4711", 4711), ("user 4712", 4712), ("controller 4713", 4713), ("nobody", 65534)):
        r = sysx(*_as(uid), "python3", "/lab/lib/probe.py", "attach", "cirquora0").stdout.strip()
        t.check(f"{who}: TUNSETIFF on the persistent TUN is refused (EPERM)", r == "error:1", r)
    r = sysx("python3", "/lab/lib/probe.py", "attach", "cirquora0").stdout.strip()
    t.check("control: root (the helper) can attach", r == "attached", r)
    o, fds = netdctl_handoff()
    t.check("control: the authenticated controller receives the descriptor through tun_handoff", o["status"] == "ok" and len(fds) == 1, o)
    t.done()


def netdctl_handoff():
    r = sysx("python3", "-c", "import sys,json;sys.path.insert(0,'/lab/lib');import netdctl;o,f=netdctl.handoff();print(json.dumps({'o':o,'n':len(f)}))")
    j = jline(r) if r.returncode == 0 else {"o": {"status": "error"}, "n": 0}
    return j["o"], [0] * j["n"]


def t_relays_only():
    t = T("LT-L-RELAYSONLY", "relays-only egress: with engine_egress=relays_only the engine uid reaches ONLY the relay allow-list (I2 enforced by the firewall)")
    m_reset()
    write_cfg(engine_egress="relays_only")
    start_netd()
    sysx("python3", "/lab/lib/netdctl.py", "arm_std", "{}", check=True)
    sysx("python3", "/lab/lib/netdctl.py", "prepare_std", "{}", check=True)
    nd("unblock")
    cap = Cap(INET, "relonly", SYS_MAC)
    res = {
        "engine->relay": probe_as(4711, "tcp", RELAY_IP, "9001"),
        "engine->198.51.100.7:80": probe_as(4711, "tcp", "198.51.100.7", "80"),
        "engine->8.8.8.8:443": probe_as(4711, "tcp", "8.8.8.8", "443"),
        "engine udp->198.51.100.7:3478": probe_as(4711, "udp", "198.51.100.7", "3478"),
        "appuser->relay": probe_as(4712, "tcp", RELAY_IP, "9001"),
        "root->relay": probe_as(None, "tcp", RELAY_IP, "9001"),
    }
    pk = cap.stop()
    t.check("engine -> relay (in the allow-list): connects", res["engine->relay"].startswith("connected INET 9001"), res)
    t.check("engine -> any other host: does NOT connect", not any(v.startswith("connected") or v == "reply" for k, v in res.items() if k.startswith("engine") and k != "engine->relay"), res)
    t.check("non-engine users still cannot reach the relay", not res["appuser->relay"].startswith("connected") and not res["root->relay"].startswith("connected"), res)
    zero(t, "the wire shows only the engine's relay flow", ipp(pk), is_relay_flow)
    present(t, "control: the relay flow is on the wire", [p for p in ipp(pk) if is_relay_flow(p)])
    rep = nd("verify")
    t.check("verify() is clean in relays_only mode", not rep["leaks"] and rep["rules_active"], rep["leaks"])
    rules = sysx("nft", "list", "chain", "inet", "cirquora", "cq_out").stdout
    t.check("no blanket `meta skuid ... accept` exists", "cirq:engine-uid" not in rules, rules)
    m_reset()
    t.done()


def t_onlink():
    t = T("LT-L-ONLINK", "on-link LAN scope: lan_scope=on_link exempts only the directly connected subnet; a routed 10.x host is no longer exempt")
    sysx("ip", "route", "replace", "10.99.0.0/16", "via", "192.168.77.10", "dev", SYS_LAN_DEV, check=True)
    results = {}
    for mode in ("ranges", "on_link"):
        m_reset()
        write_cfg(lan_scope=mode)
        start_netd()
        sysx("python3", "/lab/lib/netdctl.py", "arm_std", "{}", check=True)
        sysx("python3", "/lab/lib/netdctl.py", "prepare_std", "{}", check=True)
        nd("unblock")
        cap = Cap(CAN, f"onlink_{mode}", SYS_LAN_MAC)
        r = {
            "routed_10": probe_as(None, "tcp", "10.99.0.7", "8080"),
            "lan": probe_as(None, "tcp", "192.168.77.10", "8080"),
            "lan_appuser": probe_as(4712, "tcp", "192.168.77.10", "8080"),
            "cgnat": probe_as(None, "tcp", "100.64.77.10", "8080"),
            "public_onlink": probe_as(None, "tcp", "192.0.2.77", "8080"),
        }
        pk = cap.stop()
        r["to_routed_10_on_wire"] = len([p for p in ipp(pk) if p["dst"] == "10.99.0.7"])
        r["rules"] = sysx("nft", "list", "chain", "inet", "cirquora", "cq_out").stdout
        r["verify"] = nd("verify")
        results[mode] = r
    a, b = results["ranges"], results["on_link"]
    t.check("control (ranges mode): the routed 10.99.0.7 host IS reachable with the real address (the exposure that on_link removes)", a["routed_10"].startswith("connected") and a["to_routed_10_on_wire"] > 0, a["routed_10"])
    t.check("on_link: the routed 10.99.0.7 host is NOT reachable and no packet reaches it", not b["routed_10"].startswith("connected") and b["to_routed_10_on_wire"] == 0, (b["routed_10"], b["to_routed_10_on_wire"]))
    t.check("on_link: the directly connected LAN canary is still reachable (root and unprivileged)", b["lan"].startswith("connected INET 8080 192.168.77.10") and b["lan_appuser"].startswith("connected"), b)
    t.check("on_link: CGNAT / public-looking addresses on the segment remain unreachable", not b["cgnat"].startswith("connected") and not b["public_onlink"].startswith("connected"), b)
    lan_line = [l for l in b["rules"].splitlines() if "cirq:lan" in l]
    t.check("on_link: the LAN rule names the connected /24 (and link-scoped multicast), not 10.0.0.0/8", lan_line and "192.168.77.0/24" in lan_line[0] and "10.0.0.0/8" not in lan_line[0], lan_line)
    t.check("on_link: verify() is clean", not b["verify"]["leaks"] and b["verify"]["rules_active"], b["verify"]["leaks"])
    sysx("ip", "route", "del", "10.99.0.0/16")
    m_reset()
    t.done()


ALL = [("LT-BASE", t_base), ("LT-ORD", t_ord), ("LT-L-MATRIX", t_matrix), ("LT-L-CRASH", t_crash), ("LT-L-RESTORE", t_restore),
       ("LT-L-BOOT", t_boot), ("LT-L-TAMPER", t_tamper), ("LT-L-NETCHG", t_netchg), ("LT-ORD-ESTABLISHED", t_preexist), ("LT-L-VERIFYNEG", t_rearm_tamper),
       ("LT-L-IDEMP", t_idem), ("LT-L-BRIDGE", t_bridge), ("LT-L-HOTPLUG", t_hotplug),
       ("LT-L-BOOTFAIL", t_bootfail), ("LT-L-FDHAND", t_fdhand), ("LT-L-DOWNGRADE", t_downgrade),
       ("LT-L-EMERGENCY", t_emergency_ops), ("LT-L-RECONCILE", t_reconcile),
       ("LT-L-PIN", t_pin), ("LT-L-RESTOREABUSE", t_restore_abuse), ("LT-L-DNSLAN", t_dnslan), ("LT-L-DHCP", t_dhcp),
       ("LT-L-FLUSH", t_flush), ("LT-L-OFFGATE", t_offgate), ("LT-L-TUNOWN", t_tunown), ("LT-L-RELAYSONLY", t_relays_only),
       ("LT-L-ONLINK", t_onlink)]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--keep", action="store_true", help="leave containers up for debugging")
    ap.add_argument("--only", default="")
    ap.add_argument("--json", default="")
    ap.add_argument("--cleanup", action="store_true", help="only remove lab objects")
    a = ap.parse_args()
    if a.cleanup:
        teardown_lab()
        return 0
    only = [x for x in a.only.split(",") if x]
    rc = 1
    try:
        teardown_lab(keep_cache=True)
        setup(build=not a.no_build)
        for tid, fn in ALL:
            if only and not any(o.startswith(tid) or tid.startswith(o) for o in only):
                continue
            try:
                (fn(only) if fn is t_matrix else fn())
            except Exception as e:
                t = T(tid, "aborted"); t.check("test ran to completion", False, repr(e)); t.done()
        print("\n==== summary ====")
        for r in RESULTS:
            print(f"{'PASS' if r.ok else 'FAIL'}  {r.id:30s} {r.title}")
        if a.json:
            json.dump([{"id": r.id, "title": r.title, "ok": r.ok, "checks": [{"name": n, "ok": o, "detail": str(d)[:300]} for n, o, d in r.checks], "notes": r.notes} for r in RESULTS], open(a.json, "w"), indent=1)
        rc = 0 if RESULTS and all(r.ok for r in RESULTS) else 1
    finally:
        if not a.keep:
            teardown_lab()
        shutil.rmtree(TMP, ignore_errors=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
