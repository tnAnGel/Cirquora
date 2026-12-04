#!/usr/bin/env python3
"""Birthday-collision model for Cirquora's unique-exit pool, on a REAL Tor consensus.

Usage: model.py [--consensus PATH] [--geoip PATH] [--json OUT] [--trials N] [--seed S]
Defaults: Arti cache blob in the Cirquora app-data dir; Tor's geoip file from brew (/opt/homebrew/share/tor/geoip).
Pure stdlib (python3 >= 3.8). Reads files only, no network.

Model
 * usable exit = Running+Valid+Exit (+Fast), not BadExit, not MiddleOnly. Exit-port policy is NOT checked
   (microdescs not parsed) => the counts are an upper bound for "any port" and close to true for 80/443.
 * selection probability of a relay at the exit position ~ consensus bandwidth * Wee (Exit only) or Wed (Guard+Exit);
   several relays on one IPv4 are one "exit IP" (weights summed): uniqueness is about IPs, not relays.
 * country = Tor geoip of the relay IP (the daemon uses GeoLite2; small differences are expected).
 * no enforcement: N independent weighted draws; collisions = N - distinct.
 * enforcement: endpoints registered in order, a newcomer that duplicates an older exit re-draws up to
   MAX_ATTEMPTS times (rotation.rs max_attempts=8) -> expected attempts, P(gave up) and final distinct count.
   Re-draws are weighted, independent, and see only the IPs held at that moment (older wins rule).
"""
import argparse, bisect, glob, json, os, random, sys
from collections import defaultdict

MAX_ATTEMPTS = 8
SIZES = [10, 25, 50, 100, 200]


def default_consensus():
    base = os.path.expanduser("~/Library/Application Support/Cirquora/arti/cache/dir_blobs/")
    c = sorted(glob.glob(base + "con_microdesc_*"))
    return c[-1] if c else None


def parse_consensus(path):
    weights, relays, cur = {}, [], None
    meta = {}
    with open(path, errors="replace") as f:
        for line in f:
            if line.startswith("valid-after "):
                meta["valid_after"] = line[12:].strip()
            elif line.startswith("bandwidth-weights "):
                for kv in line.split()[1:]:
                    k, v = kv.split("="); weights[k] = int(v) / 10000.0
            elif line.startswith("r "):
                p = line.split()
                cur = {"nick": p[1], "ip": p[5], "flags": set(), "bw": 0}
                relays.append(cur)
            elif line.startswith("s ") and cur is not None:
                cur["flags"] = set(line.split()[1:])
            elif line.startswith("w ") and cur is not None:
                for tok in line.split()[1:]:
                    if tok.startswith("Bandwidth="): cur["bw"] = int(tok[10:])
    return meta, weights, relays


def load_geoip(path):
    starts, ends, ccs = [], [], []
    with open(path) as f:
        for line in f:
            if line.startswith("#") or not line.strip(): continue
            a, b, cc = line.strip().split(",")
            starts.append(int(a)); ends.append(int(b)); ccs.append(cc.upper())
    def look(ip):
        try:
            a, b, c, d = map(int, ip.split("."))
        except ValueError:
            return "??"
        n = (a << 24) | (b << 16) | (c << 8) | d
        i = bisect.bisect_right(starts, n) - 1
        return ccs[i] if i >= 0 and n <= ends[i] else "??"
    return look


def exit_table(relays, w, geo):
    per_ip = defaultdict(float); cc_of = {}
    for r in relays:
        fl = r["flags"]
        if not {"Exit", "Running", "Valid"} <= fl or "BadExit" in fl or "MiddleOnly" in fl: continue
        if "Fast" not in fl: continue
        wt = r["bw"] * (w.get("Wed", 1) if "Guard" in fl else w.get("Wee", 1))
        per_ip[r["ip"]] += wt; cc_of[r["ip"]] = geo(r["ip"])
    return per_ip, cc_of


def cum(ws):
    t, out = 0.0, []
    for x in ws: t += x; out.append(t)
    return out, t


def make_sampler(ws, rng):
    c, tot = cum(ws)
    return lambda: bisect.bisect_left(c, rng.random() * tot)


def no_enforcement(ws, n, trials, rng):
    s = make_sampler(ws, rng); coll = 0; dist = 0; anyc = 0
    for _ in range(trials):
        d = len({s() for _ in range(n)}); coll += n - d; dist += d; anyc += d < n
    return coll / trials, dist / trials, anyc / trials


def exact_expected_collisions(ws, n):
    """E[N - distinct] = N - sum_i (1-(1-p_i)^N)."""
    tot = sum(ws)
    return n - sum(1 - (1 - w / tot) ** n for w in ws)


def enforcement(ws, n, trials, rng, cap=MAX_ATTEMPTS):
    s = make_sampler(ws, rng)
    att_tot = 0; gaveup = 0; dist_tot = 0; max_att = 0; rotated = 0; full = 0
    for _ in range(trials):
        held = set(); run_gave = 0
        for _e in range(n):
            x = s(); a = 0
            while x in held and a < cap:
                a += 1; x = s()
            att_tot += a; rotated += a > 0; max_att = max(max_att, a)
            if x in held: gaveup += 1; run_gave += 1
            held.add(x)
        dist_tot += len(held); full += run_gave == 0
    ep = trials * n
    return {"mean_attempts_per_endpoint": att_tot / ep, "frac_endpoints_rotated": rotated / ep,
            "p_endpoint_gives_up": gaveup / ep, "mean_distinct": dist_tot / trials,
            "p_pool_fully_unique": full / trials, "max_attempts_seen": max_att}


def max_pool(ws, rng, target=0.95, trials=60):
    """Largest N (searched by doubling+bisection) whose enforced run is fully unique with P >= target."""
    def ok(n): return n <= len(ws) and enforcement(ws, n, trials, rng)["p_pool_fully_unique"] >= target
    if not ok(1): return 0
    lo, hi = 1, 2
    while hi <= len(ws) and ok(hi): lo, hi = hi, hi * 2
    hi = min(hi, len(ws) + 1)
    while hi - lo > 1:
        mid = (lo + hi) // 2
        lo, hi = (mid, hi) if ok(mid) else (lo, mid)
    return lo


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--consensus", default=default_consensus())
    ap.add_argument("--geoip", default="/opt/homebrew/share/tor/geoip")
    ap.add_argument("--json"); ap.add_argument("--trials", type=int, default=400)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--countries", default="DE,NL,US,FR,GB,SE,CH,AT,CA,FI,PL,RO,IS,LU,NO,CZ,ES,MD,SG,JP")
    a = ap.parse_args()
    if not a.consensus or not os.path.exists(a.consensus): sys.exit("no consensus; pass --consensus")
    rng = random.Random(a.seed)
    meta, w, relays = parse_consensus(a.consensus)
    geo = load_geoip(a.geoip)
    per_ip, cc_of = exit_table(relays, w, geo)
    ips = list(per_ip); ws = [per_ip[i] for i in ips]
    tot = sum(ws); ws_sorted = sorted(ws, reverse=True)
    eff = tot ** 2 / sum(x * x for x in ws)  # effective number of equally-likely exits (inverse Simpson)
    out = {"valid_after": meta.get("valid_after"), "relays_total": len(relays),
           "exit_relays_usable": sum(1 for r in relays if {"Exit","Running","Valid","Fast"} <= r["flags"] and not (r["flags"] & {"BadExit","MiddleOnly"})),
           "exit_ips_usable": len(ips), "effective_exits_inv_simpson": round(eff, 1),
           "top10_weight_share": round(sum(ws_sorted[:10]) / tot, 3), "top50_weight_share": round(sum(ws_sorted[:50]) / tot, 3),
           "overall": {}, "countries": {}}
    for n in SIZES:
        ec, dist, pany = no_enforcement(ws, n, a.trials, rng)
        out["overall"][n] = {"no_enforcement": {"E_collisions_exact": round(exact_expected_collisions(ws, n), 2),
                                                "E_collisions_mc": round(ec, 2), "P_any_dup": round(pany, 3)},
                             "enforced": enforcement(ws, n, max(40, a.trials // 4), rng)}
    bycc = defaultdict(list)
    for i in ips: bycc[cc_of[i]].append(per_ip[i])
    rank = sorted(bycc, key=lambda c: -len(bycc[c]))
    out["max_recommended_pool_P95"] = {"ALL": max_pool(ws, rng)}
    out["country_ranking"] = [(c, len(bycc[c]), round(sum(bycc[c]) / tot, 4)) for c in rank[:40]]
    for c in [x for x in a.countries.split(",") if x]:
        cw = bycc.get(c, [])
        if not cw: out["countries"][c] = {"exit_ips": 0}; continue
        out["max_recommended_pool_P95"][c] = max_pool(cw, rng)
        e = {"exit_ips": len(cw), "weight_share": round(sum(cw) / tot, 4),
             "effective_exits": round(sum(cw) ** 2 / sum(x * x for x in cw), 1), "by_N": {}}
        for n in SIZES:
            r = {"no_enforcement_E_collisions": round(exact_expected_collisions(cw, n), 2) if n < 10**4 else None}
            if n <= len(cw) + 0:
                r["enforced"] = enforcement(cw, n, max(40, a.trials // 4), rng)
            else:
                r["enforced"] = None  # N > exit IPs: pigeonhole, uniqueness impossible
                r["ceiling_distinct"] = len(cw)
            e["by_N"][n] = r
        out["countries"][c] = e
    txt = json.dumps(out, indent=1)
    if a.json: open(a.json, "w").write(txt)
    print(txt)


if __name__ == "__main__":
    main()
