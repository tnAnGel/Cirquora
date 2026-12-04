#!/usr/bin/env python3
"""The 'internet' side services: TCP banner servers and UDP echo on the usual ports, v4 and v6 wildcard.
Banner = 'INET <port> <local-address>' so a client can tell which destination it really reached."""
import socket
import socketserver
import sys
import threading

TCP_PORTS = [80, 443, 853, 8080, 9001, 9030]
UDP_PORTS = [53, 123, 443, 853, 3478, 5353]


class H(socketserver.BaseRequestHandler):
    def handle(self):
        local = self.request.getsockname()
        try:
            self.request.sendall(f"INET {local[1]} {local[0]}\n".encode())
        except OSError:
            pass


class Sink(socketserver.BaseRequestHandler):
    """Port 9030: keeps the connection open and swallows everything (long-lived flows)."""

    def handle(self):
        try:
            while self.request.recv(4096):
                pass
        except OSError:
            pass


def tcp(port, v6):
    class S(socketserver.ThreadingTCPServer):
        allow_reuse_address = True
        daemon_threads = True
        address_family = socket.AF_INET6 if v6 else socket.AF_INET

        def server_bind(self):
            if v6:  # must be set before bind or the v4 wildcard listener collides
                self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
            super().server_bind()
    s = S(("::" if v6 else "0.0.0.0", port), Sink if port == 9030 else H)
    threading.Thread(target=s.serve_forever, daemon=True).start()


def udp(port, v6):
    s = socket.socket(socket.AF_INET6 if v6 else socket.AF_INET, socket.SOCK_DGRAM)
    if v6:
        s.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
    s.bind(("::" if v6 else "0.0.0.0", port))

    def loop():
        while True:
            d, a = s.recvfrom(4096)
            s.sendto(d, a)
    threading.Thread(target=loop, daemon=True).start()


for v6 in (False, True):
    for p in TCP_PORTS:
        try:
            tcp(p, v6)
        except OSError as e:
            print("tcp", p, v6, e, file=sys.stderr)
    for p in UDP_PORTS:
        try:
            udp(p, v6)
        except OSError as e:
            print("udp", p, v6, e, file=sys.stderr)
print("inetd ready", flush=True)
threading.Event().wait()
