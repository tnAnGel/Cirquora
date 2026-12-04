# Architecture

Status: pre-alpha. The proxy pool is verified on macOS (and headless in Linux containers); whole-system mode is experimental and verified only in a Linux container lab ([system-mode.md](system-mode.md#status-what-is-verified-and-what-is-not)). Implemented and tested: core, engine abstraction, Arti backend (live-verified), C Tor backend (live-verified once with Tor 0.4.9.17), proxy listeners, health and metrics, SQLite storage, the manager and daemon, IPC (Unix socket; Windows pipe untested), the CLI, the unique-exit pool with rotation, the optional HTTP API (cargo feature `http-api`, partial), the OS-keychain secret resolver, and the desktop UI and Tauri shell (including a signed updater that is inactive until signing keys are configured), usage statistics, and whole-system mode (lanes, TUN with a userspace TCP stack, DNS through Tor, the privileged helper and the kill switch). See [roadmap.md](roadmap.md), the backend notes ([Arti](arti-backend-notes.md), [C Tor](ctor-backend-notes.md)) and the [design notes](design-notes.md).

## Contents

- [Components](#components)
- [Terminology](#terminology)
- [Data flow](#data-flow)
- [Whole-system mode](#whole-system-mode)
- [Statistics](#statistics)
- [Health state machine](#health-state-machine)
- [Process models](#process-models)
- [Threat model and security boundaries](#threat-model-and-security-boundaries)

## Components

<p align="center">
  <img src="assets/components.svg" alt="Cirquora components: clients reach the daemon over IPC or the desktop app embeds the Manager; the Manager controls proxy listeners, health monitor and metrics, with SQLite storage, a local GeoIP database and cirquora-core; listeners call the TorEngine trait (Arti, C Tor, or a test-only mock) into the Tor network" width="100%">
</p>

Crate boundaries and merges (e.g. pool inside the manager, geo data from the engine) are in [design-notes.md](design-notes.md#workspace-layout).

### Crates

| Crate | Role |
|---|---|
| `cirquora-core` | Domain models, settings, validation, error codes, health and engine state enums |
| `cirquora-engine` | The `TorEngine` trait, isolation and geo-policy stream options, mock engine (development only) |
| `cirquora-engine-arti` | Arti backend |
| `cirquora-engine-ctor` | C Tor backend (one `tor` child process, control-port attacher) |
| `cirquora-proxy` | SOCKS5 and HTTP CONNECT listeners, relay, connection limits |
| `cirquora-health` | Per-endpoint health state machine and supervisor |
| `cirquora-metrics` | Aggregated metrics and bounded-rate status batches |
| `cirquora-storage` | SQLite storage, migrations, profile import and export |
| `cirquora-geo` | Local GeoIP: hot-swappable GeoLite2 reader (`maxminddb`), validating atomic updater, self-running update service ([design-notes.md](design-notes.md#geoip-database)) |
| `cirquora-ipc` | Versioned newline-delimited JSON protocol, Unix socket / named pipe transport, client and server |
| `cirquora-lanes` | Whole-system mode: the pool of 8 to 22 lanes (persistent Tor identities with probes, replacement with backoff, duplicate-exit flags) and the dispatcher (sticky or round robin) |
| `cirquora-tunstack` | Whole-system mode: userspace TCP/IP stack over a TUN device; each TCP flow goes to a flow handler (lane plus engine), DNS on port 53 to a DNS handler, everything else is policy (UDP and IPv6 blocked) |
| `cirquora-dns` | Whole-system mode: answers raw DNS messages by resolving through the Tor engine (`TorEngine::resolve`), never the system resolver; over UDP and TCP |
| `cirquora-netd` | The privileged helper `cirquora-netd`, the standalone `cirquora-restore`, the order-enforcing plan engine, the wire protocol, the client, and the Linux (nftables, policy routing), macOS (pf, utun) and Windows (WFP, Wintun) backends |
| `cirquora-system` | The whole-system orchestrator (`SystemController`): state machine, connect order, Tor-down handling, relay allow-list loop, drift repair, statistics hook |
| `cirquora-stats` | Batched, privacy-preserving statistics recording (hourly and daily aggregates) and bounded report queries |
| `cirquora-daemon` | The manager library and the headless `cirquora-daemon` binary; optional loopback HTTP API (feature `http-api`: bearer token, `Host` check, [api.md](api.md)); engine factory (`arti`, `ctor`, `mock` by feature); keychain / environment secret resolver; unique-exit and rotation logic; GeoIP service wiring; hosting of the system controller and the statistics recorder |
| `cirquora-cli` | The `cirquora` command |
| `apps/desktop` | Tauri 2 shell (`src-tauri`: embedded or background-daemon backend, tray, close-to-tray, keychain writer, signed updater (inactive until keys exist), helper installer commands, tray) and React UI (`ui`: nine screens and an SVG chart library) |

### GeoIP database

The manager owns a `GeoDb` (lock-free, hot-swappable) and a `GeoService`. The engine handed to every consumer is wrapped so that each probed exit is enriched locally with country (only when the engine reported none), city and ASN. The service downloads and updates the GeoLite2 files through the Tor client (isolation key `sys:geoip`) or, as an explicit opt-in, directly; see [design-notes.md](design-notes.md#geoip-database) for the version check, validation, atomic replace and the license notes.

## Terminology

These terms are not interchangeable in code, UI or documentation.

| Term | Meaning in Cirquora | Owned by |
|---|---|---|
| **Proxy endpoint** | A local listener (`ProxyConfig`: IP, port, protocol) that accepts SOCKS5 or HTTP CONNECT clients. A "logical endpoint". | `cirquora-proxy` / manager |
| **Tor client** | One engine instance (`TorEngine`): bootstraps, keeps directory/guard state, builds circuits. Shared by all endpoints. | engine backend |
| **Circuit** | A path through Tor relays built by the client. Internal to the engine; not exposed per endpoint. | engine backend |
| **Stream** | One proxied TCP connection carried over a circuit. Opened via `TorEngine::connect`. | engine backend |
| **Isolation key** | Per-endpoint value; streams with different keys must not share a circuit. | manager / engine |
| **Exit relay** | The last relay of a circuit, which connects to the destination. | Tor network |
| **Exit IP** | The address the destination sees. An observation from `probe_exit`; Tor never promises it unique or stable. Cirquora enforces uniqueness inside the pool best-effort (see below), it does not assume it. | `ExitInfo` |

1000 logical endpoints are not 1000 independent circuits or 1000 unique IPs.

### Unique exits and rotation (best effort)

Tor picks exits bandwidth-weighted and does not avoid giving two isolation keys the same exit, so collisions grow with pool size (birthday effect) and with a restrictive geo policy. The manager therefore keeps a bounded registry `exit IP -> endpoints` of *serving* endpoints, filled only from measured probes (the probe uses the same isolation key as the endpoint's traffic). When an endpoint with `unique_exit` becomes ready, changes exit, or is the newer of two endpoints sharing an exit, the manager calls `TorEngine::rotate_isolation(key)` (a new isolation token for that endpoint only; other endpoints keep their circuits), probes again, and repeats up to 8 times with a small jittered delay under a global concurrency bound (4). If it cannot converge, the endpoint is held `Degraded` with a clear `last_error`; `exit_unique` in `ProxyStatus` is always the measured state. Sticky endpoints never yield and are never rotated automatically; a timer rotates endpoints with `rotation.interval_secs` (minimum 30 s).

## Data flow

<p align="center">
  <img src="assets/data-flow.svg" alt="Data flow in seven steps: application, proxy listener, TorEngine connect, Tor circuit and stream with bytes copied both ways, then health, metrics and storage updates; no direct fallback" width="100%">
</p>

1. An application connects to `127.0.0.1:<port>` and speaks SOCKS5 or HTTP CONNECT.
2. The proxy listener checks limits (per-endpoint and global connection caps), then parses the request. Domain names stay unresolved.
3. It calls `engine.connect(target, StreamOptions { isolation, geo })`. The engine selects or builds a circuit consistent with the isolation key and geo policy, or fails.
4. On success, bytes are copied bidirectionally; byte and connection counters feed the metrics aggregator. On failure the client gets a protocol-appropriate error. There is no direct connection fallback.
5. Passive error counts and low-rate active probes (`probe_exit`) feed the health state machine, which updates the endpoint state.
6. The metrics aggregator publishes bounded-rate snapshots; the UI/CLI/API receive aggregates and state changes only, never per-connection events.
7. Storage receives config changes, bounded activity-log entries and aggregated stats.

## Whole-system mode

A second front end to the same `TorEngine`. Instead of a local listener per endpoint, the operating system's traffic enters a TUN device; the stack in `cirquora-tunstack` terminates each TCP flow and hands it to a lane; DNS is answered through Tor by `cirquora-dns`; UDP and IPv6 are blocked. The daemon runs without administrator rights: the only privileged process is the helper `cirquora-netd`, which installs the kill switch first, then the TUN device, routes and resolver, and hands the TUN descriptor to the daemon over a local socket. The order "block first, then tunnel" is enforced by the helper's plan engine, not by convention.

<p align="center">
  <img src="assets/system-mode-path.svg" alt="Whole-system mode path: applications, TUN device, userspace TCP stack, lanes, shared TorEngine, Tor network; the privileged helper cirquora-netd creates the TUN device and the firewall kill switch; cirquora-restore removes everything without the daemon" width="100%">
</p>

Details: [system-mode-architecture.md](system-mode-architecture.md) (state machine, connect order, relay allow-list loop, drift repair, invariants), [system-mode-sequence.svg](assets/system-mode-sequence.svg) and [system-mode-states.svg](assets/system-mode-states.svg), the decision [design-notes.md](design-notes.md#whole-system-mode) and the leak catalogue [system-mode-threat-model.md](system-mode-threat-model.md). The proxy pool and whole-system mode can be selected on **Home**; they are separate modes (`system.mode`) over one engine. Verification: Linux container lab only; macOS and Windows backends have never run on a real system.

## Statistics

The daemon owns one recorder (`Manager::stats_recorder()`); sources are endpoint ids and, in whole-system mode, `lane:N`. Events (exit seen, identity change, probe result, traffic counters) are batched into hourly and daily aggregates in SQLite without touching the traffic path, with a retention period and hard row caps. Destinations and client addresses have no column and no API. Reports are bounded queries (`stats_report`, `stats_overview`, `stats_exit_ips`) used by the Statistics screen, `cirquora stats` and two read-only HTTP routes. See [statistics.md](statistics.md).

## Health state machine

Nine states (`HealthState` in `cirquora-core`). The implementation lives in `cirquora-health` (`machine.rs`); the diagram shows the transitions implemented there, not an earlier design sketch: `Recovering` returns to `Starting` on the recovery timer (or to `Failed` when attempts are exhausted), `Failed` leaves through a manual `start` or, when the endpoint's auto-recover is on and the user still wants it running (the supervisor tracks this desired state separately from the observed state), through the `AutoRecover` input fired by a 30-60 s jittered long-tail timer (it keeps the breaker, so a still-broken endpoint falls straight back to `Failed`; a user `stop` clears the desired state and the timer), an engine failure moves endpoints to `Recovering`, a fatal error to `Failed`, and `stop` is accepted from every running state.

<p align="center">
  <img src="assets/health-states.svg" alt="Endpoint health state machine with nine states: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping, and the transitions between them" width="100%">
</p>

Properties: bounded retries, exponential backoff with jitter, a circuit breaker that prevents restart loops, a cap on concurrent probes, and isolation (one failing endpoint must not affect others). `is_serving()` covers Ready, Healthy and Degraded; `is_problem()` covers Degraded, Recovering and Failed.

Note: engine state (`EngineState`: stopped, bootstrapping, ready, failed, stopping) is separate from per-endpoint `HealthState`.

## Process models

| Mode | Where the manager runs | When the GUI closes |
|---|---|---|
| Desktop | Embedded in the Tauri process | Endpoints stop |
| Background | `cirquora-daemon` | Endpoints keep running |
| Headless / CLI | `cirquora-daemon`, controlled by the CLI | n/a |

Control channel: Unix domain socket (verified on macOS) or Windows named pipe (implemented, never run on Windows) with owner-only permissions, newline-delimited JSON requests/responses ([design-notes.md](design-notes.md#ipc-and-daemon-model)). The `shutdown` command stops the daemon gracefully (`cirquora daemon stop`, and the desktop's "Stop background service").

Listener passwords live in the OS keychain (service `dev.cirquora.app`, account = the endpoint's `secret_ref`). The desktop shell writes them; the embedded manager and `cirquora-daemon` read them (daemon: keychain, then `CIRQUORA_SECRET_<REF>` environment variables). The run mode setting takes effect at the next app start; it is not switched live.

## Threat model and security boundaries

Assets: the user's real IP (from destinations), endpoint configs, listener credentials, local control channel.

| Threat | Mitigation | Residual risk |
|---|---|---|
| Other machines reach a local endpoint | Loopback bind by default; external bind needs opt-in, auth and warning | Misconfigured firewall when opted in |
| Other local users control the daemon | Owner-only socket/pipe | Same-account malware is out of scope |
| Malicious web page talks to the local proxy or API | API off by default, loopback, token auth; proxy requires explicit protocol handshake; no CORS allowance | Browser-based attacks on loopback services are a known class; see [security.md](security.md) |
| Malformed config/IPC input (injection, path traversal) | Typed validation at every boundary | Bugs; covered by security regression tests (planned) |
| Secret leakage | Keychain, redacted logs, no secrets in exports | Keychain availability varies by platform |
| Silent direct connection | `TorEngine::connect` contract: fail closed | Applications that bypass the proxy are not managed by Cirquora |
| Resource exhaustion | Limits on endpoints, connections, parallel starts/probes; bounded queues | Real capacity unmeasured |
| Vulnerable dependencies | cargo-deny, cargo-audit, npm audit in CI | Zero-days |

Out of scope in proxy-pool mode (see [design-notes.md](design-notes.md#security-boundaries); whole-system mode partly supersedes items 1, 2 and 7 for itself, see [design-notes.md](design-notes.md#whole-system-mode) and its [threat model](system-mode-threat-model.md)): system-wide leak protection, apps that ignore the proxy, application fingerprinting, UDP, guaranteed unique exits (uniqueness is enforced best-effort only), protection from exit-relay observation of unencrypted traffic.
