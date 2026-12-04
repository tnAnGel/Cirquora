#!/usr/bin/env python3
"""Hardening scenarios, run inside the machine under test (root). Each prints ONE json line.

  scn3.py flush      LT-L-FLUSH   kill-switch liveness check: a foreign `nft flush ruleset` under load; the helper's fast check re-arms the
                                  kill switch (blocking) and records the incident as `drift`; heal time per flush.
"""
import json
import os
import sys
import time

sys.path.insert(0, "/lab/lib")
from netdctl import Netd, TUN  # noqa: E402
import scn  # noqa: E402
import scn2  # noqa: E402
from scn import sh, now, out, nft_posture, nft_present, start_floods, stop, full_up  # noqa: E402

AUDIT = "/var/log/cirquora-netd-audit.log"


def scn_flush():
    res, m = {}, {"flushes": []}
    scn2.clean_slate()
    try:
        os.unlink(AUDIT)
    except FileNotFoundError:
        pass
    scn.start_netd()  # real netd.json, default fast check (1 s)
    n = Netd()
    full_up(n)
    tr = scn.tunresp()
    time.sleep(0.6)
    res["steady_posture"] = nft_posture()
    floods = start_floods(40)
    time.sleep(0.5)
    before = sh("nft", "list", "table", "inet", "cirquora").stdout
    m["start"] = now()
    heals = []
    for i in range(6):
        time.sleep(0.37 * (i + 1))  # different phases against the 1 s loop
        no_tun = i % 2 == 1  # odd rounds: another tool removes the TUN as well (then routing no longer holds the traffic)
        if no_tun:
            sh("ip", "link", "del", TUN)
        t0 = now()
        sh("nft", "flush", "ruleset")
        healed = None
        while now() - t0 < 6:
            if nft_present():
                healed = now()
                break
            time.sleep(0.003)
        m["flushes"].append({"flush": t0, "healed": healed, "no_tun": no_tun})
        heals.append(None if healed is None else healed - t0)
        time.sleep(0.15)
        try:
            n.prepare()  # (re)creates the TUN if it was removed
            n.call("unblock")  # the controller puts the session back to armed after a heal (the loop heals to blocking)
        except Exception as e:
            res.setdefault("unblock_errors", []).append(str(e))
        if no_tun:
            try:
                tr.terminate()
            except Exception:
                pass
            tr = scn.tunresp()
            time.sleep(0.3)
    m["end"] = now() + 0.2
    time.sleep(0.4)
    res["heal_seconds"] = heals
    res["posture_after"] = nft_posture()
    after = sh("nft", "list", "table", "inet", "cirquora").stdout
    norm = lambda t: "\n".join(l for l in t.splitlines() if "packets" not in l and "tun-permit" not in l)
    res["ruleset_same_modulo_posture"] = norm(before) == norm(after)
    try:
        lines = [json.loads(l) for l in open(AUDIT) if l.strip()]
    except FileNotFoundError:
        lines = []
    res["audit_drift"] = sum(1 for l in lines if l.get("op") == "reconcile" and l.get("outcome") == "drift")
    stop(floods)
    tr.terminate()
    n.close()
    scn.kill_netd()
    scn2.clean_slate()
    out({"marks": m, **res})


if __name__ == "__main__":
    {"flush": scn_flush}[sys.argv[1]]()
