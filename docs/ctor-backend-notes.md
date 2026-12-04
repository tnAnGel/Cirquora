# C Tor backend notes (`cirquora-engine-ctor`)

Capability section for the second `TorEngine` backend. Verified 2026-12-02 against Tor 0.4.9.17 (Homebrew, macOS) in one live run (`cargo test -p cirquora-engine-ctor --test live -- --ignored --nocapture`: bootstrap ~10 s, 52 exit countries, unrestricted probe, strict `DE` probe returned a DE exit, rotate, refresh, shutdown without leftover process) plus 94 offline tests against an in-process fake control/SOCKS port.

## Process model

ONE `tor` child per engine (never per endpoint). Generated torrc in `<data_dir>`: `DataDirectory`, `SocksPort 127.0.0.1:auto IsolateSOCKSAuth`, `ControlPort 127.0.0.1:auto` + `CookieAuthentication 1`, `ClientOnly 1`, `__LeaveStreamsUnattached 1`, `ControlPortWriteToFile`; no `ExitPolicy`, relay or onion-service options. Spawned without a shell (argument array, `--defaults-torrc <own empty file> -f <torrc>`), empty environment, null stdin, drained stdout/stderr, `kill_on_drop`, binary found via `CTorConfig::tor_bin` -> `CIRQUORA_TOR_BIN` -> `PATH` (absolute entries only; must be an executable, not world-writable regular file; Tor >= 0.4.7 checked via `--version`). Values written to the torrc are quoted and control characters are rejected (no directive injection).

Control: SAFECOOKIE (tor must prove it knows the cookie, so a foreign process on the control port is rejected), then `TAKEOWNERSHIP` (tor exits when our control connection closes, so no orphan even if we die). Bootstrap: `GETINFO status/bootstrap-phase` plus `STATUS_CLIENT` events -> `EngineState::Bootstrapping{percent<=99, note}`; `Ready` only at 100. Shutdown: `SIGNAL SHUTDOWN`, kill after `shutdown_grace`, always reaped. Crash or lost control connection -> `EngineState::Failed{reason incl. last tor log lines}`; a later `start()` reaps and relaunches (that is the restart hook for the health supervisor).

## Capability matrix (vs `arti-backend-notes.md`)

| Need | C Tor backend |
|---|---|
| Per-endpoint isolation | One SOCKS identity (username/password) per `IsolationKey` generation + policy; one controller-built circuit per identity; streams of different identities never share a circuit. |
| Exit country | Native multi-country allow and exclude lists (`ExitNodes {de},{nl}`, `ExcludeExitNodes {ru}`), per endpoint (see design below). |
| Strict | `StrictNodes 1` **and** post-build verification of the real exit country; violations are closed, never used. |
| Non-strict | `StrictNodes 0`: Tor's own best effort, may use another exit. Not verified, not reported as satisfied. |
| `rotate_isolation(key)` | Generation bump -> new identity -> new circuit for that key only; old circuit `CLOSECIRCUIT IfUnused`; running streams continue. |
| `refresh_circuits` | `SIGNAL NEWNYM` + drop of all cached circuits. Tor rate-limits NEWNYM (about 10 s) on its side. |
| `available_countries` | Exits from `GETINFO ns/all` (Exit, Running, Valid, not BadExit, policy not reject-all, IPv4) mapped with `GETINFO ip-to-country/<ip>`; cached 5 min. |
| `probe_exit` | Plain-HTTP GET through the endpoint's own circuit; country from Tor's GeoIP for the *measured* IP, `None` if unknown. |
| DNS | Domains sent as SOCKS5 ATYP 3 (socks5h); exit resolves. Loopback/private IP targets are refused up front. |
| Bridges / PT / onion services | Possible in C Tor, **not wired** in this crate. |

## Design decision: per-endpoint exit selection

`ExitNodes`/`StrictNodes` are global; SocksPort has no per-port exit option (no `ExitNodes` among the port flags); the removed `.exit` notation is gone. Rejected: global `SETCONF` per stream (racy across endpoints), one tor per policy (spec forbids). Chosen: `__LeaveStreamsUnattached 1` and an in-process attacher (`attach.rs`):

1. `STREAM NEW` events carry `SOCKS_USERNAME`; it maps to (isolation seed, `GeoPolicy`). Unknown usernames (any other local process using our SocksPort) are closed.
2. Per identity one circuit: under a build lock, `SETCONF ExitNodes/ExcludeExitNodes/StrictNodes` then `EXTENDCIRCUIT 0` (Tor still picks the full path; the exit is fixed at launch, so the lock is held for two round trips only), wait for `CIRC BUILT`.
3. Real exit country: `circuit-status` path -> `ns/id/<fp>` -> `ip-to-country`. Strict + unknown country with an allow-list = fail closed.
4. `ATTACHSTREAM`. Circuits are reused per identity up to `circuit_max_age` and rebuilt on CLOSED/FAILED.

Failure of the build/verify steps is remembered per identity and returned from `connect` as `no_exit_for_policy` / `timeout` / `engine` instead of a bare SOCKS error.

## Honest limits

* Relies on Tor behaviour verified only on 0.4.9.17: `SOCKS_USERNAME` in STREAM events, `EXTENDCIRCUIT 0` honouring the current `ExitNodes`. Older Tor (< 0.4.7) is refused; other versions are untested. Strict policies are protected by verification either way.
* `__LeaveStreamsUnattached` is a hidden option; Tor's built-in stream/circuit matching and its predictive circuits are bypassed for our streams. Path selection itself is still Tor's.
* Circuit build for a new identity costs extra control round trips and is serialised per engine (global build lock). Many endpoints with distinct identities start slower than with Tor's own attach logic.
* Unverified non-strict policies; v6-only exits are not counted in `available_countries`; exit country is GeoIP-derived, not relay-declared.
* The SocksPort is reachable by any local process, but only registered identities get a tunnel. Credentials travel in clear over loopback.
* `SIGNAL NEWNYM` is rate-limited by Tor; our cache reset happens regardless.
* Not tested: Windows (unix-only checks for file modes are `cfg(unix)`), real crash/OOM behaviour of Tor, long-running (hours) stability, bridges.

## Wiring outside this crate (done)

* `cirquora-daemon` depends on `cirquora-engine-ctor` behind the cargo feature `ctor` (default on). `make_engine` builds `CTorEngine::new(CTorConfig::new(<data_dir>/ctor))` for `EngineKind::CTor`; the daemon accepts `--engine ctor` and `--tor-bin <path>`; the binary is otherwise found via `CIRQUORA_TOR_BIN`, then `PATH`. The path is deliberately not a persisted setting (a stored executable path settable over IPC would be a code-execution primitive).
* A missing `tor` binary does not stop the daemon: the engine is created and `start()` fails with the clear "tor binary not found" error, shown as the engine's `Failed` state.
* The manager treats `EngineState::Failed` (or an unexpected `Stopped`) while endpoints are bound as "call `start()` again" with exponential backoff (2 s doubling to 60 s, single flight, stops on user stop or shutdown); the per-endpoint recovery path also restarts the engine.
* UI: Settings -> Tor Engine offers `Tor (C)` with the capability notes of this document; Tauri `set_settings` rejects engines that are not compiled in; `CIRQUORA_ENGINE=ctor` selects it for the desktop app.
* Verified live (2026-12-02, Tor 0.4.9.17, macOS): daemon `--engine ctor`, 3 endpoints with `unique_exit`, `curl --socks5-hostname` through each returned `{"IsTor":true}` with three different exit IPs (DE, NL, RO). The automatic restart after killing the tor child was NOT live-tested (the kill was blocked); it is covered by the Mock-engine integration test `engine_failed_state_triggers_restart_with_backoff`. The `live` test of this crate stays `#[ignore]`d.
