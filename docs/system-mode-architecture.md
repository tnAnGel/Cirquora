# Whole-system mode: orchestrator architecture

Crate: `crates/cirquora-system` (`SystemController`). Decision: [design-notes.md](design-notes.md#whole-system-mode). Threat model and invariants I1..I10:
[system-mode-threat-model.md](system-mode-threat-model.md).

**Verification status.** Everything marked "ran" below was executed on the development machine against the netd **mock**
backend (packet-permit model), a fault-injecting mock Tor engine and in-memory TUN devices; nothing touched this machine's
network, firewall, routes or DNS. One live run used the real Arti engine on the public Tor network with the mock helper
(section 12). Real OS backends (nftables, pf, WFP) are verified elsewhere (Linux container lab) and are **not** covered by
this document.

## 1. What the controller is

`SystemController` is the only place where the pieces of whole-system mode meet:

```
                       UI / CLI / IPC (daemon, other clients)
                                    |  connect, disconnect(restore?), restore, set_protection,
                                    |  apply_settings, refresh_lanes, retry, adopt, shutdown
                                    v
   +-------------------------- SystemController (cirquora-system) -----------------------------+
   |  state machine (state.rs, pure)     supervisor task      status publisher (<= 4 Hz)       |
   |  Rt: measured posture, gate,        prober task          events (broadcast, not coalesced)|
   |      tunnel_open, plane_up, ...                          StatsHook (optional recorder)    |
   +--------+----------------------+----------------------+-------------------+----------------+
            |                      |                      |                   |
     netd::Engine            TunProvider            LanePool            TorEngine
     (order-enforcing,       (netd fd handoff       (8..22 lanes,       (Arti / C Tor / mock:
      rollback to safe        FdTun, or MemTun)      pick, refresh,      resolve, probe_exit,
      side; client = a                |              all_dead)           start)
      NetBackend)                     v                   ^
                              tunstack::Stack ------ FlowHandler ------+   (flow -> lane -> stream)
                              (smoltcp, TCP only)    DnsHandler  ----> DnsService -> TorEngine::resolve
```

| Piece | File | Role |
|---|---|---|
| `SystemController`, builder, commands | `controller.rs` | public API, serialised by `cmd` lock |
| runtime state `Rt`, publisher, session plumbing | `core.rs` | shared state under a std mutex, never held across `.await` |
| supervisor + prober | `supervisor.rs` | turns signals into helper actions; wake detection and drift checks (`netd.reconcile`) |
| relay allow-list loop | `relay.rs` | engine announces a relay address -> helper permits it -> engine acknowledged (section 3.5) |
| pure derivation + legal transitions | `state.rs` | `derive(Inputs) -> (SystemState, ProtectionState)`, `is_legal`, `path` |
| flow handler, gate, pool slot | `flows.rs` | TCP flow -> `LanePool::pick` -> `LaneHandle::connect` |
| DNS handler, LAN forwarder | `dns.rs` | `DnsService` + reverse name map + LAN-name policy |
| reverse map | `names.rs` | bounded `ip -> name`, no fake IPs |
| TUN abstraction | `tun.rs` | `TunProvider`, `AnyTun`, `MemTunProvider`, `FdTunProvider` (unix) |
| errors, events, config | `error.rs`, `events.rs`, `config.rs` | typed errors (`helper_missing`, ...), event enum, timers |

`#![forbid(unsafe_code)]`. The privileged helper is reached only through `cirquora_netd::Engine`, which enforces the order
invariant itself, so a bug in the controller cannot open a window (the controller adds its own safe-side behaviour on top).

## 2. State machine

![SystemState machine](assets/system-mode-states.svg)

`SystemState` and `ProtectionState` come from one pure function, `state::derive`, of observed and **measured** inputs
(`state::Inputs`). The controller never writes a state directly; it changes inputs and calls `republish()`.

| Situation (inputs) | `SystemState` | `ProtectionState` |
|---|---|---|
| no session | `Disconnected` | `Off` (or `Blocking{since}` when rules from an earlier run were adopted / left by a failure) |
| `connect` installing rules | `Preparing` | `Off` |
| rules measured, tunnel not yet permitted, never opened | `Connecting{lanes_up,lanes_total}` | `Blocking{since}` |
| tunnel permitted, all lanes | `Connected` | `Armed` (measured) |
| tunnel permitted, 1..N-1 lanes | `Degraded{..}` | `Armed` |
| tunnel permitted, all lanes, but the relay allow-list could not be updated (`relay_allowlist_failed`) | `Degraded{N,N}` (not fully healthy; new relay dials stay blocked by the firewall) | `Armed` |
| tunnel closed after having been open, or no lane, or pool start failing | `Blocked` | `Blocking{since}` |
| within the `retry()` window | `Connecting{..}` | as measured |
| protection on, helper silent for `measure_fail_threshold` measurements | `Failed{helper_missing}` | `Unavailable` |
| protection on, measured posture `Disarmed` (rules vanished) | `Blocked` until repaired | `Unavailable` |
| protection **off** (user-confirmed), tunnel closed because Tor is down | `Blocked` (banner) | `Off`; the helper is never asked to block |
| `disconnect` / `restore` running | `Disconnecting` | as measured |
| a step failed | `Failed{reason}` | `Blocking{since}` when rules exist, `Unavailable` when unknown |

Properties (property-tested, `state.rs`):

* **Legal transitions only.** `is_legal` is the table of the threat model (section 5.1) plus `Disconnected -> Disconnecting`
  (restore of adopted rules). `republish` walks `state::path` (shortest legal path, e.g. `Failed -> Connecting -> Connected`) so
  consumers of the event stream never see an illegal edge. A test replays every recorded event chain and checks it.
* **I7.** `derive` returns `Connected`/`Degraded` only with protection `Armed` when protection is on; with the tunnel open, a
  measured `Blocking` or `Disarmed` posture yields `Blocked`.
* "Connected" needs `plane_up && tunnel_open && lanes_alive >= 1`.

## 3. Connect, Tor down and recovery, disconnect

![Sequences](assets/system-mode-sequence.svg)

### 3.1 Connect

1. `connect()` (serialised by the `cmd` lock; refuses while connected/connecting) validates settings and config, sets phase
   `Preparing`, asks the `RelaySource` for relay endpoints and builds the `NetPlan`.
2. `netd::Engine::connect(plan)`: `arm_protection` (posture `Blocking`) -> `prepare` -> `verify`, with the engine's own rollback.
   The measured posture and the report are taken from its outcome; protection state is `Blocking{since}` (measured), never assumed.
3. `TunProvider::acquire(plan)` (after the interface exists), then the stack task starts on the device. The supervisor and the
   prober tasks start. `connect()` returns here: the network is blocked, lanes come up in the background.
4. The supervisor starts the `LanePool` (engine bootstrap can take a minute; a failing start is retried with backoff and shows
   `Blocked` + last error). When `>= 1` lane serves and the engine is `Ready`, the first open is immediate: `Engine::tor_usable()`
   (unblock, then verify posture `Armed`; if the measurement disagrees the helper blocks again and the controller stays closed),
   then the **flow gate opens**, then the state derives to `Degraded`/`Connected`.

Failure policy (I8): any failure after the rules exist leaves them in place. `Failed{reason}`, protection `Blocking`, the error
returned. The user decides: `connect()` again (from `Failed`), `disconnect()`, `restore()`. Without protection nothing is armed, so
a failure rolls the tunnel back completely. Failure before `arm_protection` succeeded: state `Failed`, protection `Off`/`Unavailable`,
and the message says that the network is not protected.

### 3.2 Tor down and recovery

Signals (supervisor tick, default 100 ms, plus engine state changes): lane pool `lanes_alive`, `TorEngine::state()`, and an
engine-level liveness probe (`probe_exit`, dedicated isolation key). `candidate` = engine `Ready` and `>= 1` lane and probe not failing
(`probe_fail_threshold` consecutive failures).

* **Down edge, no hysteresis.** `open && !candidate`: the flow gate (an atomic, no lock, no I/O) is closed first, then
  `Engine::tor_unusable()` = `block()`. State `Blocked`, protection `Blocking{since}`, event `Blocked{network_blocked: true}`. If `block`
  fails, the gate stays closed (the stack carries nothing) and the reconcile step retries; rules persist.
* **Engine restart.** Engine `Failed`/`Stopped` while a session runs: `TorEngine::start()` with exponential backoff.
* **Recovery needs hysteresis.** `unblock` happens only when `candidate` has held for `recovery_stable` (3 s default) **and** a probe
  succeeded after that moment and is fresh (`probe_fresh`). Then `tor_usable()` (measured `Armed`) and only after it succeeded the gate
  opens. A flapping Tor therefore cannot cause a block/unblock storm (test: 12 toggles, at most one re-open).
* **Protection off.** The helper is never asked to block; Tor down gives `Blocked` + `Off` + event
  `Blocked{network_blocked:false}` (warning banner). After `off_fallback_grace` the TUN/routes/DNS are torn down
  (`TunnelPaused`) so the user's direct network works; on recovery the tunnel is rebuilt with a fresh TUN (`TunnelResumed`). Enabling
  protection while paused arms first, then rebuilds (still no window).
* **Retry** (banner button): refreshes all lanes, resets backoffs and shows `Connecting` for `retry_window` (20 s).

### 3.3 Disconnect and restore

`disconnect(restore_network)`: gate closed, phase `Disconnecting`, supervisor/prober aborted, stack stopped, lane pool shut down (open
flows are cut; the kernel rules are still in force), then `Engine::disconnect` = `block` -> `teardown` -> `disarm` (-> stateless
`restore` when asked). A failing helper step stops the flow with the kill switch armed: `Failed`, call again.
`restore()` is the emergency path (also after `shutdown`): it stops the session and runs the helper's stateless `restore`; the
report's `errors` make the state `Failed` with protection `Unavailable` and a message to run `cirquora-restore`. Idempotent; a missing
helper yields the typed error `helper_missing` and state `Failed`.

### 3.4 Runtime protection toggle

`set_protection(enable, ProtectionOpts{confirmed, force})`:

* **enable** while connected: `Engine::set_protection(true, plan, tunnel_carrying)` arms with the tunnel permit only if the tunnel is
  already open, so there is neither a window nor an interruption; measured posture afterwards.
* **disable**: needs `confirmed` (else `confirmation_required`); refused with `wrong_state` while the network is blocked (tunnel not
  healthy) unless `force`; the helper disarms with the tunnel up (all traffic is already inside the TUN). Never automatic.
* not connected: only the stored setting changes.

### 3.5 Relay allow-list loop (security-critical)

Contract and engine side: [relay-allowlist.md](relay-allowlist.md). The loop (`relay.rs`, one task per session) subscribes to
`TorEngine::relay_endpoints_changed()` **before** the plan's relay snapshot is taken (an address announced during `connect` cannot be
missed), then, on every change, kick (rules re-installed from the plan) or fallback poll (`relay_poll`):

1. `snapshot = engine.relay_endpoints()`. Older generation than the applied one -> ignored (stale). A burst of changes is coalesced: only
   the latest snapshot is applied. Addresses the helper would reject (loopback, unspecified, multicast, port 0) are dropped and make the
   list *not faithful*; at most `MAX_RELAYS` (2048) go to the helper, more also makes it not faithful.
2. Protection on: `netd.update_relay_allowlist(list)` (atomic replace in the kernel rules) under the helper lock with a short deadline
   (`relay_apply_timeout`, 5 s). Only **after the helper answered OK**: `engine.ack_relay_endpoints(generation)`; Arti's pending dial
   then proceeds. Protection off: no rules exist, the list is only remembered in the plan (a later `set_protection(true)` installs it) and
   the engine is acknowledged.
3. **Failure (helper error, timeout, rules vanished): no ack.** The dial stays held back (after its own 3 s the firewall drops it: the
   safe direction), `last_error` = `relay_allowlist_failed: ...`, event `RelayAllowlistFailed`, state `Degraded` while the tunnel is
   open, retry with exponential backoff (`restart_min`..`restart_max`). The first success acknowledges and heals the state.
   `RelayAllowlistApplied{generation,count}` is emitted for every success.
4. **Incomplete list** (`complete == false`: C Tor always, Arti before start / after stop, a truncated set, an engine that errors):
   with protection on and an engine that really dials the network, the tunnel is **not permitted** (the supervisor's `candidate` stays
   false: state `Connecting`/`Blocked`, no `unblock`) unless the caller set the runtime flag
   `SystemController::set_accept_incomplete_relay_list(true)` (or the builder option; never persisted, default refuse). A typed warning
   is surfaced once per condition: `last_error = relay_list_incomplete: ...` and `SystemEvent::RelayListIncomplete{reason, accepted}`.
   `connect()` refuses up front (`SystemError::RelayListIncomplete`, nothing installed) when the engine is already `Ready` and its list is
   visibly incomplete; an engine that is not started yet is judged by the loop once it is ready. Withdrawing the flag while connected
   closes the tunnel again. A `MockEngine` (`EngineKind::Mock`) dials nothing, so its list never gates anything.

Shutdown / disconnect / restore abort the loop with the session: no ack is ever sent after that, the pending dial times out on the
engine's side, and the rules stay.

### 3.6 Drift, wake and network change (V11, V12, V13)

The supervisor asks the helper to `reconcile` (routes/DNS/TUN/kill switch re-measured and repaired, always to the safe side first: a
vanished kill switch is re-armed in `Blocking`, never `Armed`) in three cases:

* **periodic**: `reconcile_interval` (30 s; the cheap `status` check of every 2 s is separate, see section 8);
* **network change**: `SystemController::notify_network_change()` (the netd client exposes no such signal; the daemon or UI forwards the
  OS notification, for example NetworkManager/`route monitor`/`NotifyIpInterfaceChange`);
* **wake**: the wall clock advanced more than `wake_jump` (5 s) beyond the monotonic clock between two supervisor ticks (`wake_detected`;
  the clock is injectable). Event `WakeDetected{slept_ms}`; lanes are refreshed (stale circuits), the liveness probe runs, the relay list
  is pushed again, and a reconcile follows at once. A forward wall-clock step is indistinguishable from a sleep and also triggers
  this (harmless).

The result is measured again (`status`). If the kill switch was re-armed or the TUN re-created, the controller closes the flow gate and
its side of the tunnel permit (the helper never re-arms with a permit), withdraws the permit with `block()` if it had been open, hands the
stack a **new TUN device** when `tun_recreated` (the old descriptor is stale) and lets the normal recovery (hysteresis, probe) re-open.
Drift is reported as the event `DriftDetected{reason, rearmed, reprepared, tun_recreated, errors}` next to the measured
`ProtectionState`; what could not be repaired is `last_error = drift_unrepaired: ...` and the posture stays on the safe side. A TUN that
disappears between two measurements goes through the same repair first and only becomes `Failed{tunnel_lost}` if the helper cannot
re-create it.

## 4. Concurrency model

* `cmd` (tokio mutex) serialises user commands and may be held long (lane-pool swap). `net` (tokio mutex) serialises *sequences of
  helper calls* and is held briefly; the supervisor takes only `net`, so the "Tor down -> block" reaction never waits for a long command.
* Commands that stop a session abort the supervisor while holding `cmd`; the supervisor can only be waiting for `net` or idle at that
  point (the helper is idempotent, so an abort mid-call is safe). Before acting, the supervisor re-checks phase and flags **under** `net`.
* `Rt` is a std mutex never held across `.await`; every derived state change goes through `republish`.
* Commands that do not fit the state fail fast (`wrong_state`), they are not queued.
* Tests: 6 seeds x 16 racing tasks x 6 random commands each (connect, disconnect, restore, protection on/off, retry, refresh, lane
  faults) converge, never deadlock (60 s guard) and never record a leak; the final `disconnect` always ends `Disconnected` and clean.

## 5. Data path glue

* **Flow handler** (`flows.rs`): gate closed -> refuse (RST). Destination private/loopback/link-local/multicast -> refuse (LAN is exempted by
  the firewall and routes, never carried through Tor). Otherwise name map lookup: known name -> `TargetAddr::Domain(name, port)` (the exit
  resolves it), else `TargetAddr::Ip`. Then `LanePool::pick(FlowKey{host-or-ip, port})` and `LaneHandle::connect`. `NoLane` -> refuse; no
  direct fallback exists anywhere.
* **Reverse name map** (`names.rs`): filled by the DNS handler from A/AAAA answers it just gave (public addresses only), bounded
  (capacity 8192, TTL 30 min, newest wins). Trade-off: several names can share one IP; an application that connects to an IP learned for
  another name reaches whatever the exit resolves the newest name to.
* **DNS handler** (`dns.rs`): `SystemDns::answer_via(transport, query)` over `DnsService::answer_from` (everything via `TorEngine::resolve`, cache, rebinding guard, `Ipv6Policy` from
  settings, local names NXDOMAIN). With `lan_exempt` and a `LanForwarder`, single-label/private-suffix/private-reverse names go to the LAN
  resolver instead (public names never do). The isolation key is a fixed `system:dns` (not a lane key).
  **TCP path:** `SystemDns::answer_tcp` / `serve_tcp` (2-byte framing, sequential queries, zero/oversized frame closes the connection) answer
  with `Transport::Tcp`, so a large answer is delivered whole and never carries `TC=1`; the `DnsHandler` impl (the stack's entry point) uses
  UDP semantics, i.e. `TC=1` above 512 bytes (or the client's EDNS size). Wiring: section 11 item 4.
* **UDP** other than DNS is dropped by the stack and counted (`blocked_udp_packets`); the status adds the helper's kernel counter. ICMP,
  fragments, IPv6 (`Block`) are dropped by the stack (see tunstack docs).
* **TUN**: `TunProvider::acquire` after `prepare`+`verify`; unix `FdTunProvider` wraps a descriptor the helper hands over
  (`FdSource`, the SCM_RIGHTS transport belongs to the daemon); tests use `MemTunProvider`.

## 6. Settings application (3.6)

`apply_settings(new)` validates (`SystemSettings::validate`: lanes 8..=22, rotation >= 60 s, ...) and stores. While connected:

| Field | Effect |
|---|---|
| `lanes`, `lane_rotation_secs` | **live**: a new pool is started, must serve `>= 1` lane, then replaces the old one (make before break, old pool shut down in the background). Failure keeps the old pool and returns `lanes`. Test: never `Blocked` during the swap. |
| `dispatch` | **live** (`LanePool::set_dispatch`) |
| `ip_protection` | through `set_protection` (needs confirmation to switch off); `apply_settings` refuses a different value while active |
| `ipv6`, `udp`, `lan_exempt`, `exit_countries` | stored, take effect on the next connect; `pending_reconnect()` lists them |
| `mode`, `auto_connect` | stored only |

## 7. Status, events, statistics hook

* `status()` is fresh (measured protection, lane snapshot, stack and helper UDP counters). `subscribe()` is a `watch` published by a
  dedicated task, at most one change per `publish_interval` (250 ms); tests check the 4 Hz bound with the production interval.
* `events()` is a `broadcast` channel, **not** coalesced: `StateChanged`, `Blocked`, `Unblocked`, `Restored`, `HelperMissing`
  (code `helper_missing`), `ProtectionChanged`, `ProtectionRepaired`, `LeakFinding`, `Error{code}`, `TunnelPaused/Resumed`,
  `SettingsApplied`, `RelayAllowlistApplied`, `RelayAllowlistFailed`, `RelayListIncomplete{reason,accepted}`, `DriftDetected`, `WakeDetected`, `DirectEgressFeature{features,refused}`, `Shutdown{rules_left_in_place}`.
* `StatsHook` (`on_status`, `on_event`) is the attachment point for the statistics project; it runs in the publisher tasks, never in the
  state machine.
* `last_error` in `SystemStatus` is `"<code>: <message>"`; new typed codes: `relay_list_incomplete`, `relay_allowlist_failed`, `direct_egress_feature`, `drift_unrepaired`.
* `status()` derives state and protection from the same inputs under one lock, so it never mixes a fresh field with a stale derivation.

## 8. Measurement, reconcile, verification

(Helper-level drift repair, wake and network-change handling: section 3.6.)

Every `measure_interval` (2 s) the supervisor reads `Engine::status()` (cheap, measured). Consequences:

* posture `Disarmed` while protection is on: the rules vanished (other software flushed them). The supervisor re-arms (`set_protection(true)`
  with the permit only if the tunnel is open), event `ProtectionRepaired`.
* posture `Armed` while the controller believes the tunnel closed: `block()` again. Posture `Blocking` while open: the controller closes its
  side and re-runs the recovery.
* the TUN vanished: the helper re-creates it (3.6); `Failed{tunnel_lost}` only when that fails, the rules stay.
* unmeasured status (dry-run helper) or errors: after `measure_fail_threshold` in a row the helper is "unreachable" (typed error and event
  `helper_missing`, state `Failed`, protection `Unavailable`); the first good measurement clears it.

Every `verify_interval` (15 s) `Engine::verify()` runs: leak findings (protection on) -> event `LeakFinding`, gate closed, `block()`, state
`Blocked`; the report's kernel UDP counter feeds the status.

## 9. Shutdown and crash safety (I5)

* `shutdown()`: stops tasks and pool. **Protection on:** the tunnel permit is withdrawn (`Blocking`), the rules **stay**, the report and the
  event say `rules_left_in_place: true`. **Protection off:** the tunnel is torn down. Idempotent; `restore()` still works afterwards.
* Dropping a `SystemController` only cancels and aborts tasks; it never calls the helper.
* A crashed daemon leaves kernel rules (`Blocking` or `Armed`). The next process calls `adopt()`: it measures, withdraws a leftover tunnel
  permit (`Armed` -> `Blocking`), reports `Disconnected` + `Blocking{since}` and opens nothing. `connect()`, `disconnect()` or `restore()`
  then take over (all idempotent).
* No path in the controller removes the kill switch without a user command: `disconnect`, `restore`, confirmed `set_protection(false)`.

## 9a. Network features outside Tor (I2)

`set_direct_egress_features(vec![...])` (or the builder) declares features of the daemon/engine that use the direct path, for example the
GeoIP updater with `geoip_update_via = direct`. With protection on, `connect()` refuses with `direct_egress_feature` and emits
`DirectEgressFeature{refused: true}` (nothing is installed); with protection off it only warns (`refused: false`); declared while a
protected session runs: warning event + `last_error`, state unchanged (the controller cannot stop another component). The daemon must
supply the list (it knows the settings); the engine-side identity rule remains the real barrier (threat model I2, V16).

## 10. Invariants and tests

All tests: `cargo test -p cirquora-system` (68 tests, ~25 s). "Ran" = executed as part of this work.

| Invariant | Test (file) | Status |
|---|---|---|
| I1 no direct egress | mock permit model: `leaks()` empty in every test; fault matrix: 9 ops x {Before, After, mid-prepare/teardown substeps} x call 1/2 = 48 scenarios, plus helper death after 0..=40 calls (`netd_faults.rs`); property test over random commands and faults (`robust.rs`, 14 cases by default, `SYSTEM_PROP_CASES=300` run once) | ran |
| I2 engine only talks to Tor | not testable at this layer (process-identity rules live in the helper backends) | not covered here |
| I3 no DNS off Tor | DNS through the tunnel answered by `TorEngine::resolve` only; non-Tor resolver absent from the code (`pipeline.rs`) | ran (mock engine) |
| I4 family closure (UDP etc.) | non-DNS UDP dropped and counted (`pipeline.rs`); ICMP/IPv6 are tunstack tests | ran for UDP |
| I5 rule persistence | `shutdown` and `drop` keep the rules; adopt after a "crash"; property: shutdown never disarms (`lifecycle.rs`, `robust.rs`); a deliberate mutation (disarm on shutdown) was caught by the lifecycle test | ran (mock) |
| I6 ordering | helper op order test; `Engine` guards (`netd_faults.rs::order_of_helper_operations...`) | ran |
| I7 measured state | `derive` property test; status invariant after every command of the property test; verify that hides the default-deny rule fails the connect and never unblocks | ran |
| I8 no resurrection of direct paths | failed connect leaves the network blocked; TUN acquisition failure; protection never `Off` without a confirmed user command (property) | ran |
| I9 helper authority | helper's own tests | not covered here |
| I10 idempotent recovery | restore twice after every fault scenario and after random sequences, machine clean | ran (mock) |

Other tests: full pipeline (1 MB echoed through 8 mock lanes over MemTun with a smoltcp client host), connect by name, private
destinations refused, 3 of 8 lanes dead -> `Degraded`, all dead -> `Blocked` + `block` applied + flows refused, recovery with measured
hysteresis and exactly one unblock, engine crash -> block -> engine restart -> re-open, probe-only failure and flapping, protection
toggles (no state change, no window), protection off + Tor down (no `block`, pause, resume), enabling protection while paused (arm before
prepare), helper missing (typed error, event), rules flushed underneath (repaired), leak finding (blocked), live lane-count/dispatch/rotation
changes, 4 Hz coalescing, stats hook, 50 connect/disconnect cycles (no task or descriptor growth, mock clean each cycle, 25 of them
carrying an echoed flow), LAN resolver forwarding, `FdTunProvider` over a socketpair.

Added with the relay/drift work (all ran against the mock): `relay.rs` - an announcing mock engine plus a probe that records the
helper's permit set at every acknowledgement: every ack equals the engine's set of that generation (checked over 25 sequential dials,
a 120-change flapping burst, a stale snapshot, a vanished rule set); failure injection on `update_relay_allowlist` (before, after-effect) keeps the
dial blocked, degrades, backs off and heals; protection off; shutdown with a pending dial acks nothing and keeps the rules; incomplete
lists (refused at connect, closed until accepted, closed again when withdrawn, irrelevant without protection and for a mock engine);
direct-path features. A mutation (ack before the update) fails 6 of the 11 tests. `drift.rs` - routes gone (network-change signal and
periodic), rules flushed (re-armed `Blocking`, permit re-opened only after hysteresis), TUN gone (re-created, new device carries an
echoed flow), wall-clock jump (wake), unrepairable drift reported. `robust.rs` - the command sweep also issues network-change,
route tampering and relay-set changes; a second property races protection toggles with Tor-down events, engine crashes,
relay changes and drift while a monitor checks I1/I7/I8 every 3 ms (200 cases x 3 runs, all passed; default 10 cases).
`dns.rs` unit tests - a 714-byte answer: `TC=1` over UDP, whole over TCP with framing, two queries on one connection. Rules flushed
by root are deliberately not generated in the sweep: any helper step after a flush is a model-level leak (threat model T6, root wins); that case is the measured
repair test in `drift.rs`.

## 11. Needs from other components: status

This section used to be a list of requests to other crates. All six are now resolved in the code; what remains open is noted per item.

1. **Relay allowlist.** Done. The initial list comes through `RelaySource` (`EngineRelays` for the engine's own), live updates through the loop in 3.5.
   The daemon passes the user's explicit choice for C Tor (`--accept-incomplete-relay-list`, never saved, never used by `auto_connect`) to
   `set_accept_incomplete_relay_list` and declares direct-path features with `set_direct_egress_features` (`crates/cirquora-daemon/src/system.rs`);
   with the protection on, an engine with an incomplete list (C Tor) or a setting that would bypass Tor (`geoip_update_via=direct`) makes `connect` fail
   (`relay_list_incomplete`, `direct_egress_feature`) before anything is installed. See [relay-allowlist.md](relay-allowlist.md).
2. **TUN descriptor hand-over.** Done on unix. The daemon adopts the descriptor from the helper through `NetdClient::tun_handoff()` (`SCM_RIGHTS`,
   `HelperFdSource`) after `prepare` + `verify`, and takes it again after `reconcile` reports `tun_recreated`. Tested with the real client over a real unix
   socket against the helper server with the mock backend. The Windows data pipe (`HelperPipeProvider`) compiles but has never run on Windows.
3. **Engine identity.** Done. The daemon builds `SystemConfig::identity` from its own account (`identity()` in `system.rs`); the helper pins it through
   `engine_uids` in `netd.json` (written by the installers).
4. **DNS over TCP.** Done. `DnsHandler::answer_tcp` exists in `cirquora-tunstack` and `SystemDns` implements it, so a TCP answer is no longer truncated to the UDP size.
5. **netd `set_protection` and `last_plan`.** Done. A runtime protection switch is remembered by the helper, so a later `reconcile` re-prepares with the
   current flag instead of failing with an order violation.
6. **Network-change signal.** Done as `Manager::system_network_changed()`, called by a platform watcher (the desktop shell) in addition to the periodic and wake
   triggers. `NetdClient` itself still exposes no such signal.

## 12. Honest limits

* Wake detection is a heuristic (wall clock vs monotonic clock); Windows' monotonic clock may count sleep, in which case only the periodic
  and network-change triggers apply. No real suspend/resume was performed.
* Only the mock helper was exercised. The controller's behaviour with real firewalls is exactly as good as the `Engine` guards and the
  backends; Linux/macOS/Windows verification is not claimed here.
* **Live run (once, ran):** `cargo run -p cirquora-system --features live --example live_system -- 8` with the real Arti engine, the mock
  helper and an in-memory TUN: 8/8 lanes in 9.5 s (first lane after 7.5 s), state `Connected`, protection `Armed`, an `HTTP/1.1 200 OK`
  from `example.com` fetched through stack -> flow handler (by name) -> lane -> Tor, mock helper shows no leak, disconnect leaves it
  clean. One short run on one network; no timing claim beyond that.
* After a lane-count swap the old pool is shut down in a detached task; a very large number of swaps in a row would queue those.
* The kill switch is as strong as the rules. The controller adds detection and repair (re-arm, re-block) but cannot protect against
  software that disables the firewall between two measurements; I1 then relies on the helper's own persistence and verification.
* `Timing::default()` values are design choices, not measured optima.

## 13. Privilege separation: engine, controller, user

Decision and alternatives: [design-notes.md](design-notes.md#whole-system-mode). Code: `cirquora-system::service`
(identities, `service.json`), `cirquora-system::gateway` (grants, `PolicyBackend`, control socket), `cirquora-daemon`
(`--system-service`, `cirquora-gateway`), `cirquora-ipc` (service endpoints). Everything in this section ran only against mocks, unix
sockets in temporary directories and a Debian container with stub binaries (see "Verification" below).

```
 interactive user (desktop app, CLI)                    uid = the user, in group `cirquora` / `_cirquora_ipc`
     |  IPC (system_* commands)             |  grant {protection_off | restore}   (before disconnect / protection off / restore)
     v                                      v
 ENGINE SERVICE  cirquora-daemon --system-service     CONTROLLER  cirquora-gateway     uid cirquora-ctl / _cirquora_gw
 uid cirquora-tor / _cirquora (the ONLY exempt id)    control socket: only `user_uids` (SO_PEERCRED), root
 Manager + SystemController + Arti/C Tor +            gateway socket: only `engine_uids`
 lanes + tunstack + DNS                                |  PolicyBackend: allow / allow-for-engine-plans / grant-only
     |  netd wire protocol (NetdClient)  ------------> |
     |  <------ TUN descriptor (SCM_RIGHTS) -----------+--> real helper  cirquora-netd (root) -- its ONLY peer is the controller
```

### 13.1 Who may do what

| Operation | engine (via gateway) | interactive user | helper peer |
|---|---|---|---|
| `status`, `verify`, `block`, `unblock`, `update_relay_allowlist`, `teardown`, `emergency_block`, `tun_handoff` | yes | no | n/a (the gateway forwards) |
| `arm_protection`, `prepare` | only with the engine's identity in the plan | no | n/a |
| `disarm`, `restore` | **only while a user grant is in force** | creates the grant on the control socket | n/a |
| talk to the helper directly | **no** (not a peer: `allowed_uids ∩ engine_uids = ∅`) | no | the controller only |
| create a grant | no (not in `user_uids`, cannot enter the control directory) | yes | no |

The engine keeps the whole lifecycle (it runs the unmodified `SystemController`), so a Tor outage still blocks within one tick: `block`
is always allowed. `unblock` only permits the TUN interface, into which the engine's own stack reads. Disconnect needs one extra step
that the shell/CLI perform: ask the gateway for a grant, then send the IPC command. A grant is valid for 60 s (default, 5..300) and
is not single-use; it is not persisted (a gateway restart forgets it: fail closed).

### 13.2 Identity derivation and the start-up check (no more data-dir owner)

* `own_identity()` = the effective uid of the process on unix (nothing else: a `gid` or `app_path` in the plan would be refused by the
  helper's pin check), the canonical executable path on Windows. It replaces the old "owner of the data directory".
* `ServiceContext::verify` (engine) refuses to start unless: `service.json` and `netd.json` are root-owned and not writable by others
  (directory chain included, `read_trusted`); `service.json` is valid and `netd.json` mirrors it; the helper's pin is non-empty;
  own uid is not 0, is in `engine_uids`, is not a controller or user uid; and the helper's own `IdentityPin::check` accepts it.
  The plan then carries exactly that identity, so "identity in the plan == pin" holds by construction; the gateway re-checks it on
  every `arm_protection`/`prepare` (`EnginePolicy`).
* The pin is read from `netd.json` because the helper's `hello`/`status` do not carry it. **Open item:** an additive
  `identity_pin` field in `hello` (or `status`) would let the engine and the gateway fail closed without trusting a file read; until
  then an unreadable or untrusted `netd.json` is "no pin" and the engine does not start.
* `verify_controller_identity` does the same for the gateway (uid in `controller_uids`, never root).

### 13.3 Sockets and who may connect

| Socket | Owner / mode | Admits | Client pins |
|---|---|---|---|
| engine IPC (`/run/cirquora/daemon.sock`; macOS `.../Application Support/Cirquora/engine/`) | engine account, group `cirquora` (`_cirquora_ipc`), dir 0750, socket 0660 | `user_uids` + root, by `SO_PEERCRED` | server uid in `engine_uids`, directory owned by it and not group/other writable |
| gateway (`/run/cirquora-gateway/gateway.sock`) | controller, group `cirquora-gw`, dir 0750 | `engine_uids` only (not root) | engine pins the controller uid and directory owner |
| control (`/run/cirquora-control/control.sock`) | controller, group `cirquora`, setgid dir 2750 | `user_uids` + root | client pins the controller uid |
| helper (`/run/cirquora-netd/netd.sock`) | root dir, socket owned by the first helper peer (the controller) | the controller (+ root) | controller pins uid 0 |

Group membership gates the filesystem path; the peer uid check is the real gate (`SO_PEERCRED` carries only the primary gid, hence the
uid lists). A user newly added to the group has to log in again; the installer says so.

### 13.4 Installation and layout

`scripts/system/install-linux.sh`, `install-macos.sh`, `windows/install.ps1` create the accounts and groups, write `netd.json`
(`allowed_uids` = controller, `engine_uids` = engine) and `service.json`, run `cirquora-svc-check config` (fails the install on a
violation, for example an old `netd.json` that lists the user as a peer: re-run with `--reset-config`), install the units/plists,
enable and start helper, gateway and engine in that order. Details and the container test: [system-mode-install.md](system-mode-install.md).

### 13.5 Verification and what is open

| Item | Status |
|---|---|
| identity derivation, refusal of user/controller/root/unpinned uid, empty pin, `netd.json` that lets the engine in or pins the user | RUN (`cirquora-system` unit tests, `cirquora-daemon/tests/system.rs::separation`, container `cirquora-svc-check`) |
| gateway policy: engine cannot `disarm`/`restore` without a grant (kill switch still armed on the mock after the refused disconnect), grant opens exactly its operation and expires, plans naming user/controller/root/other uid never reach the helper, non-engine peers refused | RUN (mock helper, duplex streams and real unix sockets) |
| TUN descriptor helper -> gateway -> engine over real unix sockets | RUN |
| embedded manager refuses whole-system with `requires_service`, proxy pool unaffected; daemon run by the user the same | RUN (daemon, Tauri shell and CLI tests, exit 15) |
| Linux: sysusers/tmpfiles/units verify clean, gateway runs as `cirquora-ctl`, engine as `cirquora-tor`, no capabilities, sandbox settings, directory modes, violating `netd.json` stops the gateway, `--reset-config` repairs | RUN in a systemd container (stub gateway/daemon/helper, REAL `cirquora-svc-check`), 47 checks |
| real `cirquora-gateway` and `cirquora-daemon` under those units; the units' sandbox with Arti/C Tor | NOT run |
| a packet-level leak test of the split configuration (only the engine account reaches the wire; the user and the controller do not) | NOT run (the Linux lab still runs the single-process layout; not yet done) |
| macOS (dscl accounts, `dseditgroup`, launchd jobs, BSD socket-group inheritance, pf `user _cirquora`) | `--dry-run`, `plutil -lint`, `shellcheck` only |
| Windows (virtual service accounts, SIDs, DACLs, WFP app id, stager, UAC) | PowerShell parser only; **runtime transport of the gateway and the engine IPC is not implemented**: `cirquora-gateway.exe` exits 2, `service` endpoints are refused, the installer registers both services demand-start |
| grants are time-based; same-user malware can still request one | by design, documented |
| statistics of system-mode lanes live in the service's database; the desktop's Statistics screen reads the user's own daemon | known limitation |
