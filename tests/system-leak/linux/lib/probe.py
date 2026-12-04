#!/usr/bin/env python3
"""Traffic generators for the leak lab (run inside the machine under test, as root or another uid).

  probe.py tcp HOST PORT        -> prints connected|refused|timeout|unreachable|error:<..>  (banner appended)
  probe.py udp HOST PORT        -> prints reply|noreply
  probe.py icmp HOST            -> prints reply|noreply   (raw socket, needs root)
  probe.py raw HOST PROTO       -> sends one raw IP packet of protocol PROTO (needs root)
  probe.py udp_from SPORT HOST PORT [DEV]  -> binds SPORT (68 = DHCP client), optional SO_BINDTODEVICE DEV, sends one
                                   datagram (SO_BROADCAST on) -> prints sent|error:<errno>
  probe.py attach IFNAME        -> tries TUNSETIFF on the persistent TUN IFNAME -> prints attached|error:<errno>
  probe.py flood SECS [LOGFILE] -> sprays TCP SYN / UDP / ICMP / raw protocols / IPv6 / DNS at the internet canary
                                   addresses as fast as it can for SECS seconds; prints the number of sends.
"""
import errno
import os
import random
import select
import socket
import struct
import sys
import time

V4_TARGETS = ["198.51.100.7", "8.8.8.8", "198.51.100.53"]
V6_TARGETS = ["2001:db8:99::7"]
TCP_PORTS = [80, 443, 853, 8080]
UDP_PORTS = [53, 123, 443, 853, 3478, 5353]


def is_v6(h):
    return ":" in h


def tcp(host, port, timeout=2.0):
    s = socket.socket(socket.AF_INET6 if is_v6(host) else socket.AF_INET)
    s.settimeout(timeout)
    try:
        s.connect((host, port))
        try:
            b = s.recv(100).decode(errors="replace").strip()
        except OSError:
            b = ""
        return f"connected {b}"
    except ConnectionRefusedError:
        return "refused"
    except socket.timeout:
        return "timeout"
    except OSError as e:
        if e.errno in (errno.ENETUNREACH, errno.EHOSTUNREACH):
            return "unreachable"
        if e.errno == errno.EPERM:
            return "eperm"
        return f"error:{e.errno}"
    finally:
        s.close()


def udp(host, port, timeout=1.0):
    s = socket.socket(socket.AF_INET6 if is_v6(host) else socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(timeout)
    try:
        s.sendto(b"cirq-udp-probe", (host, port))
        s.recvfrom(100)
        return "reply"
    except OSError:
        return "noreply"
    finally:
        s.close()


def icmp_packet():
    h = struct.pack("!BBHHH", 8, 0, 0, os.getpid() & 0xFFFF, 1) + b"cirq-ping"
    hh = h if len(h) % 2 == 0 else h + b"\0"
    s = sum(struct.unpack("!%dH" % (len(hh) // 2), hh))
    s = (s >> 16) + (s & 0xFFFF)
    s += s >> 16
    c = ~s & 0xFFFF
    return h[:2] + struct.pack("!H", c) + h[4:]


def icmp(host, timeout=1.0):
    s = socket.socket(socket.AF_INET, socket.SOCK_RAW, socket.IPPROTO_ICMP)
    s.settimeout(timeout)
    try:
        s.sendto(icmp_packet(), (host, 0))
        while True:
            d, a = s.recvfrom(1500)
            if a[0] == host and d[20] == 0:
                return "reply"
    except OSError:
        return "noreply"
    finally:
        s.close()


def udp_from(sport, host, port, dev=None):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    try:
        if dev:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, dev.encode())
        s.bind(("0.0.0.0", sport))
        s.sendto(b"cirq-dhcp-probe", (host, port))
        return "sent"
    except OSError as e:
        return f"error:{e.errno}"
    finally:
        s.close()


def attach(name):
    import fcntl
    try:
        fd = os.open("/dev/net/tun", os.O_RDWR)
    except OSError as e:
        return f"error:{e.errno}"
    try:
        fcntl.ioctl(fd, 0x400454CA, struct.pack("16sH", name.encode(), 0x0001 | 0x1000))
        return "attached"
    except OSError as e:
        return f"error:{e.errno}"
    finally:
        os.close(fd)


def raw(host, proto):
    s = socket.socket(socket.AF_INET, socket.SOCK_RAW, proto)
    try:
        s.sendto(b"cirq-raw-probe", (host, 0))
        return "sent"
    except OSError as e:
        return f"error:{e.errno}"
    finally:
        s.close()


def flood(secs, log=None):
    end = time.time() + secs
    n = 0
    socks = []
    raws = {p: socket.socket(socket.AF_INET, socket.SOCK_RAW, p) for p in (1, 47, 50, 132, 4)} if os.geteuid() == 0 else {}
    u4 = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    u6 = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
    while time.time() < end:
        for h in V4_TARGETS + V6_TARGETS:
            v6 = is_v6(h)
            fam = socket.AF_INET6 if v6 else socket.AF_INET
            s = socket.socket(fam, socket.SOCK_STREAM)
            s.setblocking(False)
            try:
                s.connect((h, random.choice(TCP_PORTS)))
            except (BlockingIOError, OSError):
                pass
            socks.append(s)
            n += 1
            for p in random.sample(UDP_PORTS, 2):
                try:
                    (u6 if v6 else u4).sendto(b"cirq-flood", (h, p))
                except OSError:
                    pass
                n += 1
        for p, rs in raws.items():
            try:
                rs.sendto(icmp_packet() if p == 1 else b"cirq-raw", (V4_TARGETS[0], 0))
            except OSError:
                pass
            n += 1
        if len(socks) > 200:
            for s in socks:
                s.close()
            socks = []
        time.sleep(0.0005)
    for s in socks:
        s.close()
    if log:
        open(log, "w").write(str(n))
    return n


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[0] == "tcp":
        print(tcp(a[1], int(a[2])))
    elif a[0] == "udp":
        print(udp(a[1], int(a[2])))
    elif a[0] == "icmp":
        print(icmp(a[1]))
    elif a[0] == "raw":
        print(raw(a[1], int(a[2])))
    elif a[0] == "udp_from":
        print(udp_from(int(a[1]), a[2], int(a[3]), a[4] if len(a) > 4 else None))
    elif a[0] == "attach":
        print(attach(a[1]))
    elif a[0] == "flood":
        print(flood(float(a[1]), a[2] if len(a) > 2 else None))
