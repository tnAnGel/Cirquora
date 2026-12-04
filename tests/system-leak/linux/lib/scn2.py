#!/usr/bin/env python3
"""Scenarios of the contract-gap work (C1), run inside the machine under test (root). Each prints ONE json line.

  scn2.py bootfail    LT-L-BOOTFAIL   --reapply-only FAILS CLOSED: corrupt / newer / rolled-back state, broken config,
                                      unpinned identity -> the box ends BLOCKED (emergency default-deny), rc != 0.
  scn2.py fdhand      LT-L-FDHAND     the TUN file descriptor is handed over with SCM_RIGHTS and really carries packets.
  scn2.py downgrade   LT-L-DOWNGRADE  older helper / rolled-back or newer state is refused.
  scn2.py ratelimit   LT-L-EMERGENCY  restore/block are never throttled; the emergency connection reserve.
  scn2.py reconcile   LT-L-RECONCILE  periodic self-check re-arms a flushed kill switch; `reconcile` repairs drift.
"""
import json
import os
import select
import socket
import struct
import subprocess
import sys
import time

sys.path.insert(0, "/lab/lib")
import netdctl  # noqa: E402
from netdctl import Netd, NetdError, RELAY, TUN, ENGINE_UID  # noqa: E402
import scn  # noqa: E402
from scn import sh, now, out, nft_posture, nft_present, kill_netd, start_floods, stop, as_uid, full_up  # noqa: E402

STATE = "/var/lib/cirquora-netd"
NETD = "cirquora-netd"


def wipe_state():
    for f in ("protection.json", "epoch", "helper.version", "EMERGENCY-BLOCK.txt"):
        try:
            os.unlink(f"{STATE}/{f}")
        except FileNotFoundError:
            pass


def fake_reboot():
    """Kernel state gone, persisted state kept (what a reboot looks like to the boot unit)."""
    kill_netd()
    sh("nft", "delete", "table", "inet", "cirquora")
    for fam in ("-4", "-6"):
        for p in (4700, 4701, 4710, 4711, 4712, 4713, 4714, 4790):
            sh("ip", fam, "rule", "del", "priority", str(p))
    sh("ip", "link", "del", TUN)
    sh("cp", "-f", f"{STATE}/resolv.conf.orig", "/etc/resolv.conf")


def clean_slate():
    kill_netd()
    sh("pkill", "-9", "-f", "tunresp.py")
    sh("cirquora-restore", "--yes")
    wipe_state()
    sh("sh", "-c", "cp /lab/netd.json /etc/cirquora/netd.json")


def good_persisted_state():
    """Helper runs, kill switch armed (plan persisted), then 'reboot'."""
    scn.start_netd()
    n = Netd()
    full_up(n)
    n.close()
    fake_reboot()


SOCK = "/run/cirquora-netd/netd.sock"


def rm_sock():
    try:
        os.unlink(SOCK)
    except FileNotFoundError:
        pass


def start_netd_args(*args):
    """Start the helper with extra flags; returns when it accepts connections (a stale socket file from a killed helper
    must not count)."""
    rm_sock()
    p = subprocess.Popen([NETD, *args], stdout=open("/tmp/netd.log", "w"), stderr=subprocess.STDOUT)
    for _ in range(100):
        if os.path.exists(SOCK):
            try:
                Netd().close()
                return p
            except Exception:
                pass
        time.sleep(0.05)
    raise RuntimeError("netd did not start")


def nft_text():
    return sh("nft", "list", "table", "inet", "cirquora").stdout


def loopback_ok():
    srv = socket.socket()
    srv.bind(("127.0.0.1", 0))
    srv.listen(1)
    c = socket.socket()
    c.settimeout(2)
    try:
        c.connect(srv.getsockname())
        return True
    except OSError:
        return False
    finally:
        c.close()
        srv.close()


def reapply(env=None):
    r = subprocess.run([NETD, "--reapply-only"], capture_output=True, text=True, timeout=60)
    return r.returncode, (r.stderr or "")[-400:]


# ------------------------------------------------------------------------------------------------ bootfail
def scn_bootfail():
    m, res = {}, {"variants": {}}

    def variant(name, corrupt, expect_rc, with_floods=False):
        clean_slate()
        good_persisted_state()
        corrupt()
        floods = start_floods(8) if with_floods else []
        time.sleep(0.4 if with_floods else 0)
        m[f"{name}_start"] = now()
        rc, err = reapply()
        m[f"{name}_done"] = now()
        txt = nft_text()
        v = {
            "rc": rc, "expect_rc": expect_rc, "posture": nft_posture(), "stderr_tail": err,
            "policy_drop_out": "hook output priority 0; policy drop" in txt.replace(" ;", ";") or "policy drop" in txt,
            "no_engine_exemption": "skuid" not in txt and "skgid" not in txt,
            "no_relay_elements": "elements" not in txt,
            "dhcp_rule": "cirq:dhcp" in txt,
            "emergency_tag": "cirq:emergency" in txt,
            "marker": os.path.exists(f"{STATE}/EMERGENCY-BLOCK.txt"),
            "loopback": loopback_ok(),
        }
        if with_floods:
            time.sleep(1.5)
            m[f"{name}_end"] = now()
            stop(floods)
        res["variants"][name] = v

    def corrupt_json():
        open(f"{STATE}/protection.json", "w").write("{ this is not json")

    def newer_format():
        p = json.load(open(f"{STATE}/protection.json"))
        p["format"] = 99
        json.dump(p, open(f"{STATE}/protection.json", "w"))

    def rolled_back():
        old = open(f"{STATE}/protection.json").read()
        # a later arm bumps the epoch ratchet; then an OLD copy is put back (replay/rollback)
        scn.start_netd()
        n = Netd()
        n.arm()
        n.arm(lan_exempt=False)  # different plan -> epoch bumps
        n.close()
        kill_netd()
        open(f"{STATE}/protection.json", "w").write(old)
        fake_reboot()

    def broken_config():
        open("/etc/cirquora/netd.json", "w").write("{ nope")

    def unpinned_identity():
        open("/etc/cirquora/netd.json", "w").write(json.dumps({"engine_uids": [4999]}))

    def control_healthy():
        pass

    variant("healthy_control", control_healthy, 0)
    variant("corrupt_json", corrupt_json, 4, with_floods=True)
    variant("newer_format", newer_format, 3)
    variant("rolled_back_epoch", rolled_back, 3)
    variant("broken_config", broken_config, 4)
    variant("unpinned_identity", unpinned_identity, 4)

    # heal: serve mode over a corrupt state keeps the box blocked and lets the controller fix it by arming
    clean_slate()
    good_persisted_state()
    corrupt_json()
    scn.start_netd()
    n = Netd()
    res["serve_over_corrupt_posture"] = nft_posture()
    n.arm()
    n.close()
    res["after_arm_posture"] = nft_posture()
    res["after_arm_emergency_gone"] = "cirq:emergency" not in nft_text()
    res["marker_after_arm"] = os.path.exists(f"{STATE}/EMERGENCY-BLOCK.txt")
    kill_netd()
    fake_reboot()
    rc, _ = reapply()
    res["rc_after_heal"] = rc
    res["posture_after_heal"] = nft_posture()

    # restore removes the emergency table, the marker and the state
    clean_slate()
    good_persisted_state()
    corrupt_json()
    reapply()
    r = sh("cirquora-restore", "--yes")
    res["restore_rc"] = r.returncode
    res["after_restore_posture"] = nft_posture()
    res["marker_after_restore"] = os.path.exists(f"{STATE}/EMERGENCY-BLOCK.txt")
    res["state_after_restore"] = os.path.exists(f"{STATE}/protection.json")
    clean_slate()
    out({"marks": m, **res})


# ------------------------------------------------------------------------------------------------ fdhand
def csum(b):
    if len(b) % 2:
        b += b"\0"
    s = sum(struct.unpack("!%dH" % (len(b) // 2), b))
    s = (s >> 16) + (s & 0xFFFF)
    s += s >> 16
    return ~s & 0xFFFF


def ip4_udp(src, dst, sport, dport, payload):
    u = struct.pack("!HHHH", sport, dport, 8 + len(payload), 0) + payload
    h = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(u), 0, 0, 64, 17, 0, socket.inet_aton(src), socket.inet_aton(dst))
    h = h[:10] + struct.pack("!H", csum(h)) + h[12:]
    return h + u


def handoff(path="/run/cirquora-netd/netd.sock"):
    """Dedicated connection (as the controller account); the response line carries the descriptor as SCM_RIGHTS."""
    return netdctl.handoff(path)


def scn_fdhand():
    res = {}
    clean_slate()
    scn.start_netd()
    n = Netd()
    n.arm()
    # armed but not prepared: refused (order), no descriptor
    o, fds = handoff()
    res["before_prepare"] = {"status": o["status"], "code": o.get("error", {}).get("code"), "fds": len(fds)}
    n.prepare()
    n.call("unblock")
    o, fds = handoff()
    res["status"] = o["status"]
    res["info"] = o.get("result")
    res["nfds"] = len(fds)
    if len(fds) != 1:
        out(res)
        return
    fd = fds[0]
    # the helper must not keep its own copy of the queue
    netd_pid = subprocess.run(["pgrep", "-x", "cirquora-netd"], capture_output=True, text=True).stdout.split()[0]
    links = []
    for f in os.listdir(f"/proc/{netd_pid}/fd"):
        try:
            links.append(os.readlink(f"/proc/{netd_pid}/fd/{f}"))
        except OSError:
            pass
    res["helper_keeps_tun_fd"] = any("/dev/net/tun" in l for l in links)
    os.set_blocking(fd, False)
    # a non-engine application sends UDP to an address that routes into the TUN and waits for the reply (started
    # while we are still root: setpriv needs it; the packet waits in the TUN queue behind our descriptor)
    child = subprocess.Popen(
        as_uid(4712, "python3", "-c",
               "import socket,sys;s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);s.settimeout(6);"
               "s.bind(('0.0.0.0',0));s.sendto(b'ping-through-fd',('192.0.2.99',9999));"
               "d,a=s.recvfrom(100);print('reply',d.decode(),a[0],a[1])"),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    # the receiving process may be unprivileged afterwards: drop to the engine uid, the fd stays usable
    os.setgid(ENGINE_UID)
    os.setuid(ENGINE_UID)
    res["uid_after_drop"] = os.getuid()
    got = None
    deadline = time.time() + 5
    while time.time() < deadline and got is None:
        r, _, _ = select.select([fd], [], [], 0.3)
        if not r:
            continue
        p = os.read(fd, 65535)
        if p[0] >> 4 == 4 and p[9] == 17:
            ihl = (p[0] & 15) * 4
            sport, dport = struct.unpack("!HH", p[ihl:ihl + 4])
            if dport == 9999:
                got = (socket.inet_ntoa(p[12:16]), socket.inet_ntoa(p[16:20]), sport, dport, p[ihl + 8:])
    res["read_packet"] = None if got is None else {"src": got[0], "dst": got[1], "dport": got[3], "payload": got[4].decode(errors="replace")}
    if got:
        os.write(fd, ip4_udp(got[1], got[0], got[3], got[2], b"pong-through-fd"))
    try:
        so, se = child.communicate(timeout=8)
    except subprocess.TimeoutExpired:
        child.kill()
        so, se = child.communicate()
    res["child"] = (so or "").strip() or ("ERR " + (se or "")[-200:])
    out(res)  # (we are uid 4711 now: the host side resets the machine)


def scn_fdhand_after():
    """Second half runs as root again (the first half dropped privileges): double attach and re-handoff."""
    res = {}
    clean_slate()
    scn.start_netd()
    n = Netd()
    full_up(n)
    o1, f1 = handoff()
    o2, f2 = handoff()  # queue 1 still open -> TUNSETIFF EBUSY
    res["second_while_held"] = {"status": o2["status"], "code": o2.get("error", {}).get("code"), "fds": len(f2)}
    for f in f1:
        os.close(f)
    time.sleep(0.2)
    o3, f3 = handoff()
    res["after_close"] = {"status": o3["status"], "fds": len(f3)}
    for f in f3 + f2:
        os.close(f)
    clean_slate()
    out(res)


# ------------------------------------------------------------------------------------------------ downgrade
def scn_downgrade():
    res = {}
    clean_slate()
    scn.start_netd()
    n = Netd()
    full_up(n)
    n.close()
    kill_netd()
    r = subprocess.run([NETD, "--check-state"], capture_output=True, text=True)
    res["check_ok"] = {"rc": r.returncode, "out": r.stdout.strip()}
    # (a) an OLDER binary than the state: simulate by recording a higher minimum build
    open(f"{STATE}/helper.version", "w").write("999999999")
    r = subprocess.run([NETD, "--check-state"], capture_output=True, text=True)
    res["older_binary_check"] = {"rc": r.returncode, "err": r.stderr.strip()[-200:]}
    fake_reboot()
    rc, _ = reapply()
    res["older_binary_reapply"] = {"rc": rc, "posture": nft_posture()}
    rm_sock()
    p = subprocess.Popen([NETD], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    try:
        p.wait(timeout=10)
        res["older_binary_serve"] = {"rc": p.returncode, "socket": os.path.exists(SOCK)}
    except subprocess.TimeoutExpired:
        p.kill()
        res["older_binary_serve"] = {"rc": None, "socket": True}
    # restore still works (daemonless, not subject to the version check)
    r = sh("cirquora-restore", "--yes")
    res["restore_rc_with_old_state"] = r.returncode
    # (b) explicit operator action accepts the downgrade
    open(f"{STATE}/helper.version", "w").write("999999999")
    try:
        start_netd_args("--accept-downgrade")
        res["accept_downgrade_serves"] = True
    except RuntimeError:
        res["accept_downgrade_serves"] = False
    kill_netd()
    res["version_file_after_accept"] = open(f"{STATE}/helper.version").read().strip() != "999999999"
    # (c) rolled-back state (replayed old plan) after the epoch ratchet moved on
    clean_slate()
    scn.start_netd()
    n = Netd()
    n.arm()
    old = open(f"{STATE}/protection.json").read()
    n.arm(lan_exempt=False)
    n.arm()
    n.close()
    kill_netd()
    res["epoch_ratchet"] = open(f"{STATE}/epoch").read().strip()
    open(f"{STATE}/protection.json", "w").write(old)
    r = subprocess.run([NETD, "--check-state"], capture_output=True, text=True)
    res["replayed_old_plan"] = {"rc": r.returncode, "err": r.stderr.strip()[-200:]}
    # (d) state written by a NEWER schema
    clean_slate()
    scn.start_netd()
    n = Netd()
    n.arm()
    n.close()
    kill_netd()
    p = json.load(open(f"{STATE}/protection.json"))
    p["format"] = 99
    json.dump(p, open(f"{STATE}/protection.json", "w"))
    r = subprocess.run([NETD, "--check-state"], capture_output=True, text=True)
    res["newer_state_check"] = {"rc": r.returncode, "err": r.stderr.strip()[-200:]}
    # a helper must not overwrite state it does not understand: a restart refuses and leaves the file alone
    before = open(f"{STATE}/protection.json").read()
    rm_sock()
    p2 = subprocess.Popen([NETD], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        p2.wait(timeout=10)
    except subprocess.TimeoutExpired:
        p2.kill()
    res["newer_state_untouched"] = open(f"{STATE}/protection.json").read() == before
    clean_slate()
    out(res)


# ------------------------------------------------------------------------------------------------ ratelimit
def scn_ratelimit():
    res = {}
    clean_slate()
    scn.start_netd()
    n = Netd()
    n.arm()
    n.prepare()
    n.call("unblock")
    # drain both buckets with mutating requests (no back-off)
    codes = []
    for _ in range(60):
        o = n.call_raw("unblock")
        codes.append(o["status"] if o["status"] == "ok" else o["error"]["code"])
    res["throttled_mutations"] = codes.count("rate_limited")
    # now emergency ops must still go through, repeatedly, on the drained connection
    blk = [n.call_raw("block") for _ in range(10)]
    res["block_results"] = [("ok" if o["status"] == "ok" else o["error"]["code"]) for o in blk]
    res["posture_after_block"] = nft_posture()
    # the ordinary mutation is still throttled right now
    for _ in range(30):
        n.call_raw("unblock")
    res["ordinary_throttled_now"] = n.call_raw("unblock").get("error", {}).get("code") == "rate_limited"
    rs = n.call_raw("restore")
    res["restore_status"] = rs["status"]
    res["posture_after_restore"] = nft_posture()
    n.close()
    time.sleep(0.4)

    # connection reserve: fill the 4 normal slots, then a 5th and 6th (reserve) may restore, the 7th is refused
    clean_slate()
    scn.start_netd()
    n0 = Netd()
    n0.arm()
    tok = netdctl.mint_off_token()  # minted BEFORE the house is full: the controller needs one to restore
    held = [Netd() for _ in range(3)]  # n0 + 3 = 4 connections (max_connections)
    reserve = Netd()  # 5th: admitted as emergency-only
    res["reserve_status_ok"] = reserve.call_raw("status")["status"] == "ok"
    o = reserve.call_raw("arm_protection", plan=netdctl.protection_plan())
    res["reserve_refuses_mutation"] = o["status"] == "error" and o["error"]["code"] == "rate_limited"
    o = reserve.call_raw("block")
    res["reserve_block_not_throttled"] = not (o["status"] == "error" and o["error"]["code"] == "rate_limited")
    reserve2 = Netd()  # 6th: still in the reserve
    res["reserve2_restore"] = reserve2.call_raw("restore", confirm=tok)["status"]
    # 7th: refused outright (the server answers the first line with rate_limited and closes)
    s7 = socket.socket(socket.AF_UNIX)
    s7.settimeout(5)
    s7.connect("/run/cirquora-netd/netd.sock")
    s7.sendall((json.dumps({"id": 1, "request": {"op": "hello", "version": 1}}) + "\n").encode())
    line = s7.makefile("rb").readline()
    res["seventh_refused"] = bool(line) and json.loads(line)["outcome"].get("error", {}).get("code") == "rate_limited"
    s7.close()
    for c in held + [n0, reserve, reserve2]:
        c.close()
    clean_slate()
    out(res)


# ------------------------------------------------------------------------------------------------ reconcile
def scn_reconcile():
    res, m = {}, {}
    clean_slate()
    start_netd_args("--reconcile-secs", "3")
    n = Netd()
    full_up(n)
    time.sleep(3.5)
    res["steady_posture"] = nft_posture()  # an active session is never put back to blocking by the loop

    def flush_and_wait_heal(limit=8, del_tun=False):
        if del_tun:  # a hostile tool removes the firewall AND the tunnel: nothing but the loop stands between us and the wire
            sh("ip", "link", "del", TUN)
        sh("nft", "flush", "ruleset")
        t0 = time.time()
        while time.time() - t0 < limit:
            if nft_present():
                return time.time() - t0
            time.sleep(0.02)
        return None
    # first flush only learns the loop's phase; the second one is measured right after a tick, so the open window
    # is about one loop period long (a visible control for the oracle)
    res["phase_heal_seconds"] = flush_and_wait_heal()
    n.call("unblock")  # the loop re-armed in blocking; put the session back to armed like the controller would
    floods = start_floods(12)
    time.sleep(0.4)
    m["flush"] = now()
    healed = flush_and_wait_heal(del_tun=True)
    m["healed"] = now()
    res["heal_seconds"] = healed
    res["posture_after_heal"] = nft_posture()
    t1 = time.time()
    while time.time() - t1 < 5 and sh("ip", "link", "show", TUN).returncode != 0:
        time.sleep(0.05)
    res["tun_back_by_loop"] = sh("ip", "link", "show", TUN).returncode == 0
    time.sleep(1.5)
    m["end"] = now()
    stop(floods)
    # drift: someone removes the policy rules; an explicit reconcile repairs them (deep verify -> prepare)
    n2 = Netd()
    n2.call("unblock")
    rules_before = sh("ip", "rule").stdout
    sh("ip", "rule", "del", "priority", "4790")  # the default policy rule: verify measures routes_ok=false
    res["rule_removed"] = rules_before != sh("ip", "rule").stdout
    r = n2.call("reconcile")
    res["reconcile_report"] = r
    res["rules_restored"] = sh("ip", "rule").stdout == rules_before
    v = n2.verify()
    res["verify_after_reconcile"] = {"routes_ok": v["routes_ok"], "tun_up": v["tun_up"], "leaks": v["leaks"]}
    # TUN removed: re-created, the report tells the controller to hand the TUN over again
    sh("ip", "link", "del", TUN)
    r = n2.call("reconcile")
    res["tun_recreated"] = r
    res["tun_back"] = sh("ip", "link", "show", TUN).returncode == 0
    n2.close()
    n.close()
    kill_netd()
    clean_slate()
    out({"marks": m, **res})


if __name__ == "__main__":
    a = sys.argv[1]
    {"bootfail": scn_bootfail, "fdhand": scn_fdhand, "fdhand2": scn_fdhand_after, "downgrade": scn_downgrade,
     "ratelimit": scn_ratelimit, "reconcile": scn_reconcile}[a]()
