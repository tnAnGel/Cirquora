# Unique exit IP: how well does the guarantee hold?

Status date: 2026-12-03. Tor does not promise distinct exits: every endpoint's circuit picks its exit
bandwidth-weighted, so a pool behaves like N draws from a skewed distribution (birthday paradox). Cirquora
enforces uniqueness best-effort from *measured* exit IPs (`pool.rs`, `rotation.rs`): the newer endpoint of a
duplicate pair rotates its isolation key and re-probes, at most `max_attempts = 8` times, then is held
`Degraded` with `could not obtain a unique exit IP ...` and is never reported unique. This document quantifies that.

Reproduce: `python3 scripts/uniqueness/model.py` (theory + Monte Carlo, reads a consensus file, no network),
`scripts/uniqueness/live.sh` (real Tor, about 6 minutes), `cargo test -p cirquora-daemon --test uniqueness_policy`.

## 1. The exit supply (consensus valid-after 2026-12-02 22:00 UTC)

Source: Arti's cached microdesc consensus, geo = Tor's `geoip` (the daemon itself uses GeoLite2, so per-country
counts can differ by a few IPs). Usable = Running+Valid+Fast+Exit, not BadExit/MiddleOnly. Exit-port policy was not
checked (upper bound; fine for 80/443).

- 9805 relays, 2776 usable exit relays, **1218 distinct exit IPv4** (many relays share an IP).
- Selection is concentrated: effective number of equally likely exits (inverse Simpson) is **407**, top-10 IPs hold 6.3 % of the weight, top-50 hold 23 %.
- Countries by exit IPs (weight share): US 474 (16 %), DE 224 (25 %), NL 172 (33 %), SE 36, RO 25, CH 22, AT 18, FR 18, LU 16, DK 16, NO 13, CZ 13, FI 12, IS 10, GB 7, MD 6, PL 5, CA 3, ES 3.

## 2. Expected collisions, no enforcement (exact formula, N - sum(1-(1-p_i)^N))

| Pool N | expected duplicate endpoints | P(at least one duplicate) |
|---|---|---|
| 10 | 0.11 | 9 % |
| 25 | 0.72 | 52 % |
| 50 | 2.9 | 94 % |
| 100 | 10.9 | ~100 % |
| 200 | 39.5 | 100 % |

## 3. With enforcement (cap 8), unconstrained pool (Monte Carlo, newcomers re-draw vs. older holders)

| N | endpoints that had to rotate | mean attempts / endpoint | max seen | P(an endpoint gives up) |
|---|---|---|---|---|
| 10 | 1 % | 0.01 | 1 | 0 |
| 25 | 3 % | 0.04 | 2 | 0 |
| 50 | 6 % | 0.06 | 3 | 0 |
| 100 | 12 % | 0.14 | 5 | 0 |
| 200 | 22 % | 0.32 | 8 | ~0 (sampled) |

Conclusion: on the whole network, enforcement converges for pools of 200+; the cost is a handful of rotations.
Each rotation is a circuit build plus an exit probe, so convergence time is dominated by Tor latency (seconds per attempt), not by luck.

## 4. Country policy: ceiling and convergence (strict allow=[X], same model)

`distinct` = mean unique IPs reached; `P(full)` = probability that all N endpoints end up unique. N above the number of exit IPs is impossible (pigeonhole).

| Country (exit IPs / effective) | N=10 | N=25 | N=50 | N=100 | N=200 | recommended max pool (P(full) >= 95 %) |
|---|---|---|---|---|---|---|
| ALL | ok | ok | ok | ok | ok | ~240 |
| US (474 / 187) | ok | ok | ok | ok | 4 %, ~197 distinct | ~120 |
| DE (224 / 121) | ok | ok | ok | 76 % | 0 %, ~177 distinct | ~85 |
| NL (172 / 98) | ok | ok | ok | 5 %, ~97 distinct | ceiling 172 | ~60 |
| SE (36 / 20) | ok | 7 %, ~23 distinct | ceiling 36 | ceiling | ceiling | ~15 |
| RO (25 / 11) | 93 % | 0 %, ~19 distinct | ceiling 25 | ceiling | ceiling | ~10 |
| CH (22) / AT (18) / FR (18) / LU (16) | AT 100 %, CH 55 %, LU 79 %, FR 36 % | ceiling | ceiling | ceiling | ceiling | CH 6, AT 11, FR 5, LU 8 |
| NO, CZ, FI (12-13) | 27-31 % | ceiling | ceiling | ceiling | ceiling | about 5-6 |
| IS (10 / 8) | 8 %, ~8.9 distinct | ceiling 10 | ceiling | ceiling | ceiling | ~7 |
| GB, SG, MD, PL, CA, ES, JP (<= 7) | ceiling | ceiling | ceiling | ceiling | ceiling | 1-4 |

Rule of thumb: keep N below about half the country's *effective* exits for a reliable result; never above the exit-IP count.
The weight skew matters more than the raw count (NL has fewer IPs than DE but a lower safe N: 33 % of the weight sits on a few big exits).
The numbers move with the consensus (hourly) and with the geo database; re-run the model before quoting them.

## 5. Live validation on real Tor (Arti, one daemon, 2026-12-03, debug build, `live.sh`)

| Scenario | Result |
|---|---|
| Pool of 30, unconstrained | all 30 serving, **30 distinct / 30 unique**, 0 degraded; 3 convergence runs, 1 attempt each, 0 give-ups; first time all unique at 104 s after start (start command returned after 17 s; time is bootstrap plus circuit/probe latency). Exits spread over 10 countries. Model for N=30: about 1 duplicate expected, observed 3 rotations. |
| Strict DE, pool of 20 | all 20 in DE, **20 distinct / 20 unique**, 0 degraded; 2 runs, 4 attempts total (max 3); 63 s. DE is far from its ceiling (224 IPs), model agrees (N=20 is in the "ok" region). |
| Strict IS, pool of 10 | **ceiling hit**: 9 serving in IS, 1 `failed` (`probe timed out`), 7 distinct IPs, 5 unique, 4 flagged duplicate, **2 endpoints `Degraded`** with `could not obtain a unique exit IP (pool larger than available exits for policy?)`; 2 runs gave up after the cap. Nothing claimed unique that was not. Model for IS N=10: P(full)=8 %, ~8.9 distinct; observed 7 distinct of 9. |

Limits of the evidence: one run per scenario; the IS run also lost one endpoint to a probe timeout (small countries have few, sometimes slow, exits).

## 6. Offline guarantees (mock engine, `tests/uniqueness_policy.rs`, deterministic)

- cap: a permanently colliding endpoint does exactly 8 rotations, then idles during `retry_cooldown`, the older endpoint never rotates;
- cooldown bounds the rate: rotations <= 8 per cooldown window;
- older wins, by registration order (not creation order);
- registry: one entry per endpoint, empty after `stop_many`, entries removed on `delete_proxy`, deleting the older duplicate frees the newer one and clears its advisory; 5 start/stop rounds with 8 endpoints on 4 exits never grow it;
- fewer exits than endpoints: >= 7 of 12 on 5 exits end `Degraded`, still serving, flagged not unique, total rotations <= 8 x endpoints.

Found and fixed (2026-12-03): `Inner::publish_unique` used to snapshot `pool.uniqueness()` under the lock and write it to the
metrics registry after releasing it, so a concurrent `exit_gone` (its `set_exit_unique(None)`) could be overwritten and a
*stopped* endpoint kept `exit_unique = Some(..)` (about 1 of 5 runs of the former ignored test
`stopped_endpoints_never_keep_a_stale_exit_unique_flag`). Now `publish_unique` applies its result while holding the pool lock and
`exit_gone` does `remove` + `set_exit_unique(None)` under the same guard (the registry only takes its own lock and never calls
back into the pool, so there is no lock-order inversion). The test is enabled; 6 of 6 consecutive runs passed after the fix.

Related cost fix: the pool keeps an `exit IP -> endpoints` index, and a probe publishes only the endpoints whose IP group changed
(`take_dirty_uniqueness`) instead of re-publishing all N. Measured per probe (release, `pool::tests::bench_*`, pool work only,
registry writes not included): N=100 5.7 us -> 0.5 us, N=1000 40 us -> 0.5 us, N=5000 201 us -> 0.6 us.

## 7. Suggested UI wording (strings live in the UI)

- Pool-size hint when creating N endpoints with unique exit on, no country: no warning up to 200; above that: "Large pool: Tor may not find a distinct exit for every endpoint. Cirquora retries up to 8 times and marks the rest as degraded."
- Country policy + N: let `limit = exit IPs of the country` (from the Locations screen) and `safe = about limit / 2`.
  - N <= safe: nothing.
  - safe < N <= limit: "Only about {limit} Tor exits exist in {country}. A pool of {N} will probably contain endpoints that share an exit IP. Reduce the pool or allow more countries."
  - N > limit: "{country} has only {limit} Tor exits, so {N} unique exits are impossible. At least {N-limit} endpoints will share an exit IP and stay Degraded."
- Endpoint badge when degraded by uniqueness: "Shares its exit IP with another endpoint (no free exit found after 8 attempts)." Action hint: "Add countries to the policy, reduce the pool, or turn off Unique exit for this endpoint."
- Never use "unique" for an endpoint with `exit_unique != true`; use "Exit not verified unique" while unknown.
- Settings help text: "Best effort: Tor does not guarantee separate exits. Cirquora measures each exit and rotates duplicates; with a narrow country policy duplicates can be unavoidable."
