# Design notes

Short notes on the main design choices and the reasons behind them. Details live in [architecture.md](architecture.md), [security.md](security.md) and the system-mode documents.

## Workspace layout

One Cargo workspace (`crates/*`) holds the Rust code; `apps/desktop` (Tauri shell plus React UI) is built separately with Tauri and npm. Crates exist only where there is a real dependency or deployment boundary. `cirquora-core` holds domain types, config and validation, has no I/O and no async runtime, and depends on no other workspace crate. Nothing under `crates/` depends on Tauri or UI code. Only `cirquora-engine-*` crates depend on Tor implementations, and the desktop app and CLI talk to the manager library, never to engines directly.

Endpoint pooling is not a crate of its own: it is orchestration over proxy, engine and health, so it lives in the manager inside the daemon library. IPC and the HTTP API stay small and can be folded into the daemon library if that turns out simpler.

## One engine trait, shared by all endpoints

`cirquora-engine` defines the `TorEngine` trait (`start`, `stop`, `state`, `connect`, `resolve`, `refresh_circuits`, `available_countries`, `probe_exit`). Nothing outside the `cirquora-engine-*` crates knows which backend runs.

One engine instance, a single Tor client, serves every proxy endpoint. Each endpoint carries an isolation key that is passed with every `connect()`, and a backend must not let streams with different keys share a circuit. Running one Tor client per endpoint would multiply bootstrap time, memory and directory traffic for no benefit.

`connect()` fails closed. There is no direct-connection fallback and a strict geo policy is never relaxed; if it cannot be met the call returns `no_exit_for_policy`. Host names are passed to the engine unresolved so that DNS happens at the exit. Exit country and IP are what `probe_exit` measured, not guarantees. A `MockEngine` ships with the contract crate so the proxy, health, manager and UI can be tested without the public Tor network.

## Arti first, C Tor behind the same trait

`cirquora-engine-arti` is the primary backend: it is Rust, runs in-process and needs no external binary to bundle and supervise. `cirquora-engine-ctor` drives a C Tor process through its control port and implements the same trait.

What Arti gives us today (see [arti-backend-notes.md](arti-backend-notes.md)): per-stream isolation, native exit selection for a single country, DNS at the exit and bootstrap with progress events. What it lacks or has disabled here: multi-country allow lists and exclusion lists (emulated by picking one country, so an endpoint stays in one country), a NEWNYM equivalent (emulated by dropping isolation tokens, existing streams continue), and bridges, pluggable transports and onion services (not enabled). Arti is 0.x with frequent breaking releases, so it is pinned exactly. A capability is shown in the UI, CLI or docs only when the active backend supports it.

## IPC and daemon model

The core is a manager library that owns the engine, the endpoint set, health, metrics and storage. In desktop mode the Tauri shell embeds it and closing the app stops everything. In background mode `cirquora-daemon` hosts the manager and both the desktop shell and the CLI are clients of the daemon.

Local IPC is a Unix domain socket (Linux, macOS) or a named pipe (Windows), restricted to the current user; no TCP port is used for control. The protocol is newline-delimited JSON-RPC 2.0 validated against typed schemas, with error codes taken from `CirquoraError::code()`. Event subscriptions use notifications over bounded queues, so a slow subscriber is coalesced or dropped and never blocks the core. The UI gets aggregated snapshots at a bounded rate, never per-connection events. The optional HTTP API ([api.md](api.md)) is a separate, opt-in, loopback-only adapter over the same manager API. A second start finding a live daemon attaches to it instead of starting another engine.

## Storage

SQLite through SQLx in WAL mode, written only by the manager. It holds endpoint and group configuration, geo profiles, settings, a size-capped activity log and aggregated statistics. It does not hold per-connection events, destination host names, traffic content or secrets; secrets go to the OS keychain and the database keeps only references. Migrations are forward-only, run in a transaction at startup, and a backup is taken before any that alter existing tables. If an integrity check fails the database is moved aside and the user is told rather than silently recreated. Paths follow platform conventions and user-supplied paths are checked against traversal.

## License

Cirquora is MIT-licensed. A permissive license keeps embedding and distribution simple (including direct DMG and installer downloads), and all direct dependencies are permissive or weak-copyleft compatible. `deny.toml` encodes the allowed dependency licenses and `cargo deny check licenses` enforces them in CI. GeoLite data is downloaded at runtime under MaxMind's terms and is not redistributed in the repository.

## UI stack and design tokens

Tauri 2, React with TypeScript, Vite and Tailwind, with TanStack Table, Virtual and Query for tables and data, Zustand for local state, and `en` and `ru` UI strings. Visual values (colors, spacing, radii, type, shadows, motion) are defined once as tokens in `src/theme/tokens.css`; components do not use raw colors or one-off sizes, and light and dark themes are token sets. The look is deliberately plain: graphite neutrals, one accent, status colors only where they carry state, no glow or decorative gradients. Accessibility baseline: every action reachable by keyboard, visible focus, no information by color alone, reduced motion respected. CI runs lint, typecheck, tests and a production build for the UI.

## Security boundaries

Endpoints bind to loopback by default; binding elsewhere needs an explicit opt-in plus authentication and shows a warning. Connections fail closed, names are resolved at the exit, secrets use the OS keychain, logs are redacted, and there is no telemetry.

Proxy-pool mode does not: protect applications that do not use the proxy, stop DNS or UDP leaks from applications that resolve names themselves (SOCKS4, WebRTC, QUIC), add anonymity beyond what Tor provides for the traffic it carries, guarantee a unique exit or an available exit country, defend against a compromised host or another process under the same account, proxy UDP, or hide unencrypted traffic from exit relays. Whole-system mode covers some of these for itself; see [system-mode-threat-model.md](system-mode-threat-model.md). The full list is in [security.md](security.md).

Defaults are conservative and health probing is low-rate against controlled targets. Cirquora is not designed for evading third-party restrictions or mass abuse.

## GeoIP database

Exit IPs are mapped to country, ASN and optionally city locally, using MaxMind GeoLite2 files mirrored in the `download` branch of `P3TERX/GeoLite.mmdb` (Country 3.4 MB and ASN 9.1 MB by default; City 50 MB is an opt-in switch). jsDelivr serves as a fallback mirror for Country and ASN (it refuses files over 50 MB, so not City). Versions are tracked with the `ETag` from `raw.githubusercontent.com`: a conditional GET checks and downloads in one request, and avoids the GitHub API's 60 requests per hour per IP limit, which Tor exit sharing would exhaust.

`cirquora-geo` holds a hot-swappable reader (`ArcSwap`, lock-free lookups) and a validating updater: size caps and timeouts per edition, identity encoding only, atomic replace, and no change to the installed file on any failure. Files are read into memory rather than memory-mapped, so replacing a file under a running process is safe. The updater runs through Tor by default under its own isolation key, checks daily with jitter, and backs off on failure. Settings, IPC commands, CLI (`cirquora geoip`) and the HTTP endpoint (`GET /v1/geoip`) are listed in [configuration.md](configuration.md), [cli.md](cli.md) and [api.md](api.md). The engine's own measurement of an exit always wins over the database.

## Whole-system mode

We chose to implement whole-system mode with our own TUN device and a userspace TCP/IP stack (`cirquora-tunstack`) instead of system proxy settings, C Tor `TransPort`/`DNSPort`, per-OS VPN APIs or a gateway VM. Each TCP flow is terminated locally and opened as an engine stream, and DNS is answered through the engine (`cirquora-dns`). Other UDP, ICMP and by default IPv6 are dropped and counted.

- **Lanes** (`cirquora-lanes`): 8 to 22 permanent Tor identities (default 12), each with its own isolation key, circuits and measured exit. A dispatcher assigns each new flow to a live lane. Lanes separate identities and add availability; they do not defend against traffic correlation, and exit uniqueness is best effort.
- **Privileged helper** (`cirquora-netd`): the only component that changes network configuration (nftables and routes on Linux, pf and launchd on macOS, WFP and Wintun on Windows). The app and daemon run unprivileged. Its IPC is a closed schema with OS-authenticated peers and no shell strings.
- **Kill switch** ("IP exposure protection", on by default): deny-by-default kernel firewall rules permitting only loopback, the TUN interface, the engine process's traffic to Tor, and optionally private LAN ranges. Rules persist across crashes and reboots until disconnect or `cirquora system restore`. Order is block first, then TUN and routes; the reverse on disconnect. State is measured by reading rules back.
- **Orchestrator** (`cirquora-system`): one state machine decides when the network is blocked.
- **Engine privilege separation**: the exemption belongs to a dedicated account that runs only the engine (the engine gateway), not to the interactive user, so a browser or shell is not exempt.

The rejected options: system proxy settings protect only cooperating apps and leave a dead proxy after a crash; `TransPort` ties the feature to C Tor and does not work well on Windows; Apple's Network Extension needs an entitlement the project does not have; per-app routing does not cover the whole machine; a gateway VM is stronger but is not a one-button, cross-platform experience (documented as the option for people who need it).

The design is in [system-mode-architecture.md](system-mode-architecture.md) and the threat model in [system-mode-threat-model.md](system-mode-threat-model.md). Only the Linux container lab has been used to verify it end to end; macOS and Windows are unverified.
