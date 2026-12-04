# Relay allow-list: which relays the engine tells the firewall about

Status: implemented in `cirquora-engine` (contract + shared registry), `cirquora-engine-arti` (pre-dial gate),
`cirquora-engine-ctor` (best-effort set, never complete), `MockEngine` (scripted). Researched against arti-client / tor-* 0.49.0.

## Contract (`cirquora_engine::TorEngine`, all additive)

| Item | Meaning |
|---|---|
| `async relay_endpoints() -> Result<RelayEndpoints>` | `{ endpoints: Vec<SocketAddr>, generation: u64, complete: bool }`. Sorted, deduplicated, at most `MAX_RELAY_ENDPOINTS` (2048 = the netd helper's `MAX_RELAYS` plan limit, so a snapshot always fits). `generation` increments exactly when the set or `complete` changes. |
| `relay_endpoints_changed() -> watch::Receiver<u64>` | Value = generation. The orchestrator calls `update_relay_allowlist` on every change. |
| `ack_relay_endpoints(generation)` | The firewall now permits everything up to `generation`. Arti's gate waits for it (bounded, 3 s). Other engines ignore it. |
| Default (engines that implement nothing) | empty list, `complete: false`, receiver never changes. A caller can never mistake silence for coverage. |

`complete == true` means: every address the engine may dial is announced before the dial (Arti). `false` means "do not rely
on the list alone": always for C Tor, before start, after stop/failure, and when the set had to be truncated. (A superset
policy was built and measured for C Tor first; it does not work, see below.)

`cirquora_engine::RelayRegistry` implements the shared mechanics (bounded LRU, generation, watch, ack). The orchestrator side
now EXISTS in `cirquora-system` (see `docs/system-mode-architecture.md` section 3.5): a loop that does
`rx.changed()` -> `snapshot = engine.relay_endpoints()` -> `netd.update_relay_allowlist(snapshot)` -> `engine.ack_relay_endpoints(snapshot.generation)`,
and acknowledges ONLY after the helper confirmed the firewall permit (a mutation that acks first fails 6 of 11 tests in
`crates/cirquora-system/tests/relay.rs`). The initial list comes through the `RelaySource` seam (`EngineRelays`).

### What the daemon does with it (`cirquora-daemon`, `crates/cirquora-daemon/src/system.rs`)

* **Complete list (Arti):** nothing to decide; the loop keeps the firewall exact, the dial is held until the ack.
* **Incomplete list (C Tor, `complete == false`) with the protection ON:** the controller refuses to permit the tunnel and
  `connect` fails with the typed error `relay_list_incomplete` (nothing is installed when the engine already runs; otherwise the
  state stays closed with that warning in `last_error`). The daemon calls `SystemController::set_accept_incomplete_relay_list`
  on every whole-system connect with the per-connect choice, default `false`.
* **Opting in WEAKENS the kill switch** (the permit for Tor's own connections is best-effort, gaps are blocked by the firewall:
  availability suffers; with an identity rule that fits the platform there is no leak, with a destination-only rule see
  Remaining leak surface): `cirquora system connect --accept-incomplete-relay-list` (asks for confirmation, `--yes` to skip),
  IPC `system_connect{accept_incomplete_relay_list: true}`, Rust `Manager::system_connect_with(mode, SystemConnectOptions { .. })`.
  The choice is never saved (the next plain connect, `auto_connect` included, is refused again) and the daemon logs a warning.
* **Protection OFF or a mock engine:** the list is irrelevant, no refusal.
* **Direct-path features** (anything that dials without Tor, today the GeoIP updater with `geoip_update_via=direct`): the daemon
  declares them with `set_direct_egress_features` at connect and whenever the settings change. Protection on: `connect` is refused
  with `direct_egress_feature` (nothing installed), a feature declared while a protected session runs becomes an event and
  `last_error`, and the updater's own dial is refused at dial time as well. Protection off: warning only.
## Arti: what 0.49 exposes

* `TorClient::dirmgr()` (netdir, consensus events), `circmgr()`, `chanmgr()` are reachable with `experimental-api`.
* `GuardMgr` is **not** reachable: `CircMgr` keeps it in a `pub(crate)` accessor; there is no public guard list, no guard-change
  event and no pre-dial callback in the guard manager or the channel manager (`ChannelFactory` is fixed at construction).
* The runtime is pluggable: `TorClient::with_runtime(R)`. All relay/directory/bridge TCP goes through the runtime's
  `NetStreamProvider::connect(addr)`.

**Design (pre-dial gate, exact, no superset).** `gate::GateTcp` wraps the TCP provider (`RuntimeSubstExt::with_tcp_provider`).
Before every `connect` it calls `RelayRegistry::announce(addr)`: a new address is inserted (generation +1, watch fires) and,
if somebody subscribed, the dial waits until the subscriber acknowledged that generation or 3 s passed. Known addresses
cost one hash lookup. Hence the orchestrator can update the firewall atomically BEFORE the SYN. Tested: the connection is
provably held back until the ack (listener does not `accept` early), a failed dial still leaves the address announced,
without a subscriber the gate never blocks.

Live (public Tor, fresh state, 170 s): generation 1 -> 7 within the first 8 s (cold bootstrap: fallback caches, then
guards), then stable; 6 distinct endpoints (5 IPv4 ORPorts, 1 IPv6) all announced before use; every 5 s an `lsof` of the
process was cross-checked against the list, no unannounced peer was reported; stop -> empty and `complete=false`.

### Remaining leak surface (Arti)

1. **Ack timeout.** If the orchestrator is slow, the dial proceeds after 3 s. The firewall then drops it (that is the safe
   direction: nothing connects outside the permit set); the effect is a failed channel attempt, not a leak.
2. **No subscriber -> no wait.** With nobody listening the list is only "recent", not "before". The orchestrator must
   subscribe before arming protection.
3. **Eviction.** Above 2048 distinct addresses the least recently *dialed* one is evicted; a still-open channel to an
   evicted address would lose its permit (the threat model forbids an established-shortcut). A normal client talks to tens of
   relays per day, the cap is far above that.
4. **Only TCP of this runtime.** Anything else the daemon does (own HTTP clients, GeoIP update) is outside the gate; those
   must use Tor streams or the engine identity rule (threat model I2).
5. **IPv6.** Arti dials IPv6 ORPorts when the relay has one (seen live). With IPv6 policy `Block` those are dropped and Arti
   falls back to IPv4; the list still contains them (harmless).
6. **Destination-only rule.** An `ip:port` permit lets *any* local process reach that relay (threat model V27). Process
   identity must remain the primary rule; the list is the secondary one.
7. Bridges / pluggable transports are not enabled in this build. When they are, the PT process address is dialed by the
   PT binary, outside the gate (its exemption must be identity-based).

## C Tor: what the control port exposes

* No pre-dial hook. `GUARD` and `ORCONN LAUNCHED` events are emitted when the connection attempt is already starting.
* `GETINFO entry-guards` lists the sampled guards (20 on a fresh state) by fingerprint (+status), no addresses.
  `GETINFO ns/all` lists every relay with `r nick id digest date time IP orport dirport` and flags. `GETINFO orconn-status`
  lists current OR connections by fingerprint. Events: `NEWCONSENSUS`, `GUARD`, `ORCONN`. Hard-coded fallback caches and
  authorities are not queryable at all.

**The superset policy was tried and measured, and rejected.** First design: all Running `Guard`/`Authority` relays of the
consensus + bootstrap sources, `complete = true`. Live, fresh state, public network: the guard superset is already 5341
relays (consensus: 9880 relays), above the helper's 2048-relay limit, and `lsof` of the tor child showed it dialing
non-guard relays (flags `Fast Running V2Dir Valid`, i.e. plain directory caches) while bootstrapping, in 3 of 5 runs. Covering
those means permitting essentially the whole network, which neither fits the plan limit nor filters anything. So C Tor is
reported honestly as best effort.

**Design (best effort, `complete` always `false`).** `relays::track` publishes
`bootstrap sources` ∪ `Authority-flagged relays` ∪ `sampled guards (entry-guards via ns/all)` ∪ `relays seen in ORCONN`:

* bootstrap sources: 9 authority DirPorts + 200 fallback ORPorts embedded in `data/bootstrap_dirs.txt` (generated from
  tor-dircommon 0.49.0, which tracks C Tor's lists), so a cold start is covered;
* refresh on `NEWCONSENSUS` / `GUARD` (coalesced 200 ms), slow timer `relay_refresh` (15 min), 2 s polling until the first
  consensus is readable; every refresh also reads `orconn-status` (connections that already exist);
* `ORCONN` events add the relay (bounded LRU of 256, fingerprints seen before the consensus are resolved later); closing does
  not remove it, so an established channel keeps its permit; IPv4 only (`ClientUseIPv6` is 0);
* ~240 addresses on a fresh run; generation only moves when the set changes.

Live (public Tor, 100 s, fresh state): list of 240, 0 of 61 sampled peer observations outside the list; an earlier run of
the same code before the `orconn-status`/pending-fingerprint fix had 24 of 72 outside (connections made during bootstrap,
before the consensus could resolve them). Small sample; short-lived dial-and-close connections between two refreshes are
still invisible by construction.

### Remaining leak surface (C Tor)

1. **Not complete, by design.** Tor can dial a relay that the list does not (yet) contain: a directory cache or a new
   sampled guard picked after the last refresh, connections that open and close between refreshes. Under a kill switch that
   relies on this list alone those dials are blocked (tor retries other relays; availability suffers, no leak); under a
   destination list that is *too wide* the leak is of the other kind (any local process reaches those relays).
2. **Fallback list drift.** C Tor compiles its own fallback list; the embedded one (Arti's, same upstream) can differ by a few
   caches.
3. **Authority ORPorts** are not embedded (only DirPorts); they appear once a consensus is known (Authority flag).
4. **IPv4 only.** If `ClientUseIPv6` is ever enabled, IPv6 ORPorts must be added.
5. Eviction and destination-only notes as for Arti (3 and 6).

## Mitigation options (ranked)

(Option 5 is implemented: the orchestrator refuses `complete == false` with protection on unless the user opts in.)

1. **Process identity as the primary egress rule** (already the design: `uid`/`skuid`, WFP app id), the list only where
   identity is impossible (macOS pf `user` weakness). Then C Tor's gaps cost nothing: its own sockets are permitted by identity.
2. **Prefer Arti for list-based platforms**: its list is exact and updated before dialing.
3. **C Tor, close the gap by taking over relay choice**: pin guards (`EntryNodes` + `StrictNodes`, `UseEntryGuards 1`) and fetch
   directory data only from authorities/fallbacks (`FetchDirInfoEarly`-style options are not enough; would need a patched
   policy). Costs anonymity properties (user-chosen guards) and needs an explicit product decision.
4. **C Tor, hold the network while the list refreshes**: `SETCONF DisableNetwork=1` on `NEWCONSENSUS`, apply, `DisableNetwork=0`.
   Closes the new-guard race at the price of a hiccup per consensus. Not implemented; does not help directory caches.
5. **Orchestrator**: on `complete == false` never claim a protected state through the list alone (Arti before start, C Tor
   always): keep identity as the rule and use the list as an additional permit, or delay `Connected`.
6. **Bridges** (when enabled): list bridge addresses from config as exact entries; PT processes need an identity rule.

## Tests

* `cirquora-engine`: registry (bounded LRU, generation, watch, ack ordering, timeout), mock injection, safe default.
* `cirquora-engine-arti`: gate ordering (held back until ack, announced before a failed dial, never blocks without subscriber).
* `cirquora-engine-ctor`: `ns/all` / `entry-guards` / `ORCONN` parsers with fixtures (IPv6, bad identity, lost flag, closed
  connections), tracker state bounds, bootstrap-list sanity, engine-level event injection through the fake control port
  (`GUARD`, `NEWCONSENSUS`, `ORCONN`, `orconn-status`), crash -> incomplete.
* `cirquora-system`: `EngineRelays` adapter maps endpoints to `RelayAddr`; `tests/relay.rs` the allow-list loop (ack ordering, failure injection, incomplete lists, direct-path features).
* `cirquora-daemon` (`tests/system.rs`): an incomplete list is refused by default and accepted per connect (API and IPC), never sticky, irrelevant without protection; a `direct` GeoIP setting refuses a protected connect and flags a running session.
* Live (ignored, public network): `cargo test -p cirquora-engine-arti --test live live_relay_endpoints -- --ignored --nocapture`
  and the same for `-p cirquora-engine-ctor` (`CQ_RELAY_LIVE_SECS`, default 150): masked endpoints, generations, and a
  cross-check of the process's real peers with `lsof` (asserted for Arti, reported for C Tor).
