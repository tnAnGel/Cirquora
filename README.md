<div align="center">

<img src="docs/assets/logo.svg" alt="Cirquora logo" width="120" height="120">

# Cirquora

**A pool of local Tor proxies with distinct exit IPs, a one-click "New IP", and per-endpoint country control. Or send the whole computer through Tor with a kill switch (experimental).**
Run it as a desktop app or as a headless service, 24/7.

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](docs/building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](apps/desktop)
[![Status: beta](https://img.shields.io/badge/status-beta-orange.svg)](docs/roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](docs/installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](docs/system-mode.md)

[English](README.md) · [简体中文](docs/i18n/zh-CN/README.md) · [Русский](docs/i18n/ru/README.md) · [Español](docs/i18n/es/README.md) · [Português (Brasil)](docs/i18n/pt-BR/README.md) · [Français](docs/i18n/fr/README.md) · [Deutsch](docs/i18n/de/README.md) · [日本語](docs/i18n/ja/README.md) · [한국어](docs/i18n/ko/README.md)

</div>

<p align="center">
  <img src="docs/assets/screenshot-proxies.png" alt="Cirquora Proxies screen with the inspector open" width="900"><br>
  <sub>The Proxies screen with the inspector. Screenshot of the UI running against the <b>development backend (sample data)</b>, not a live Tor network. Taken 2026-12-04.</sub>
</p>

> **Beta (first public version 0.9.8).** The proxy-pool mode is fully verified only on macOS (Apple Silicon); on Linux only the arm64 and x86_64 (emulated) command-line daemon and CLI were run, with live Tor in Debian 12 containers. **Whole-system mode is experimental:** its Linux backend passed a packet-capture leak lab in Docker containers (never on a real desktop or with a real NIC), the **macOS and Windows backends have never been run against a real system**, and nothing here has been tested on Windows at all (cross-compiled only). Release files are produced by the release workflow when a version tag is pushed (the first one is `0.9.8`, a pre-release with unsigned installers; see [Quick start](#quick-start)); if the releases page of this repository shows no release yet, you build from source. Interfaces may still change. Per-platform and per-feature detail: [Status](#status-and-verification).

> **Not an official Tor Project product.** Cirquora is an independent project, not affiliated with, endorsed by or sponsored by the Tor Project. "Tor" is a trademark of the Tor Project, Inc.

## What it is

Many tools want a proxy: scrapers, test harnesses, browsers, download managers, bots, QA suites. Cirquora gives you **a pool of local proxy endpoints**, each speaking SOCKS5 or HTTP CONNECT (you choose per endpoint), for example `127.0.0.1:10801`, `127.0.0.1:10802`, ... Each endpoint sends its traffic through Tor and is isolated from the others, so different endpoints use different circuits. Cirquora then **measures the exit IP of every endpoint**, and when two endpoints land on the same exit IP it rotates one of them until the pool has distinct exit IPs.

You can then:

- point any software at any endpoint (`socks5h://127.0.0.1:10801`), or export the whole pool as a list in one click;
- press **New IP** to get a fresh exit IP on one endpoint, a selection, or the whole pool, while the rest keep theirs;
- pin an endpoint to exit countries (allow list, exclude list, strict or best effort);
- run it unattended as a daemon (a systemd unit, a macOS LaunchAgent installer and a Docker image are provided) and control it from the CLI, or use the desktop UI.

One Tor client is shared by all endpoints: a pool of 1000 endpoints is 1000 local listeners, not 1000 Tor processes.

**Whole-system mode (experimental).** Instead of pointing each program at an endpoint, one button on the **Home** screen sends all TCP traffic of the computer through Tor, answers DNS through Tor, blocks UDP and IPv6, and (with **IP exposure protection**, on by default) cuts the network instead of ever falling back to a direct connection. It needs a small privileged helper (`cirquora-netd`) and runs 8 to 22 Tor identities ("lanes") in parallel. Read [docs/system-mode.md](docs/system-mode.md) and its [limits](docs/system-mode.md#limits-what-it-does-not-protect) before using it; it is **not** verified on macOS or Windows.

## Features

| | |
|---|---|
| **Unique-exit pool** | Measured exit IP per endpoint, duplicate detection (`dup` badge, `UNIQUE` column), automatic rotation of the newer of two colliding endpoints. Best effort, see [How uniqueness works](#how-uniqueness-works-and-its-limits). |
| **New IP** | Per endpoint, selection, group or whole pool from the UI; from the CLI (`cirquora rotate`); one endpoint at a time from the optional HTTP API. Other endpoints keep their circuits. |
| **Auto and sticky rotation** | New IP every N seconds (minimum 30), or "sticky" to keep an IP as long as possible (a sticky endpoint is also exempt from the uniqueness rotation). |
| **Per-endpoint exit country** | Allow and exclude lists, strict mode that fails closed instead of relaxing. Saved geo profiles, group defaults with per-endpoint overrides. |
| **Two Tor backends** | Arti (pure Rust, default) and the C Tor binary, behind one `TorEngine` interface. See [the comparison](#arti-vs-c-tor). |
| **SOCKS5 and HTTP CONNECT** | Loopback by default; DNS is resolved at the exit relay. No silent fallback to a direct connection. Loopback and private destination addresses are refused. |
| **Health and recovery** | Nine-state health machine, active exit probes, bounded backoff with a circuit breaker. **Auto-recover** (on by default, per proxy or group) restarts a failed endpoint with a slow, never-give-up cadence, and never restarts one you stopped yourself. One failing endpoint does not affect the others. |
| **Desktop, daemon, CLI** | Tauri 2 + React UI (dark, light or system theme; English and Russian; country flags), headless `cirquora-daemon`, scriptable `cirquora` CLI with `--json`. |
| **Local GeoIP** | Exit country and network (ASN) resolved on your computer from GeoLite data (city is an opt-in switch, about 50 MB). Downloaded through Tor on first launch and updated automatically; nothing is sent to a lookup service. See [design-notes.md](docs/design-notes.md#geoip-database). |
| **Export for other software** | `socks5://127.0.0.1:PORT` or `host:port` lines; the UI copies ready snippets for curl, Firefox, Chrome, Python, Node and proxychains; Docker recipes are in [the guide](docs/using-with-other-software.md). |
| **Whole-system mode** (experimental) | One-button "Connect" on **Home**: all TCP of the computer through Tor, DNS answered through Tor, UDP and IPv6 blocked, optional LAN exemption. Own TUN device and userspace TCP stack, no per-application setup. [Guide](docs/system-mode.md). |
| **Lanes** | 8 to 22 permanent Tor identities with their own circuits; new connections are spread over them (sticky or round robin), dead lanes are replaced, duplicate exit IPs are flagged. **Lanes** screen and `cirquora system lanes`. |
| **IP exposure protection** | A kill switch in the OS firewall, on by default in whole-system mode: if Tor is unusable the network is blocked, not leaked. State is read back from the real rules. Switching it off needs explicit confirmation. `cirquora system restore` brings the network back, even without the daemon. |
| **Statistics** | A local, measured record of exit IPs found and used, traffic per hour, endpoint and exit, identity changes and probe results, with an SVG chart library (area, bars, donut, heatmap, histogram) and JSON/CSV export. Never destinations or clients. [Details](docs/statistics.md). |
| **Safe by default** | Owner-only local control socket, loopback-only listeners, credentials in the OS keychain (or an environment variable on headless hosts), no telemetry. See [Security model](#security-model). |

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/assets/screenshot-home.png" alt="Home screen with Whole system connected"></td>
    <td width="50%"><img src="docs/assets/screenshot-lanes.png" alt="Lanes screen"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: one button, mode choice, IP exposure protection</sub></td>
    <td align="center"><sub>Lanes: the Tor identities of whole-system mode</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/assets/screenshot-stats.png" alt="Statistics screen"></td>
    <td width="50%"><img src="docs/assets/screenshot-overview.png" alt="Overview screen"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics (the sample data is labelled "Demo data" in the app)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/assets/screenshot-settings.png" alt="Settings screen"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>Dark theme, taken 2026-12-04 against the UI's development backend (simulated data and a simulated helper), labelled "Dev backend" in the title bar. IP addresses, lanes and numbers are sample data, not a live Tor network. Real runs against Tor are in the command-line output below.</sub>

## Architecture

<p align="center">
  <img src="docs/assets/architecture.svg" alt="Cirquora architecture: your software connects to local proxy endpoints; endpoints open streams through one shared TorEngine (Arti or C Tor) into the Tor network and on to destination sites; the Manager controls endpoints and the engine; the desktop app, CLI and HTTP API control the Manager over IPC" width="100%">
</p>

One Tor client, many endpoints, one isolation key per endpoint. More in [docs/architecture.md](docs/architecture.md).

**Whole-system mode** adds a second front end to the same engine: the operating system's traffic enters a TUN device, a userspace TCP stack turns it into streams, and the streams are spread over 8 to 22 lanes on the shared engine. The privileged helper `cirquora-netd` (a separate process) installs the firewall kill switch, the TUN device, routes and DNS settings; the daemon itself needs no administrator rights.

<p align="center">
  <img src="docs/assets/system-mode-path.svg" alt="Whole-system mode: all applications enter a TUN device; a userspace TCP stack in the Cirquora daemon spreads streams over lanes on the shared TorEngine and into the Tor network; the privileged helper cirquora-netd creates the TUN device and installs the firewall kill switch; cirquora-restore removes everything without the daemon" width="100%">
</p>

Design: [docs/system-mode-architecture.md](docs/system-mode-architecture.md), [design-notes.md](docs/design-notes.md#whole-system-mode), threat model [docs/system-mode-threat-model.md](docs/system-mode-threat-model.md).

## How uniqueness works, and its limits

Tor chooses exit relays weighted by bandwidth and **does not promise** that two circuits get different exits. As the pool grows (the birthday effect) or when a country policy leaves few exits, collisions become likely. So Cirquora does not assume uniqueness, it measures and enforces it:

1. After an endpoint becomes ready, Cirquora sends a small plain-HTTP request through that endpoint's own isolation key and records the **exit IP** it observes.
2. It keeps a registry `exit IP -> endpoints` of *serving* endpoints. If the new exit IP is already taken, the newer endpoint gets a **new isolation key** (new circuits, other endpoints untouched) and is probed again, up to 8 attempts.
3. If it cannot get a unique exit IP (for example the pool is larger than the number of available exits for its country policy), the endpoint stays up but is marked **degraded** with an explicit message.
4. `exit_unique` in the status is always the **measured** state: unique, duplicate, or unknown.

How well this holds depends on the pool size and the country policy: a strict policy for a country with few exit relays cannot give a large pool distinct IPs. Expected collision rates, per-country ceilings and live checks are in [docs/uniqueness.md](docs/uniqueness.md).

What this does **not** give you:

- No guarantee. Uniqueness is best effort and can fail or briefly lapse (for example when Tor replaces an expired circuit on its own).
- Existing connections keep their old circuit when an endpoint rotates; only new connections use the new one.
- Two different IPs can belong to the same operator or /16 network. "Distinct IP" is not "distinct operator".
- The IP reported by the daemon is what the probe saw. The probe is a plain HTTP request, so the exit relay carrying it could report a false IP. In live runs a `curl` request through a SOCKS5 endpoint sometimes exited from a different IP than the last probe result (see the capture below), probably because Tor replaced the circuit in between. Treat the reported exit as an observation. Measured results of the pool tests are in [docs/arti-backend-notes.md](docs/arti-backend-notes.md).
- Exit countries come from GeoIP data (the local GeoLite database, or the Tor engine's own table until it is downloaded) and can be wrong.
- This product includes GeoLite Data created by MaxMind, available from <https://www.maxmind.com>. The databases are downloaded at runtime and are not part of this repository.

## Quick start

> **New to this? Follow [INSTALL.md](INSTALL.md):** step-by-step instructions for downloading a release or building from source on macOS, Linux and Windows, with a check that it works. The sections below are the short version.

**Release packages** (desktop installers for macOS, Linux and Windows, and CLI + daemon archives) are attached to the GitHub pre-release of each version tag, starting with `0.9.8`; file names, checksum verification and the Gatekeeper/SmartScreen steps for the unsigned builds are in [docs/installing.md](docs/installing.md). If there is no release yet, build from source: Rust stable (at least 1.94, which the locked dependencies need) and, for the desktop app, Node.js 20.19+ or 22 LTS and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/). Full details: [docs/getting-started.md](docs/getting-started.md) and [docs/building.md](docs/building.md).

### Desktop app

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # or: cargo tauri build
```

Create a proxy in **Proxies -> New proxy**, start the engine (**Overview**), start the proxy, copy its endpoint; or press **Connect** on **Home** with *Proxy pool* selected. With the development backend (`npm run dev` in `apps/desktop/ui`) the UI shows sample data only and the whole-system mode is simulated (labelled "Dev backend").

### Whole-system mode (experimental)

Install the privileged helper once (the app offers it on the first Connect; command-line steps are in [docs/system-mode-install.md](docs/system-mode-install.md)), then press **Connect** with *Whole system* selected on **Home**, or:

```sh
cirquora system connect            # 12 lanes (the saved count), IP exposure protection ON
cirquora system status
cirquora system disconnect         # or, if anything is stuck:
cirquora system restore            # removes every rule, route, TUN device and DNS override; works without the daemon
```

Read [docs/system-mode.md](docs/system-mode.md) first. The Linux backend was verified in a Docker leak lab and in one real Debian 12 (arm64) VM with systemd and real Tor ([linux-verification.md](docs/linux-verification.md)). macOS and Windows have never been run on a real system, so do not rely on them yet. There is no packaged release yet; the desktop bundle built with `scripts/build.sh` includes the helper binaries, and the **Install background service** button installs them ([docs/system-mode-desktop.md](docs/system-mode-desktop.md#4-packaging-tauri-resources)).

### Build script

`scripts/build.sh` (macOS, Linux) and `scripts\build.bat` (Windows) build the UI, desktop app, daemon and CLI for one or more platforms and write artifacts and `SHA256SUMS` to `dist/<version>/<os>-<arch>/`:

```sh
scripts/build.sh                      # on a terminal: interactive menu; otherwise the host platform
scripts/build.sh --list               # which platforms this host builds natively or by cross-compiling
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, tests, UI lint/typecheck/tests
```

Desktop installers can only be built natively on their own OS; other platforms get the command-line binaries by cross-compiling (macOS: Linux and Windows need zigbuild / xwin installed). Cross builds of the CLI and daemon for the five other targets were produced from macOS and the two Linux ones were executed in containers; the Windows and macOS x86_64 ones were never run. Only the macOS arm64 build was run end to end; see [docs/building.md](docs/building.md) and [docs/cross-compilation.md](docs/cross-compilation.md). For the desktop bundle the script stages the helper binaries (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`) with `scripts/system/stage-helper-bins.sh` (see [docs/system-mode-desktop.md](docs/system-mode-desktop.md#4-packaging-tauri-resources)).

### Daemon and CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # runs in the foreground; use systemd or Docker for a service
target/release/cirquora status
```

### Docker (headless daemon)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

Checked on 2026-12-03 (arm64, OrbStack): the image builds, the daemon starts and the Arti engine begins bootstrapping; without `--tmpfs /tmp` a `--read-only` container fails to bind its socket. Endpoint traffic through a container was not tested, and neither was linux/amd64. Endpoints listen on loopback **inside** the container. Reaching them from the host needs the explicit external-access opt-in with authentication (see [docs/getting-started.md](docs/getting-started.md#docker) and [design-notes.md](docs/design-notes.md#security-boundaries)).

## CLI in action

A pool of three endpoints on the **real Tor network** (Arti backend, macOS Apple Silicon, one run on 2026-12-03, release build, fresh temporary data directory; ports 45801-45803 were used for the capture). The output is verbatim; the `list` shown was taken about 25 seconds after `start`:

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

Note the first `curl` line: the exit IP (`171.25.193.132`) differs from the probe's `192.42.116.19` for the same endpoint, as discussed above; the HTTP CONNECT endpoint (`pool-3`) matched its probe. Immediately after `start`, `list` shows the endpoints as `ready` with no exit yet; they become `healthy` after the first exit probe. The latency column is the exit-probe round trip through Tor, not a speed test.

Whole-system mode, run on 2026-12-04 with the **real Arti engine on the public Tor network**. The helper was a **mock** one (no firewall, route or DNS change on this machine) and the TUN device was in memory ([docs/system-mode.md](docs/system-mode.md#status-what-is-verified-and-what-is-not)). It shows lanes and exits, not a protected machine:

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

The pool file used above (`pool.json`) is a profile (the ports are just free ones); the full CLI is in [docs/cli.md](docs/cli.md):

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti vs C Tor

Both backends sit behind the same `TorEngine` contract and both are used by the same manager. Pick one in **Settings -> Tor Engine** or with `cirquora config set engine arti|c_tor`.

| | **Arti** (default) | **C Tor** |
|---|---|---|
| Implementation | Rust library, in-process | The official `tor` binary, spawned and controlled over its control port (one process for the whole engine) |
| Install | Nothing extra (needs Rust 1.94+ to build) | `tor` >= 0.4.7 must be installed (PATH, or `CIRQUORA_TOR_BIN`); live-verified with 0.4.9.17 only |
| Exit countries per endpoint | One country per stream; several allowed countries are emulated by picking one; exclude lists are emulated | Native allow and exclude lists; strict mode verified against the real exit country, violations closed |
| New identity per endpoint | New isolation token | New SOCKS identity and a controller-built circuit |
| Start cost with many endpoints | Lower | Circuit build for each new identity is serialised per engine |
| Bridges, pluggable transports, onion services | Not enabled in this build | Possible in Tor, **not wired** in Cirquora |
| Maturity | Arti is 0.x and its API changes monthly | Mature Tor, but the control integration is new here |
| Verified | Live runs on macOS (pool of 20, strict DE, rotation) | One live run on macOS (52 exit countries, strict DE, rotate) plus offline tests |

Details and limits: [docs/arti-backend-notes.md](docs/arti-backend-notes.md) and [docs/ctor-backend-notes.md](docs/ctor-backend-notes.md).

## Measured numbers

What was measured, and how:

- **Cirquora's own overhead** (mock backend, local echo server, Apple M3 Max, 5 runs per size): 1000 endpoints start in about 27 ms, idle at about 48 MiB RSS and 1015 file descriptors, with no descriptor or task leak after shutdown. These numbers say **nothing** about Tor speed. Method, table and caveats: [docs/performance.md](docs/performance.md).
- **Live Tor, Arti, pool of 20** (one run, macOS): 20 of 20 endpoints had distinct exit IPs after 73 s (19 after 14 s); "New IP" on one endpoint took 1.9 s; auto-rotation at 30 s changed the IP in each of 3 cycles; 10 endpoints with strict `DE` converged to 10 unique IPs after 65 s. 10 endpoints held 240 s of keep-alive traffic with 0 resets. Source and caveats: [docs/arti-backend-notes.md](docs/arti-backend-notes.md).
- **Capacity ramp and mini-soak, live Arti** (one machine, 12 to 15 minutes, **not** a 24 h result): 10 and 25 endpoints all healthy with distinct exits in 12 to 18 s; at 50 endpoints one endpoint failed with an exit timeout and the pool needed about 10 minutes to reach 49 of 50 distinct exits; about 96 to 100 % of light requests succeeded. A 24-hour run has not been done. Findings and caveats: [docs/soak-results.md](docs/soak-results.md).
- **Expected duplicate exits** without enforcement (model from a real consensus): about 52 % chance of at least one duplicate in a pool of 25, 94 % at 50. Table, per-country ceilings and live checks: [docs/uniqueness.md](docs/uniqueness.md).
- Numbers from one run on the public network vary with the Tor consensus. They are not guarantees.

## Security model

- **Local only by default.** Listeners bind to `127.0.0.1`. A non-loopback bind requires an explicit per-endpoint opt-in **and** a username and password.
- **Fail closed.** If Tor is not ready or a strict country policy cannot be met, connections fail; there is no direct-connection fallback. Hostnames are resolved at the exit relay, never locally.
- **Whole-system mode** adds a privileged helper (`cirquora-netd`) that is the only process allowed to change firewall, routes, TUN and DNS; it is reached over an owner-only local socket, validates every plan, and rejects requests that would break the order "block first, then tunnel". The kill switch lives in the kernel and survives crashes of the app, daemon and helper. Limits and a leak catalogue: [system-mode-threat-model.md](docs/system-mode-threat-model.md).
- **Local control** is a Unix socket with owner-only permissions (on Windows a named pipe with a restricted ACL, compiled but never run on Windows). The optional HTTP API is behind the `http-api` cargo feature (not in default builds), off at runtime by default, loopback-only and bearer-token protected; see [docs/api.md](docs/api.md).
- **Secrets** (listener passwords) live in the OS keychain, or in `CIRQUORA_SECRET_<REF>` environment variables on headless hosts; exports, logs and diagnostics contain none. **No telemetry.** The only requests Cirquora makes by itself are the GeoIP database download (through Tor by default) and, in the desktop app, the update check, which is inert (no request is made) until a signing key is configured ([docs/updater.md](docs/updater.md)). The desktop UI runs under a strict Content Security Policy ([docs/csp.md](docs/csp.md)). Statistics stay on your computer and never record destinations or clients ([docs/statistics.md](docs/statistics.md)).
- CI workflows run `cargo deny`, `cargo audit` and `npm audit` (nightly), but **none of the workflows has run on GitHub yet** ([docs/ci.md](docs/ci.md)). Vulnerability reports go to [SECURITY.md](SECURITY.md).

**What Cirquora does not do:**

- In **proxy-pool mode** it is not a VPN: only software you point at an endpoint is routed through Tor, everything else uses your normal connection, and there is no kill switch. **Whole-system mode** changes that, but it is experimental, verified only in a Linux container lab and one Debian 12 VM, and it is **not Tor Browser**: UDP (QUIC, VoIP) does not work, IPv6 is blocked, applications keep their fingerprints and accounts identify you whatever the IP. See its [limits](docs/system-mode.md#limits-what-it-does-not-protect).
- It is not Tor Browser and gives no browser fingerprint resistance.
- It does not guarantee unique or stable exit IPs.
- It does not protect unencrypted traffic from the exit relay that carries it, and it does not hide that you use Tor from your ISP (no bridges or pluggable transports in Cirquora). It does not authenticate the exit-IP probe (see above).
- In proxy-pool mode it does not stop applications that ignore their proxy setting from leaking; whole-system mode with protection on is the answer to that, within the limits above.

Read [docs/security.md](docs/security.md) for the full model.

## Responsible use

Tor is a shared public resource run by volunteers. Use Cirquora in line with the [Tor Project's guidelines](https://community.torproject.org/): do not abuse third-party services, do not hammer sites, do not harvest or scan IP addresses, and respect the terms of the services you connect to. A pool of many circuits multiplies your load on the network; keep it as small as your job needs. Cirquora is not a tool for evading restrictions that a service placed on you, and you are responsible for what you do with it.

## Status and verification

"Verified" means it was run on that platform; the linked page says how. Everything else compiles and has tests, or is reasoned only. Nothing is code-signed, and the CI and release workflows have not run on a hosted runner yet. The first public version is `0.9.8` (beta).

**By platform**

| Platform | Proxy pool, daemon, CLI | Desktop app | Whole-system mode |
|---|---|---|---|
| macOS (Apple Silicon) | **Verified** (live Tor, both engines) | DMG built, launched, clean quit; ad hoc signed ([macos-verification.md](docs/macos-verification.md)) | Backend compiled, dry-run and unit tests only; helper never installed or run on a real system. **Unverified** ([system-mode-macos.md](docs/system-mode-macos.md)) |
| Linux arm64 / x86_64 | Daemon and CLI run in Debian 12 containers with live Arti (x86_64 under emulation); systemd unit verified with `systemd-analyze`, never run on a real host ([linux-verification.md](docs/linux-verification.md)) | deb, rpm, AppImage built; the binary started under Xvfb; **no real desktop session** | **Lab and one real VM**: nftables kill switch, TUN, routes and DNS verified in Docker containers with a packet-capture oracle (see [system-mode-linux.md](docs/system-mode-linux.md)), and the full installed chain (helper, gateway, engine, 12 lanes, real Tor, kills, reboot, uninstall) on one Debian 12 arm64 VM for about an hour; no soak, sleep/resume, NetworkManager or physical NIC |
| Windows | Cross-compiled and linted only, **never run** ([windows-build-notes.md](docs/windows-build-notes.md)) | Never built here | WFP and Wintun backend compiled, fixture and dry-run tests only. **Unverified** ([system-mode-windows.md](docs/system-mode-windows.md)) |

**By feature**

| Feature | Status |
|---|---|
| Core, engine abstraction, proxy listeners, health, metrics, storage | Implemented and tested |
| Arti backend | Live-verified on macOS and in Linux containers |
| C Tor backend | Live-verified on macOS with Tor 0.4.9.17, one run. With whole-system protection on it is **refused** because its relay list is incomplete ([relay-allowlist.md](docs/relay-allowlist.md)); Arti gives an exact list |
| Unique-exit pool, New IP, auto rotation, pool export | Implemented; mock tests plus live Arti runs |
| Capacity and soak, real Tor | 10, 25 and 50 endpoints, a 12 to 15 minute mini-soak; **no 24 h run** ([soak-results.md](docs/soak-results.md)) |
| Daemon, IPC, CLI, keychain, `daemon stop` | Implemented; tested on macOS and in Linux containers |
| Local GeoIP database | Implemented; download through Tor, Country + ASN verified live 2026-12-03 |
| Statistics (`cirquora stats`, Statistics screen) | Implemented; daemon and UI tests; the UI was seen only against its development backend ([statistics.md](docs/statistics.md)) |
| Whole-system mode: orchestration, lanes, DNS, TCP stack | Implemented; tested with the mock helper, an in-memory TUN and a mock engine; one live Arti run with the mock helper (8 of 8 lanes, an HTTP 200 through the stack) |
| Privileged helper `cirquora-netd`, `cirquora-restore` | Linux: leak lab and one real VM. macOS, Windows: **never run** on a real system. The release workflow bundles the helper binaries into the macOS and Linux desktop installers (not Windows: no pinned Wintun); that workflow has not run yet |
| Desktop UI and Tauri shell | Nine screens (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings); strict CSP ([csp.md](docs/csp.md)); accessibility checks on the chrome ([accessibility.md](docs/accessibility.md)); flows covered by component tests, not driven in a real window on every OS |
| Updater | Code and tests exist; **inactive** until signing keys and a first release exist ([updater.md](docs/updater.md)) |
| Build script (`scripts/build.sh`) | macOS arm64 end to end; CLI and daemon cross builds for five other targets produced from macOS; `build.bat` never run on Windows |
| Optional HTTP API (cargo feature `http-api`) | Partial (status, proxies, groups, GeoIP, statistics, whole-system status); see [docs/api.md](docs/api.md) |
| Docker image | Built and started on arm64 and amd64; `--read-only` needs `--tmpfs /tmp`; real-Tor traffic through it not tested |
| Translations (8 languages) | May contain mistakes; English is authoritative; corrections welcome |
| Releases, signed installers, CI on a hosted runner | A release workflow for `0.9.8` (beta, GitHub pre-release) exists and has **not run yet** ([release-process.md](docs/release-process.md)); installers are unsigned by design; CI on a hosted runner: not run yet |

Roadmap: [docs/roadmap.md](docs/roadmap.md).

## Documentation

Full index: [docs/README.md](docs/README.md).

| Document | What is in it |
|---|---|
| [Install, step by step](INSTALL.md) | Download or build, per operating system, for beginners |
| [Getting started](docs/getting-started.md) | Install, first pool, first request |
| [User guide](docs/user-guide.md) | Every screen (Home, Lanes, Statistics, ...), unique IP and rotation, geo profiles, whole-system mode, restore |
| [Whole-system mode](docs/system-mode.md) | Guide, protection explained, limits, recovery; [installing the helper](docs/system-mode-install.md), [threat model](docs/system-mode-threat-model.md), [architecture](docs/system-mode-architecture.md) |
| [Statistics](docs/statistics.md) | What is recorded, what never is, how traffic is attributed |
| [Using the pool with other software](docs/using-with-other-software.md) | curl, browsers, Python, Node, proxychains, Docker apps |
| [CLI reference](docs/cli.md) | Commands (including `system` and `stats`), flags, exit codes |
| [HTTP API](docs/api.md) and [OpenAPI](docs/openapi.yaml) | Optional local API |
| [Configuration reference](docs/configuration.md) | Every setting (including `system.*` and `stats.*`), endpoint and group field, environment variables |
| [Troubleshooting](docs/troubleshooting.md) and [FAQ](docs/faq.md) | Port in use, bootstrap, EMFILE, keychain, tray, helper missing, blocked network, restore |
| [Architecture](docs/architecture.md) | Components, terminology, health machine |
| [Security model](docs/security.md) | Boundaries and hardening checklist |
| [Development guide](docs/development.md) | Build, test, benchmarks, live-test scripts; [building.md](docs/building.md) |
| [Release process](docs/release-process.md), [Installing](docs/installing.md) | Tagging, CI, verification matrix |
| Evidence: [soak](docs/soak-results.md), [uniqueness](docs/uniqueness.md), [performance](docs/performance.md), [Arti](docs/arti-backend-notes.md), [C Tor](docs/ctor-backend-notes.md), [Linux](docs/linux-verification.md), [macOS](docs/macos-verification.md) | Measured facts and limits |
| [Design notes](docs/design-notes.md) | What we chose and why |
| [CONTRIBUTING](CONTRIBUTING.md), [SECURITY](SECURITY.md), [CODE_OF_CONDUCT](CODE_OF_CONDUCT.md), [CHANGELOG](CHANGELOG.md) | Project policies |

## License

[MIT](LICENSE). Third-party libraries, including Arti, keep their own licenses. GeoLite Data is created by MaxMind and downloaded at runtime under MaxMind's terms (see [design-notes.md](docs/design-notes.md#geoip-database)).

## Author

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · Email: darkzeit00@gmail.com

Third-party attributions: GeoLite Data by MaxMind, country flags from flag-icons (MIT). See [THIRD_PARTY_NOTICES.md](apps/desktop/ui/THIRD_PARTY_NOTICES.md).
