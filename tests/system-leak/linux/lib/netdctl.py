#!/usr/bin/env python3
"""Minimal client of the cirquora-netd wire protocol (newline-delimited JSON over the unix socket).

Used by the leak lab instead of the Rust client so the lab exercises the real daemon -> engine -> LinuxBackend
path with the exact JSON a controller would send. Also a CLI:  netdctl.py <op> [json-fields]
"""
import json
import os
import socket
import sys
import time

SOCK = os.environ.get("NETD_SOCK", "/run/cirquora-netd/netd.sock")

ENGINE_UID = 4711
CTL_UID = 4713      # the controller account (the "desktop user"): distinct from the engine account and from root
TUN = "cirquora0"
RELAY = ("198.51.100.50", 9001)
LAN_DEFAULT = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "224.0.0.0/4",
               "fc00::/7", "fe80::/10", "ff00::/8"]


def protection_plan(**kw):
    p = {
        "tun_name": TUN,
        "lan_exempt": True,
        "lan_ranges": list(LAN_DEFAULT),
        "ipv6": "block",
        "relay_allowlist": [{"ip": RELAY[0], "port": RELAY[1]}],
        "identity": {"uid": ENGINE_UID},
        "permit_tunnel": False,
    }
    p.update(kw)
    if not p["lan_exempt"]:
        p["lan_ranges"] = []
    return p


def net_plan(**kw):
    p = {
        "tun_name": TUN,
        "tun_addr_v4": "10.250.0.1/24",
        "tun_addr_v6": None,
        "mtu": 1500,
        "default_route_via_tun": True,
        "dns_redirect": True,
        "dns_server": "10.250.0.2",
        "ipv6": "block",
        "lan_exempt": True,
        "lan_ranges": list(LAN_DEFAULT),
        "relay_allowlist": [{"ip": RELAY[0], "port": RELAY[1]}],
        "identity": {"uid": ENGINE_UID},
        "ip_protection": True,
    }
    p.update(kw)
    if not p["lan_exempt"]:
        p["lan_ranges"] = []
    return p


class NetdError(Exception):
    pass


def connect_as(path, uid, timeout):
    """Connect to the helper's socket with `uid` as the EFFECTIVE uid (SO_PEERCRED reports the euid at connect()).
    Real root-run lab scripts talk to the helper the way the desktop user's daemon does: as the controller account."""
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(timeout)
    if os.geteuid() == 0 and uid != 0:
        os.setegid(uid)
        os.seteuid(uid)
        try:
            s.connect(path)
        finally:
            os.seteuid(0)
            os.setegid(0)
    else:
        s.connect(path)
    return s


def handoff(path=SOCK, uid=CTL_UID):
    """Dedicated connection; the response line carries the TUN descriptor as SCM_RIGHTS. -> (outcome, [fds])"""
    s = connect_as(path, uid, 10)

    def rpc(i, req):
        s.sendall((json.dumps({"id": i, "request": req}) + "\n").encode())
        buf, fds = b"", []
        while not buf.endswith(b"\n"):
            msg, f, _flags, _addr = socket.recv_fds(s, 65536, 8)
            if not msg:
                raise NetdError("connection closed")
            buf += msg
            fds += f
        return json.loads(buf)["outcome"], fds
    rpc(1, {"op": "hello", "version": 1})
    o, fds = rpc(2, {"op": "tun_handoff"})
    s.close()
    return o, fds


def mint_off_token():
    """What `pkexec cirquora-netd confirm` does: root asks the helper for a one-time protection-off token."""
    n = Netd(root=True)
    try:
        return n.call("issue_off_token")["token"]
    finally:
        n.close()


class Netd:
    def __init__(self, path=SOCK, timeout=30, root=False, auto_confirm=None):
        self.root = root
        # lab scripts that turn protection off get a token from root automatically; the off-confirmation token test passes
        # auto_confirm=False to see the raw refusal
        self.auto_confirm = (os.environ.get("NETD_NO_CONFIRM") != "1") if auto_confirm is None else auto_confirm
        self.s = connect_as(path, 0 if root else CTL_UID, timeout)
        self.f = self.s.makefile("rwb")
        self.n = 0
        self.call_raw("hello", version=1)

    def call_raw(self, op, **fields):
        if self.auto_confirm and not self.root and op in ("disarm", "restore") and "confirm" not in fields:
            fields["confirm"] = mint_off_token()
        self.n += 1
        req = {"op": op}
        req.update(fields)
        self.f.write((json.dumps({"id": self.n, "request": req}) + "\n").encode())
        self.f.flush()
        line = self.f.readline()
        if not line:
            raise NetdError("connection closed")
        r = json.loads(line)
        return r["outcome"]

    def call(self, op, **fields):
        o = self.call_raw(op, **fields)
        for _ in range(60):  # the helper throttles mutating requests (4/s sustained): a client backs off
            if o["status"] == "ok" or o["error"]["code"] != "rate_limited":
                break
            time.sleep(0.3)
            o = self.call_raw(op, **fields)
        if o["status"] != "ok":
            raise NetdError(f'{op}: {o["error"]["code"]}: {o["error"]["message"]}')
        return o["result"]

    # convenience wrappers
    def arm(self, **kw):
        return self.call("arm_protection", plan=protection_plan(**kw))

    def prepare(self, **kw):
        return self.call("prepare", plan=net_plan(**kw))

    def verify(self):
        return self.call("verify")

    def status(self):
        return self.call("status")

    def close(self):
        try:
            self.s.close()
        except OSError:
            pass


def main():
    op = sys.argv[1]
    fields = json.loads(sys.argv[2]) if len(sys.argv) > 2 else {}
    n = Netd(root=os.environ.get("NETD_ROOT") == "1")
    if op in ("arm_std", "prepare_std"):  # `arm_std '{overrides}'`: the lab's standard plan with overrides
        try:
            print(json.dumps({"status": "ok", "result": getattr(n, op[:-4])(**fields)}))
        except NetdError as e:
            print(json.dumps({"status": "error", "error": str(e)}))
            sys.exit(1)
        return
    print(json.dumps(n.call_raw(op, **fields)))


if __name__ == "__main__":
    main()
