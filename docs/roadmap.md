# Roadmap

Where the project stands (2026-12-04), what is not finished, and what comes next. Details live in the linked documents.

## Done

- **Core and contracts**: workspace, domain models, validation, errors, the `TorEngine` trait and a mock engine. Config and profile types round-trip through JSON and TOML.
- **Arti backend**: live-verified on macOS (bootstrap, per-endpoint exit IPs, strict geo policies failing closed, rotation, graceful stop). Capabilities and limits are in [arti-backend-notes.md](arti-backend-notes.md).
- **C Tor backend**: implemented, tested against an in-process fake control port and run live once on macOS ([ctor-backend-notes.md](ctor-backend-notes.md)).
- **Proxy endpoints**: SOCKS5 and HTTP CONNECT listeners, loopback by default, connection limits, port conflict handling. Tested against the mock engine.
- **Health and recovery**: nine-state machine, probes, backoff with jitter, circuit breaker, auto-recover. Tested with failure injection.
- **Storage and control**: SQLite with migrations, daemon, Unix-socket IPC, CLI, and a partial HTTP API (status, proxies, groups, GeoIP, statistics, whole-system status). Tested on macOS.
- **Desktop UI**: nine screens (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), Tauri 2 shell with a CSP, per-command ACL and tray. Rendering checked in a real window on macOS.
- **Features**: groups with inheritance, geo profiles, diagnostics export, unique-exit pool with rotation, local GeoIP database with self-updating, usage statistics ([statistics.md](statistics.md)).
- **Whole-system mode** (experimental): orchestrator, lanes, userspace TUN stack, DNS through Tor, privileged helper, kill switch, CLI, daemon, Home and Lanes screens. The Linux backend passed a packet-capture leak lab in Docker containers ([system-mode-linux.md](system-mode-linux.md)).
- **Hardening and evidence**: fuzz targets, a soak harness and a 12 to 15 minute real-Tor mini-soak ([soak-results.md](soak-results.md)), benchmarks against the mock backend ([performance.md](performance.md)), Linux packaging checks ([linux-verification.md](linux-verification.md)), macOS bundle checks ([macos-verification.md](macos-verification.md)).

## Not done

- **Windows**: cross-compiled and linted only, never run. The named-pipe ACL, the service install and the whole-system backend are unverified ([windows-build-notes.md](windows-build-notes.md), [system-mode-windows.md](system-mode-windows.md)).
- **macOS whole-system mode**: builds and dry-run only; never run against a real `pf`, `utun` or resolver configuration ([system-mode-macos.md](system-mode-macos.md#9-acceptance-checklist-for-a-real-machine-in-a-macos-vm)).
- **Linux whole-system mode on real hardware**: so far only in containers. The helper and daemon have not been run together on a real machine and NIC.
- **Long soak**: there is no 24 hour result. Whole-system mode has no long soak, sleep/wake or network-change checks on real machines.
- **Independent security review** of the whole-system mode.
- **Release pipeline**: the workflows have never run on GitHub; there are no signed installers, and no signing certificates or update keys. The updater stays inactive until keys exist ([updater.md](updater.md), [release-process.md](release-process.md)).
- **Helper packaging in installers**: signed helper binaries, SMAppService on macOS, MSI/NSIS service install on Windows.
- **UI**: Linux and Windows windows not checked; the 1000-row table measurement is missing; the newest screens were only seen against the development backend.
- **HTTP API**: partial; not every operation is exposed ([api.md](api.md)).

## Next

1. Run the Linux whole-system leak lab on a real machine and NIC.
2. Run the macOS and Windows acceptance checklists in VMs and fix what they find.
3. Set up signing credentials and update keys, run the release workflow on a tag, and fill in the verification matrix in [installing.md](installing.md).
4. Package the helper in the installers.
5. Run a 24 hour soak on the proxy pool and a long run of whole-system mode.
6. Commission an independent review of the helper and the whole-system mode.

A platform is called supported only after its leak suite passes ([threat model](system-mode-threat-model.md)).

## Out of scope

Telemetry, UDP proxying, and guaranteed unique exits (best-effort uniqueness is implemented, see [architecture.md](architecture.md)). System-wide tunneling started as out of scope and is now the experimental whole-system mode, with the limits described in [design-notes.md](design-notes.md#whole-system-mode).
