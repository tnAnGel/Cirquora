# Arti backend notes (`cirquora-engine-arti`)

Research notes behind the choice of Arti as the primary engine. Researched 2026-12-02 against docs.rs / crates.io / vendored 0.49.0 sources.

## Versions

| Crate | Version | Note |
|---|---|---|
| `arti-client` | `=0.49.0` | latest stable on crates.io (released 2026-12-01); Arti is still 0.x, minor releases monthly and may break API. Pinned with `=`; `tor-rtcompat`, `tor-netdir`, `tor-geoip` pinned to the same version. |
| `rusqlite` (via `tor-dirmgr`) | 0.42 | brings `libsqlite3-sys 0.40` |

Cargo features used: `tokio`, `rustls`, `compression`, `geoip`, `experimental-api`, `static-sqlite`, with `default-features = false`.
Dropped: `native-tls` (a default feature) so no OpenSSL / Security.framework TLS stack; `rustls` is used for relay TLS.
`experimental-api` is needed for `TorClient::dirmgr()` (netdir access for country listing) and `wait_for_stop()`. It is an unstable API surface; revisit on each Arti bump.
`onion-service-client` is not enabled (out of scope; adds deps).

## sqlite link conflict (`links = "sqlite3"`)

Arti's directory cache uses `rusqlite 0.42` -> `libsqlite3-sys 0.40`. `sqlx 0.8.x` requires `libsqlite3-sys ^0.30.1` => **hard conflict** (cargo refuses two `links = "sqlite3"` crates).
`sqlx 0.9.1` (`sqlx-sqlite`) accepts `libsqlite3-sys >=0.30.1, <0.41.0` => resolved to a single `libsqlite3-sys 0.40.0` (verified with a scratch `cargo generate-lockfile` of `sqlx 0.9 + arti-client 0.49`, then deleted).
**Workspace requirement: use sqlx 0.9.x, not 0.8.x**, for the storage crate. Features unify, so enabling arti `static-sqlite` (bundled SQLite) also makes sqlx use the bundled library; this is desired (no system libsqlite3 dependency, same SQLite for both).

## Capability matrix (Arti 0.49 vs C Tor)

| Need | Arti (this backend) | C Tor |
|---|---|---|
| Bootstrap | `TorClient::builder().bootstrap_behavior(Manual).create_unbootstrapped_async()` then `bootstrap()`; wrapped in timeout + cancellation token | `Bootstrapped` via control port |
| Progress | `TorClient::bootstrap_events()` stream of `BootstrapStatus` (`as_frac()`, `blocked()`, Display) -> `EngineState::Bootstrapping{percent,note}`; percent capped at 99, `Ready` only after `bootstrap()` returns | `STATUS_CLIENT` events |
| Per-stream isolation | `StreamPrefs::set_isolation(IsolationToken)`; one token per `IsolationKey` in a bounded LRU map (`IsolationMap`) | `IsolateSOCKSAuth` / per-port isolation flags |
| Exit country (single) | `StreamPrefs::exit_country(CountryCode)`, requires `geoip` feature (verified to exist in 0.49) | `ExitNodes {de}` + `StrictNodes 1` |
| Multiple allowed countries | **not supported natively** (one country per stream); emulated by picking one allowed country deterministically from the isolation key | `ExitNodes {de},{nl}` |
| Exclusion list (`ExcludeExitNodes`) | **not supported** by Arti; emulated as `(allow or countries that currently have exits) - exclude`, then one pick as above | supported |
| Strict vs best effort | engine-level: `strict` => error, never relaxed | `StrictNodes` |
| New identity | no NEWNYM; we drop all tokens (`IsolationMap::clear`) so new streams get fresh tokens/circuits. Existing streams keep running | `SIGNAL NEWNYM` |
| DNS at exit | connect by domain name (`(host, port)` target) => exit resolves; local resolution never performed. Arti refuses local/private addresses by default (we keep this) | `SocksPort` remote DNS |
| State/cache | `TorClientConfigBuilder::from_directories(state, cache)`; state dir is locked (one client per state dir, `LocalResourceAlreadyInUse`) | `DataDirectory` |
| Shutdown | drop last `Arc<TorClient>`; `wait_for_stop()` (experimental) waits for state lock release (10 s cap). Streams already handed out are not forcibly closed | `SIGNAL SHUTDOWN` |
| Bridges / pluggable transports | feature-gated (`bridge-client`, `pt-client`), **not enabled** here | mature |
| Onion services | `onion-service-client` feature, **not enabled** here | yes |

## Geo limitations (honest)

* `available_countries` is derived from the live netdir (`dirmgr().timely_netdir()`): countries with at least one relay that has the Exit flag, a non-empty IPv4 exit policy, and a GeoIP country (Arti's embedded GeoIP DB). Returns `Err(Engine)` if the client is not ready; may be empty if the netdir is not usable. Never fabricated.
* Country of relays is GeoIP-derived (IP -> country DB), the same data Arti uses for `exit_country`; it is not a relay-declared fact and can be wrong.
* `probe_exit` performs a real plain-HTTP GET through Tor (default `http://api.ipify.org/`, configurable, http only), parses the IP, and sets `country` from an embedded-GeoIP lookup of the *measured* IP, `None` if the lookup or parse fails.
* Multi-country allow / exclude policies are emulated (see matrix); the engine picks one country, so traffic of one endpoint stays in one country and the full allow set is not used for load spreading. Unsatisfiable policy + `strict=true` => `NoExitForPolicy` (or `Engine` if an exclude-only policy cannot be evaluated because the relay list is unavailable). Non-strict policies degrade to "any exit" with a `warn!` log.
* Arti reports `ErrorKind::NoPath` when no circuit can be built to a chosen country; with a country applied it maps to `NoExitForPolicy`.

## Other behaviour

* `start` is idempotent, serialized by a lifecycle mutex, cancellable by `stop`, and bounded by `bootstrap_timeout` (default 180 s). Failure sets `EngineState::Failed`.
* No direct-connection fallback anywhere; `connect` before `Ready` returns `Engine("tor client is not ready")`.
* Probe URL is http-only on purpose (no TLS client over Tor streams needed).

## Live test

`cargo test -p cirquora-engine-arti --test live -- --ignored --nocapture` (needs internet; uses a temp dir, removed afterwards).

## rustls crypto provider

Arti's rustls runtime panics at first use without a process-wide `CryptoProvider` (found by the live test). The crate depends on `rustls 0.23` with `ring` and installs it in `ArtiEngine::new` (ignoring "already installed"). The workspace must not enable `aws-lc-rs` on rustls in a way that conflicts, or must install its own provider before creating the engine.

## Live test result (2026-12-02)

Bootstrap from empty dirs took about 6 s; probe via `http://api.ipify.org/` returned an exit IP with GeoIP country; 50 exit countries found in the netdir. (`check.torproject.org` redirects http -> https, so it is unusable as an http-only probe.)

## Live Tor test (arti)

Run 2026-12-02 20:45-20:52 EET (local time), `scripts/live-tor-10.sh` (debug build, one run on the public Tor network, temp data dir, ports 39000-39009 and 39020-39022). Versions: cirquora-daemon/cli 0.1.0, `arti-client =0.49.0`, rustc 1.99.0, macOS (Darwin 24.6). IPs are masked to the first two octets.

* **Start**: engine `Ready`, `start --all` for 10 SOCKS5 endpoints took 8.2 s (cold bootstrap included); all 10 `ready`, then `healthy`.
* **Exit IPs (https://api.ipify.org, socks5h, 3 rounds 60 s apart)**: 10 unique full exit IPs out of 10 in every round (30/30 requests succeeded). The IPs were identical per endpoint in all 3 rounds (stable circuit per endpoint, 10/10 stable). Round 1 masked: 37.114, 192.42, 147.90, 109.70, 109.70, 23.191, 171.25, 45.66, 185.220, 192.42. Two pairs share the first two octets (109.70.x.x and 192.42.x.x) but are different addresses (same relay operators' /16), so the full-IP count is 10 unique; masked-prefix count is 8. Exit countries reported by the daemon: NL x5, US, NO, AT, DE, DK. Uniqueness is chance/isolation-based, not guaranteed; the Tor network may legitimately hand two endpoints the same exit.
* **Hold, 10 simultaneous keep-alive TLS connections, 240 s**, a light GET every 15 s each: 160 requests, 10/10 connections survived, 0 resets, 0 reconnects, 0 errors. Latency p50 235 ms, p95 441 ms, max 2246 ms. Every 30 s the daemon showed 10 `healthy` endpoints with `active_connections` = 1 each (0 after the test).
* **Geo**: strict `allow=[DE]` started `ready`; exit IP (185.220.x.x) is DE per ipinfo.io (first run of the check, 0.7 s). Strict `allow=[ZZ]` and strict `allow=[VA]` (no exits): `start` failed with exit code 8, `no exit relay available for geo policy ... (strict policy)`, endpoint stayed `stopped`, listener never opened (connection refused). Fail-closed confirmed; no direct connection.
* **Shutdown**: `daemon stop` returned 0, daemon exited in 0.5 s, no listening ports left, socket file removed, no processes left, temp dirs deleted.
* **Bugs found**: none in the daemon. The first run produced only `SSLEOFError` because of a bug in the test client (SOCKS5 reply parsing consumed an extra byte); fixed in the script and the whole test re-run (the numbers above are from the second run). A curl check confirmed the daemon was fine.

## Unique exits: Cirquora enforces them best-effort, Tor does not guarantee them

Tor picks exits bandwidth-weighted and gives no promise that two isolation keys get different exits; collisions grow with pool size and with a restrictive geo policy. Cirquora therefore measures every endpoint's exit IP (the probe uses the same isolation key as the endpoint's traffic) and rotates only the newer of two colliding endpoints (`TorEngine::rotate_isolation`: a new `IsolationToken` for that key; other endpoints keep their circuits). Up to 8 attempts, jittered, 4 concurrent; otherwise the endpoint is `Degraded` with "could not obtain a unique exit IP (pool larger than available exits for policy?)". Sticky endpoints never yield.

### Live pool test (2026-12-02, `scripts/live-tor-pool.sh`, one run, debug build, macOS, temp dirs removed)

IPs masked to /16.

* **A. Pool of 20 endpoints, `unique_exit` on, no geo policy**: `start --all` returned after 4.2 s (cold bootstrap). 20 of 20 serving endpoints had distinct exit IPs (`exit_unique = true` everywhere) after 73 s from the start returning; 19 were unique after 14 s, the 20th took until 73 s (it needed a further rotation or a natural circuit change; the per-run attempt counter did not capture this phase: the script's log parse found 0 runs there, so "attempts used" is not measured for A). Real traffic check: 20 of 20 HTTPS requests through the endpoints succeeded, 20 distinct real exit IPs, and 20 of 20 matched the IP the daemon reported (so probe and traffic share circuits).
* **B. New IP on one endpoint** (`cirquora rotate pool-3`): took 1.9 s, 1 attempt, IP changed (147.90 -> 104.244), unique; daemon and real traffic agree; three other endpoints sampled kept the same IP both in the daemon's view and in real traffic.
* **C. Auto-rotation, interval 30 s (the minimum), 110 s observed**: 3 rotations (`ip_changed_at` deltas 25, 32, 30 s; IPs changed each time; the 4th IP happened to equal the first, 192.42.x.x, which is a different relay choice landing on the same operator /16 or the same address; it was not shared with another endpoint). The pool of 21 stayed 21/21 unique.
* **D. 10 endpoints, strict `allow=[DE]`** (the 20+1 others stopped first): all exits in DE; 9 unique after 8 s, one endpoint was `Degraded` for a while (visible at 14 s), and after 65 s all 10 were unique and `healthy`. One convergence run needing 1 attempt was logged. So uniqueness was achievable for 10 endpoints in DE on this netdir; with more endpoints than DE exits it would not be, and the endpoint would stay degraded with the message above rather than claim uniqueness (covered by the mock-engine test `strict_geo_with_few_exits_reports_honestly`).
* **Shutdown**: `daemon stop` rc 0 in 0.4 s, no listening ports, socket removed, no processes left.
* Caveat: a single run on the public network; numbers vary with the consensus and are not a performance guarantee. Existing connections keep their old circuit when an endpoint rotates; only new connections use the new one.
