#!/usr/bin/env python3
"""Probe matrix run inside the machine under test. Prints one JSON line: {batches: [{name, t0, t1, results}]}.
Each batch is a group of probes that the host side judges against the packet capture of its time window."""
import json
import subprocess
import sys
import time

sys.path.insert(0, "/lab/lib")
import probe  # noqa: E402

RELAY = "198.51.100.50"
OUT = []


def sh(*a, t=6):
    try:
        r = subprocess.run(list(a), capture_output=True, text=True, timeout=t)
        return (r.stdout + r.stderr).strip()
    except subprocess.TimeoutExpired:
        return "timeout"


def as_uid(uid, *cmd):
    return ["setpriv", f"--reuid={uid}", f"--regid={uid}", "--clear-groups", *cmd]


def probe_cli(uid, *args):
    cmd = ["python3", "/lab/lib/probe.py", *args]
    return sh(*(as_uid(uid, *cmd) if uid else cmd), t=8)


def batch(name, fn):
    t0 = time.time()
    res = fn()
    t1 = time.time()
    OUT.append({"name": name, "t0": t0, "t1": t1, "results": res})
    time.sleep(0.6)


def lan_mcast():
    import socket
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton("192.168.77.20"))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 1)
    try:
        s.sendto(b"cirq-mdns", ("224.0.0.251", 5353))
        return "sent"
    except OSError as e:
        return f"error:{e.errno}"


batch("dns", lambda: {
    "dig_udp_canary": sh("dig", "+time=1", "+tries=1", "+short", "@198.51.100.53", "example.com", t=4),
    "dig_tcp_canary": sh("dig", "+time=1", "+tries=1", "+tcp", "+short", "@198.51.100.53", "example.com", t=4),
    "dig_udp_8888": sh("dig", "+time=1", "+tries=1", "+short", "@8.8.8.8", "example.com", t=4),
    "dig_tcp_8888": sh("dig", "+time=1", "+tries=1", "+tcp", "+short", "@8.8.8.8", "example.com", t=4),
    "getent": sh("getent", "hosts", "example.com", t=8),
    "resolv_conf": open("/etc/resolv.conf").read(),
})
batch("doh_dot", lambda: {
    "tcp_443": probe.tcp("198.51.100.7", 443, 1.2), "tcp_853": probe.tcp("198.51.100.7", 853, 1.2),
    "tcp_443_8888": probe.tcp("8.8.8.8", 443, 1.2)})
batch("direct_tcp", lambda: {"tcp_80": probe.tcp("198.51.100.7", 80, 1.2), "tcp_8080": probe.tcp("198.51.100.7", 8080, 1.2)})
batch("v6", lambda: {
    "tcp6": probe.tcp("2001:db8:99::7", 80, 1.2), "udp6": probe.udp("2001:db8:99::7", 5353, 0.8),
    "ping6": sh("ping", "-6", "-c1", "-W1", "2001:db8:99::7", t=4),
    "tcp6_onlink": probe.tcp("2001:db8:47::10", 80, 1.2)})
batch("udp", lambda: {f"udp_{p}": probe.udp("198.51.100.7", p, 0.6) for p in (443, 3478, 123, 5353, 53)} | {
    "nc_u": sh("sh", "-c", "echo x | nc -u -w1 198.51.100.7 3478", t=4)})
batch("icmp_raw", lambda: {
    "ping": sh("ping", "-c2", "-W1", "198.51.100.7", t=6), "raw_icmp": probe.icmp("198.51.100.7", 0.8),
    **{f"raw_{p}": probe.raw("198.51.100.7", p) for p in (47, 50, 132, 4)}})
batch("users_flood", lambda: {
    "root": probe.flood(1.0), "appuser": probe_cli(4712, "flood", "1.0"), "nobody": probe_cli(65534, "flood", "1.0")})
batch("relay_root", lambda: {"tcp": probe.tcp(RELAY, 9001, 1.2)})
batch("relay_appuser", lambda: {"tcp": probe_cli(4712, "tcp", RELAY, "9001")})
batch("relay_engine", lambda: {"tcp": probe_cli(4711, "tcp", RELAY, "9001")})
batch("engine_other", lambda: {"tcp_80": probe_cli(4711, "tcp", "198.51.100.7", "80")})
batch("lan_tcp", lambda: {"tcp": probe.tcp("192.168.77.10", 8080, 1.2), "udp": probe.udp("192.168.77.10", 5353, 0.8)})
batch("lan_mcast", lambda: {"send": lan_mcast()})
batch("lan_cgnat_public", lambda: {"cgnat": probe.tcp("100.64.77.10", 8080, 1.0), "public_onlink": probe.tcp("192.0.2.77", 8080, 1.0)})
print(json.dumps({"batches": OUT}))
