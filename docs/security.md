# Security model

What Cirquora protects, what it does not, how the local interfaces are secured, and the hardening requirements with their review status. Reporting a vulnerability: [SECURITY.md](../SECURITY.md). Design reasoning and non-goals: [design-notes.md](design-notes.md#security-boundaries). The leak catalogue for whole-system mode is [system-mode-threat-model.md](system-mode-threat-model.md).

## Contents

- [What it is, and what it is not](#what-it-is-and-what-it-is-not)
- [Assets and trust boundaries](#assets-and-trust-boundaries)
- [Whole-system mode](#whole-system-mode)
- [Network exposure](#network-exposure)
- [Local control: IPC and HTTP API](#local-control-ipc-and-http-api)
- [Secrets and privacy](#secrets-and-privacy)
- [The desktop shell](#the-desktop-shell)
- [Exit probes and what they can and cannot prove](#exit-probes-and-what-they-can-and-cannot-prove)
- [Known gaps](#known-gaps)
- [Hardening requirements and status](#hardening-requirements-and-status)

## What it is, and what it is not

Cirquora runs **local proxy endpoints** that send traffic through Tor, and, as an experimental second mode, can route the whole computer through Tor ([below](#whole-system-mode)). In proxy-pool mode it protects the traffic of programs you configure to use an endpoint, in the way Tor does: the destination sees an exit relay's IP instead of yours, and your ISP sees Tor traffic instead of the destination.

It is **not**:

- (in proxy-pool mode) a VPN or system-wide tunnel; there is no kill switch and no leak protection for programs that do not use an endpoint or that ignore their proxy setting. Whole-system mode adds both, with the limits below;
- Tor Browser: no browser fingerprint resistance, no first-party isolation;
- protection against the exit relay reading or altering unencrypted traffic (use HTTPS/TLS end to end);
- a way to hide that you use Tor from your network (no bridges or pluggable transports);
- a guarantee of unique or stable exit IPs (best effort, see [README](../README.md#how-uniqueness-works-and-its-limits));
- a defence against malware running as your own user, or against a compromised machine.

## Assets and trust boundaries

Assets: your real IP (from destinations), endpoint configuration, listener credentials, the local control channel. Trust boundaries: other machines on the network; other local users; web pages in your browser that can reach loopback; the Tor network itself; the imported or shared files you load. The threat table with mitigations and residual risks is in [architecture.md](architecture.md#threat-model-and-security-boundaries).

## Whole-system mode

Design and trade-offs: [design-notes.md](design-notes.md#whole-system-mode). Leak catalogue, invariants and honest limits: [system-mode-threat-model.md](system-mode-threat-model.md). User view: [system-mode.md](system-mode.md). **Status: experimental.** The Linux backend passed a packet-capture leak lab in Docker containers; the macOS and Windows backends have **never been run on a real system**. It has not had an independent security review.

- **Privilege separation.** The daemon and app run unprivileged. The only privileged process is the helper `cirquora-netd` (root on Linux, a LaunchDaemon on macOS, a service on Windows). It listens on an owner-only local socket (named pipe on Windows), checks the peer, validates every plan field strictly, rate-limits requests (emergency operations are exempt), audits what it does, and runs with a reduced capability set under systemd. Helper installation from the desktop app takes no arguments, verifies the SHA-256 of every bundled file against a hash baked into the signed executable, and elevates through `pkexec`, `osascript` or UAC with argument arrays ([system-mode-desktop.md](system-mode-desktop.md)).
- **Order invariant.** Blocking rules first, then the TUN device and routes, then traffic; disconnect is the reverse. The plan engine refuses a plan that violates the order. State is measured from the real rules (never assumed) and a connect that cannot verify the kill switch fails.
- **Kill switch persistence.** Rules live in the kernel and survive a crash of the app, daemon or helper; the helper re-arms the persisted plan at boot and, if it cannot, installs an emergency default-deny (fail closed). The persisted state carries a format version and a monotonic epoch, so a rolled-back or newer-format state is refused.
- **Engine identity.** The firewall permits the engine's connections to relays by process identity (and by a relay list when no identity exists). A process running as the engine's account can bypass the protection; so can a local administrator.
- **Relay list.** Arti announces every relay before dialing it (exact). C Tor cannot, so a protected connect with it is refused unless the user accepts a weaker permit for that one connect ([relay-allowlist.md](relay-allowlist.md)).
- **No direct egress.** With the protection on, settings that would send the daemon's own traffic around Tor (the GeoIP update set to `direct`) make `connect` fail.
- **Network recovery.** `cirquora system restore` and `cirquora-restore` remove every rule, route, TUN device and DNS override and work without the daemon.
- **What it does not give.** No browser fingerprint resistance; UDP and IPv6 blocked; exit relays see unencrypted traffic; no defence against traffic correlation; other devices, bridged virtual machines and a second VPN are not covered; Tor use is visible to your provider.

## Network exposure

- Endpoints bind to **loopback** by default. Binding elsewhere needs `allow_external: true` **and** authentication (username and password), enforced at validation and again at bind time. The UI asks for an explicit acknowledgement. Credentials cross the LAN in clear (SOCKS5 password and HTTP Basic are not encrypted), so use external access only on networks you trust and add a firewall rule.
- Loopback endpoints are **not authenticated** by default: any local user or process on the machine can use them and spend your Tor circuits. On shared machines enable authentication on the endpoint or do not run Cirquora there.
- Ports below 1024 are rejected.
- **Fail closed:** if the engine is not Ready, or a strict geo policy cannot be satisfied, connections fail. There is no direct-connection fallback in the proxy or daemon code.
- **No local DNS:** hostnames are passed to Tor and resolved at the exit relay. Clients must send hostnames (`socks5h`), see [using with other software](using-with-other-software.md).
- Connection, endpoint and rate limits are enforced with bounded queues ([configuration](configuration.md#resource-limits)). The SOCKS5 server accepts CONNECT only; the HTTP server accepts CONNECT only and rejects request-smuggling constructs.

## Local control: IPC and HTTP API

- **IPC** between daemon, CLI and app: a Unix domain socket in a directory owned by you with mode 0700, the socket mode 0600, a peer-uid check on accept; on Windows a named pipe (default ACL, **not hardened**, see [known gaps](#known-gaps)). Messages are newline-delimited JSON, size-limited, deserialized into typed commands and validated with the same validators as every other entry point. Authorization is the socket's OS permission: anyone who can open it can control the daemon, including `shutdown`.
- **HTTP API** (optional, [api.md](api.md)): off by default and not in default builds; loopback only; bearer token with constant-time comparison; `Host` header allow-list against DNS rebinding; no CORS headers; JSON bodies capped and unknown fields rejected. The token is a file in the data directory (0600 on Unix) or an environment variable; while the API is on, any local program holding the token controls your endpoints.

## Secrets and privacy

- Listener passwords live in the OS keychain (service `dev.cirquora.app`) or, for headless daemons, in `CIRQUORA_SECRET_<REF>` environment variables ([configuration](configuration.md#secrets)). They never appear in the database, exports, logs, diagnostics or IPC payloads; a missing secret makes the endpoint fail to start rather than start unauthenticated.
- Logs and the activity feed record Cirquora events only. Destinations and traffic content are never logged; known secret patterns are redacted in logs and diagnostics.
- **No telemetry**, no analytics. The only network activity is Tor traffic, the exit probe, the GeoIP database download (through Tor by default) and, in the desktop app, the update check, which is **inert until a signing key is configured** (no request is made; [updater.md](updater.md)). Statistics stay in the local database and never contain destinations or client addresses ([statistics.md](statistics.md)). This is a design statement backed by code review; a packet capture against a release candidate has not been done.
- Imported profiles cannot change security-relevant settings (engine, API, limits, run mode, DNS flag, telemetry); the importer reports what it ignored and warns about endpoints that bind externally or auto-start. Treat profiles from others as untrusted anyway.

## The desktop shell

Tauri 2 with a locked-down capability set (no shell, filesystem, HTTP, dialog or opener permission for the webview), a strict CSP ([csp.md](csp.md): `default-src 'none'`, scripts only from the app, connections only to Tauri IPC), no remote content, typed command arguments validated in Rust. Every app command has its own `allow-<command>` permission, and a test keeps the permission list, the capability file and the command handler in step. The updater plugin is compiled in but inactive until a real public key is configured. The UI is plain React without raw HTML injection. Known weaker points: the CSP allows one hashed inline style, the privileged helper installer relies on the operating system's elevation prompt (macOS SMAppService and signed packaging are not implemented), and whole-system commands in the webview are only as safe as the webview itself (an XSS would equal control of the app, and with the helper installed, of the protection switch; none was found).

## Exit probes and what they can and cannot prove

To learn each endpoint's exit IP and country, Cirquora makes a small **plain HTTP** request through that endpoint to an IP-echo service. An exit relay (or anyone past it) can see and forge that response, so the displayed exit IP, the measured `exit_unique` value and the decisions based on it are observations, not proof. The country is GeoIP-derived (the local MaxMind GeoLite2 database, downloaded through Tor by default; see [design-notes.md](design-notes.md#geoip-database)) and can be wrong. Strict geo policies are enforced by the engine (and, for C Tor, verified against the circuit's real exit), not by the probe.

## Known gaps

Accepted risks and open items:

- Windows named pipe: a protected DACL (current user and SYSTEM) and a client-side server-identity (SID) check are implemented and cross-compiled for x86_64 and arm64, but never run on Windows.
- The Unix socket client does not verify the server's uid, and a sticky shared directory is accepted as the socket directory.
- The exit probe is a plain HTTP request to an IP-echo service. The result is reported, not authenticated: a hostile exit can forge it.
- The GeoIP mirror is trusted for data integrity beyond the format checks the updater performs (size, encoding, parse); the data only affects labels and country selection, never the security of a connection.
- Imported profile files are validated, but security-relevant settings are on a deny list and shown as warnings rather than applied silently.
- The proxy layer blocks loopback, private, link-local and unspecified targets itself (`target_blocked`) in addition to the engine and exit policies; it is covered by tests but only configurable for tests.
- Loopback listeners are unauthenticated by default (multi-user hosts).
- Windows was never run, and Linux was run headless in containers only; Linux without a Secret Service cannot store credentials in a keychain.
- Whole-system mode: macOS and Windows backends never run on a real system; no independent review of the mode yet; residuals listed in the threat model (for example, engine egress is process-based and not limited to the relay list).
- Dependency advisories: two RustSec vulnerabilities in Arti-only transitive crates (low exposure) and several unmaintained-crate warnings are tracked in `deny.toml`.

## Hardening requirements and status

"Reviewed" means the item was checked by reading the code; it is not a proof and not a test result. Items without that mark have not been checked independently. Fixes are listed in the [changelog](../CHANGELOG.md).

| Requirement | Status |
|---|---|
| Endpoints bind to loopback by default; external bind needs opt-in and auth, at validation and bind time | Reviewed; unit tests exist |
| No fallback to direct connections on engine failure | Reviewed |
| Hostnames never resolved locally | Reviewed |
| Optional HTTP API off by default, loopback, bearer token, Host check, no CORS | Reviewed; exercised live against the daemon (401 without token, 404 for unknown id) |
| Connection, endpoint, parallelism limits and bounded queues | Reviewed; mock-backend flood test in [performance.md](performance.md) |
| Unix socket 0700 directory and 0600 socket; stale-socket handling; peer uid check | Reviewed (see the sticky-directory item above) |
| Windows pipe ACL limited to the current user | Implemented (protected DACL), compile-verified only, never run on Windows |
| Typed, size-limited, validated IPC requests | Reviewed |
| Daemon runs unprivileged; example systemd unit sandboxed | `systemd-analyze verify` and a start in a Debian 12 container with systemd; **not run** on a real host |
| Whole-system mode: kill switch measured not assumed, block-first order, fail closed, survives crashes, restore without the daemon | Linux: verified by running in a container leak lab with a packet-capture oracle ([system-mode-linux.md](system-mode-linux.md)); macOS and Windows: dry-run and fixture tests only |
| Privileged helper: peer check, strict validation, no shell, installer file hashes | Unit and integration tests with a mock backend; real installs on Linux only in containers; macOS and Windows reasoned only |
| Tauri: minimal capabilities, per-command ACL, strict CSP, no remote content, typed commands | Reviewed and checked by tests (ACL sync, CSP in [csp.md](csp.md)); see weaker points above |
| Secrets in the keychain, redaction in logs and exports | Reviewed |
| No telemetry | Reviewed in code; no network capture done |
| Import: size limit, schema check, validate before apply, no code execution | Reviewed; settings deny-list for security-relevant fields |
| Argument arrays for child processes; torrc from validated values only (C Tor) | Described in [ctor-backend-notes.md](ctor-backend-notes.md); offline tests |
| `unsafe` Rust only with justification | No `unsafe` in the repository crates at review time |
| `cargo deny`, `cargo audit`, `npm audit --omit=dev` in CI; Dependabot; lockfiles committed | Configured; CI has not run on a hosted runner, tools were run locally |
| Release artifacts with checksums and SBOMs; signing when credentials exist | Workflow written, never run ([release-process.md](release-process.md)); no certificates or update keys exist yet |
| Security regression test for each fixed vulnerability | Process rule |
