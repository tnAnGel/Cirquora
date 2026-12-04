#!/usr/bin/env python3
"""Stand-in for the Cirquora tun stack. Started as root; it asks the helper for the TUN (`tun_handoff`, as the
controller account: the descriptor arrives as SCM_RIGHTS, the TUN is root-owned so nobody could attach to it
directly) and then DROPS to the engine uid, like the real daemon/engine split. It answers ICMP echo and DNS A
queries, resets TCP SYNs, counts everything. Statistics are written to /tmp/tunresp.json every 0.2 s.
Usage: tunresp.py [ifname]"""
import fcntl
import json
import os
import socket
import struct
import sys
import time

TUNSETIFF = 0x400454CA
IFF_TUN, IFF_NO_PI = 0x0001, 0x1000
name = sys.argv[1] if len(sys.argv) > 1 else "cirquora0"
sys.path.insert(0, "/lab/lib")
import netdctl  # noqa: E402

_o, _fds = netdctl.handoff()
if _o["status"] != "ok" or len(_fds) != 1:
    sys.exit(f"tun_handoff failed: {_o}")
fd = _fds[0]
os.setgroups([])
os.setgid(4711)
os.setuid(4711)
stats = {"packets": 0, "icmp_echo": 0, "dns": 0, "tcp_syn": 0, "udp_other": 0, "v6": 0, "other": 0, "dsts": {}}


def csum(b):
    if len(b) % 2:
        b += b"\0"
    s = sum(struct.unpack("!%dH" % (len(b) // 2), b))
    s = (s >> 16) + (s & 0xFFFF)
    s += s >> 16
    return ~s & 0xFFFF


def ip4(src, dst, proto, payload):
    h = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(payload), 0, 0, 64, proto, 0, src, dst)
    h = h[:10] + struct.pack("!H", csum(h)) + h[12:]
    return h + payload


def handle(p):
    stats["packets"] += 1
    if p[0] >> 4 == 6:
        stats["v6"] += 1
        return None
    if p[0] >> 4 != 4:
        stats["other"] += 1
        return None
    ihl = (p[0] & 15) * 4
    proto, src, dst = p[9], p[12:16], p[16:20]
    d = socket.inet_ntoa(dst)
    stats["dsts"][d] = stats["dsts"].get(d, 0) + 1
    body = p[ihl:]
    if proto == 1 and body[0] == 8:
        stats["icmp_echo"] += 1
        r = b"\0" + body[1:2] + b"\0\0" + body[4:]
        r = r[:2] + struct.pack("!H", csum(r)) + r[4:]
        return ip4(dst, src, 1, r)
    if proto == 17:
        sport, dport = struct.unpack("!HH", body[:4])
        if dport == 53 and len(body) > 20:
            stats["dns"] += 1
            q = body[8:]
            # question section end: name labels, 0, qtype, qclass
            i = 12
            while q[i] != 0:
                i += q[i] + 1
            qs = q[12:i + 5]
            ans = q[:2] + b"\x81\x80" + b"\0\1\0\1\0\0\0\0" + qs + b"\xc0\x0c\0\1\0\1\0\0\0\x3c\0\4" + bytes([192, 0, 2, 1])
            u = struct.pack("!HHHH", dport, sport, 8 + len(ans), 0) + ans
            return ip4(dst, src, 17, u)
        stats["udp_other"] += 1
        return None
    if proto == 6:
        sport, dport, seq, ack, off, flags = struct.unpack("!HHIIBB", body[:14])
        if flags & 2:
            stats["tcp_syn"] += 1
            t = struct.pack("!HHIIBBHHH", dport, sport, 0, seq + 1, 5 << 4, 0x14, 0, 0, 0)
            ph = src + dst + struct.pack("!BBH", 0, 6, len(t))
            t = t[:16] + struct.pack("!H", csum(dst + src + struct.pack("!BBH", 0, 6, len(t)) + t)) + t[18:]
            return ip4(dst, src, 6, t)
        return None
    stats["other"] += 1
    return None


last = 0.0
while True:
    import select
    r, _, _ = select.select([fd], [], [], 0.2)
    if r:
        pkt = os.read(fd, 65535)
        try:
            out = handle(pkt)
        except Exception as e:  # keep running whatever arrives
            stats["other"] += 1
            out = None
        if out:
            os.write(fd, out)
    if time.time() - last > 0.2:
        last = time.time()
        with open("/tmp/tunresp.json.tmp", "w") as f:
            json.dump(stats, f)
        os.replace("/tmp/tunresp.json.tmp", "/tmp/tunresp.json")
