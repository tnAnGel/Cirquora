# Troubleshooting

Symptoms first (questions rather than symptoms: [FAQ](faq.md)), then likely causes. Anything marked *(untested platform)* comes from reading the code or the platform's documentation, not from a run on that platform; only macOS has been verified.

## Contents

- [First checks](#first-checks)
- [The CLI says the daemon is not running (exit 3)](#the-cli-says-the-daemon-is-not-running-exit-3)
- [Port in use](#port-in-use)
- [The engine is stuck bootstrapping or failed](#the-engine-is-stuck-bootstrapping-or-failed)
- [C Tor: tor binary not found](#c-tor-tor-binary-not-found)
- [No exits for a country](#no-exits-for-a-country)
- [GeoIP database is missing or not updating](#geoip-database-is-missing-or-not-updating)
- [Duplicates in the pool](#duplicates-in-the-pool)
- [The IP I see differs from the one Cirquora reports](#the-ip-i-see-differs-from-the-one-cirquora-reports)
- [Connections are slow or time out](#connections-are-slow-or-time-out)
- [Too many open files (EMFILE) with large pools](#too-many-open-files-emfile-with-large-pools)
- [Keychain errors on Linux](#keychain-errors-on-linux)
- [The window disappears and I cannot bring it back (Linux, GNOME)](#the-window-disappears-and-i-cannot-bring-it-back-linux-gnome)
- [The HTTP API answers 401, 403 or does not respond](#the-http-api-answers-401-403-or-does-not-respond)
- [Docker: a `--read-only` container fails to start](#docker-a---read-only-container-fails-to-start)
- [Whole-system mode](#whole-system-mode)
- [Statistics](#statistics)
- [Platform notes](#platform-notes)
- [FAQ](#faq)
- [Reporting a bug](#reporting-a-bug)

## First checks

```sh
cirquora version            # client and daemon versions, engine
cirquora status             # engine state and endpoint counts
cirquora list               # per-endpoint state, exit, UNIQUE column
cirquora logs -n 50 --level warn
```

In the UI: Activity (filter by level) and the inspector's *Last error*. Endpoints only serve when the **engine is Ready**.

## The CLI says the daemon is not running (exit 3)

- Nothing is listening on the socket. Start `cirquora-daemon`, or in desktop mode note that the embedded manager has no socket: the CLI talks to a daemon, so use Background run mode (or run the daemon yourself).
- Different socket: the daemon, CLI and app must agree. Pass `--socket PATH` or set `CIRQUORA_SOCKET` for both.
- `insecure socket location: directory ... must be owned by you with mode 0700`: the socket directory must be yours and private (for example `chmod 700 /tmp/mydir`). Shared directories such as `/tmp` itself are rejected.
- `CIRQUORA_SOCKET` is read by the daemon, the CLI and the desktop app. Precedence everywhere: `--socket` flag, then `CIRQUORA_SOCKET`, then the per-user default.
- `path must be shorter than SUN_LEN`: Unix socket paths are limited to about 104 (macOS) or 108 (Linux) characters. Use a shorter path.
- A stale socket from a crashed daemon is cleaned up on the next start; if another daemon is alive for the same socket the new one refuses to start.

## Port in use

Error code `port_in_use`, CLI exit 6 ("local port conflict").

- Another Cirquora endpoint uses the port: ports are unique per address.
- Another program holds it: `lsof -nP -iTCP:10801 -sTCP:LISTEN` (macOS, Linux) or `netstat -ano | findstr 10801` (Windows).
- Use **Suggest free port** in the endpoint dialog (IPC `suggest_port`), which scans from 10800 upward.
- Ports below 1024 are rejected by design.
- Windows *(untested platform)*: Hyper-V/WSL can reserve port ranges (`netsh int ipv4 show excludedportrange protocol=tcp`); binding inside one fails even though no program uses it, and Cirquora reports it as a conflict.

## The engine is stuck bootstrapping or failed

Overview shows *Bootstrapping NN%* or *Failed: reason*; `cirquora status` shows the same.

- A first start downloads directory information: a few seconds to a minute is normal (6-8 s cold in our runs). The bootstrap has a timeout of 180 s for Arti.
- Check connectivity to the Tor network. Many corporate and some national networks block Tor; Cirquora has **no bridges or pluggable transports**, so it cannot get around that.
- Clock skew breaks Tor consensus validation: check the system time.
- Arti keeps its state in `<data_dir>/arti`; one state directory can be used by one client at a time. Two daemons on the same data directory conflict (`LocalResourceAlreadyInUse`).
- Read `cirquora logs --component engine`, and for deeper detail run the daemon with `--log debug`.
- Last resort: stop the daemon, move `<data_dir>/arti` (or `ctor`) aside and start again. This only discards Tor's cached directory state, not your endpoints.

## C Tor: tor binary not found

The C Tor backend needs the `tor` executable (>= 0.4.7): install it (Homebrew `brew install tor`, your distribution's package) and make it discoverable through `PATH` or `CIRQUORA_TOR_BIN=/absolute/path/to/tor`. If it is missing the engine ends in *Failed* with an actionable message; fix it and start the engine again. Cirquora refuses a `tor` that is not an executable regular file or is world-writable. Switch back with `cirquora config set engine arti`.

## No exits for a country

`no exit relay available for geo policy` (code `no_exit_for_policy`, CLI exit 8); the endpoint stays stopped or failed, and its listener never opens.

- The country may have no usable exit relays right now: Locations shows availability from the engine. Some codes simply have none (`ZZ`, `VA` failed this way in live tests, which is the intended fail-closed behaviour).
- Small countries have few exits; a strict policy leaves little room, and uniqueness gets harder.
- Remove **strict** to let the engine fall back to another exit (it logs a warning), or widen the allow list.
- Arti uses one country per endpoint even if several are allowed; C Tor supports lists natively.
- The engine must be Ready; before that availability is unknown, not empty.

## GeoIP database is missing or not updating

The database is downloaded and updated automatically; see `cirquora geoip status` or Settings -> Network -> GeoIP database.

- "waiting for Tor": the first download goes through Tor and starts as soon as the Tor client is ready (it is started on demand unless you stopped it with **Stop engine**). Start the engine or wait for bootstrap.
- `error` with a network message: GitHub (`raw.githubusercontent.com`) may be unreachable through your Tor exits or blocked for you. It retries by itself (5 minutes, growing to 6 hours). If Tor cannot reach it for days, you can switch **Download path** to Direct, knowing that GitHub then sees your IP address.
- "not a valid GeoIP database" / "older than the installed one": the server sent something unusable; your current database is kept.
- To start clean, quit the app and delete `<data dir>/geoip/`.
- Until a database exists, exit countries come from the Tor engine's own table; city and ASN stay empty.

## Duplicates in the pool

The `dup` badge (`DUP` in `cirquora list`) means another serving endpoint measured the same exit IP.

- Normal for a few seconds after start or after a Tor circuit change; Cirquora rotates the newer endpoint automatically if `unique_exit` is on (default).
- Persistent duplicates with `degraded` and *could not obtain a unique exit IP*: the pool is larger than the exits available for the endpoint's country policy. Reduce the pool, widen the policy, or accept sharing.
- `unique_exit` is off for that endpoint (inspector shows *Unique exit IP: Off*), or the endpoint is **sticky** (sticky endpoints never yield).
- Uniqueness is best effort; see the README [limits](../README.md#how-uniqueness-works-and-its-limits). Press **New IP** to force another attempt.
- Different IPs in the same /16 are not duplicates for Cirquora; if you need different networks that is outside what it measures.

## The IP I see differs from the one Cirquora reports

Cirquora's reported exit IP comes from its probe, a small request through the endpoint's own isolation key. Your application's connections can use a different circuit: Tor replaces circuits periodically, and rotation affects new connections only. In one live run a `curl` through an Arti endpoint exited at a different IP than the last probe result while the HTTP CONNECT endpoint matched. Treat the reported IP as an observation; confirm with `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip`. A fresh probe happens every `health_interval_secs`.

## Connections are slow or time out

Tor is slower than a direct connection and varies from circuit to circuit (probe latencies from 0.7 s to nearly 10 s in one live run; this is not a benchmark). Try **New IP** on a slow endpoint, check the exit country, and lower concurrency. `socks5` (not `socks5h`) clients that resolve names locally may fail on names only Tor can resolve: use `socks5h`. Connection caps (`max_connections_per_endpoint` 512, `max_connections_total` 8192) refuse connections beyond them. UDP is not proxied.

## Too many open files (EMFILE) with large pools

Every endpoint is a listening socket and every connection uses more descriptors. The default soft limit is low on some systems (macOS shells and GUI apps commonly start at 256, many Linux systems at 1024), so a pool of several hundred endpoints can fail with `EMFILE`/"Too many open files". The accept loop backs off but endpoints may fail to start.

- On Unix the daemon raises its soft limit toward the hard limit (capped at 65535) at startup and refuses to start with a clear message if `limits.max_endpoints` cannot fit. If your hard limit is low, raise it: `ulimit -n 65536` in the shell that starts the daemon, `LimitNOFILE=` in a systemd unit (the example unit sets 65536), `--ulimit nofile=65536:65536` for Docker.
- macOS caps per-process descriptors at `kern.maxfilesperproc`; very large pools may need `launchctl limit maxfiles`.
- Windows has no descriptor limit for sockets *(untested platform)*.
- Measured: 1000 mock endpoints used 1015 descriptors idle ([performance.md](performance.md)); real traffic adds more.

## Keychain errors on Linux

Saving an endpoint with a password fails with a keychain/Secret Service error on systems without a running Secret Service (headless servers, containers, minimal window managers without gnome-keyring or KWallet) *(untested platform)*.

- Install and unlock a Secret Service provider (gnome-keyring, KeePassXC with Secret Service integration, KWallet).
- For headless daemons use the environment variable instead: set `CIRQUORA_SECRET_<REF>` before starting the daemon, see [configuration](configuration.md#secrets).
- Loopback endpoints without authentication need no secrets at all.

macOS Keychain and Windows Credential Manager work without extra setup (Windows untested).

## The window disappears and I cannot bring it back (Linux, GNOME)

With **Close to tray** on, closing the window hides it. Stock GNOME does not show tray icons without the AppIndicator extension, so there may be nothing to click *(untested platform)*. Install the "AppIndicator and KStatusNotifierItem Support" extension, or turn **Close to tray** off (it is off by default). Tray left-click events do not fire with libappindicator on Linux; use the tray menu (Show / Hide, Start all, Stop all, Quit).

## The HTTP API answers 401, 403 or does not respond

The [HTTP API](api.md) exists only in a daemon built with the `http-api` feature and runs only when `api_enabled` is true (restart the daemon after `cirquora config set api_enabled true`); the log then says `local HTTP API enabled`. It listens on `127.0.0.1` (IPv4) at `api_port` (default 17650).

- **401** `unauthorized`: missing or wrong `Authorization: Bearer <token>`. The token is `<data_dir>/api-token` or `CIRQUORA_API_TOKEN` (a value shorter than 16 characters is ignored and the file is used).
- **403** `unexpected Host header`: the `Host` must be `127.0.0.1:<port>`, `localhost:<port>` or `[::1]:<port>`, with the port. Reverse proxies and port forwards that rewrite it are rejected on purpose.
- **404** on a path from the OpenAPI file: that operation is still planned (`x-status: planned`).
- **Connection refused**: the feature is not compiled in, `api_enabled` is off, the port differs, or you used `[::1]`.

## Docker: a `--read-only` container fails to start

`cannot bind IPC endpoint: Read-only file system`. The IPC layer learns its own user id by creating a small file in the temporary directory, so a `--read-only` root file system needs a writable `/tmp`. Add `--tmpfs /tmp` (or `-e TMPDIR=/run/cirquora` with the `/run/cirquora` tmpfs) to the `docker run` command; in a compose file add `/tmp` to `tmpfs:`. The commands in [getting-started.md](getting-started.md#docker) already do. Seen on linux/amd64 and linux/arm64 ([linux-verification.md](linux-verification.md)). Reaching endpoints from the host is a separate matter: they listen on loopback inside the container.

## Whole-system mode

Guide and full table: [system-mode.md](system-mode.md#troubleshooting). Whole-system mode is experimental; verified only in a Linux container lab. The most common situations:

| Symptom | Cause and action |
|---|---|
| **Helper missing**: `helper_missing`, CLI exit code 11, "the network helper (cirquora-netd) is not reachable" | The privileged helper is not installed, not running, or the socket path differs. Nothing was changed. Install it ([system-mode-install.md](system-mode-install.md); the Home screen offers it), start its service, or point `CIRQUORA_NETD_SOCKET` at the right socket. The helper is not shipped in any package yet: a source build has to supply `cirquora-netd` and `cirquora-restore`. |
| **Network blocked**: Home says Blocked, applications have no network | Protection is on and Tor is not usable (no live lane), or rules were left by a crash or by a daemon that stopped while connected. That is the kill switch working, not a bug. Wait a few seconds for lanes to recover, try **Refresh circuits** / `cirquora system refresh`, read `cirquora logs --component system`. If you just want your network back: **Restore network** (Home banner, Settings, tray) or `cirquora system restore`. |
| **After a restore** | Your real IP is exposed to every application until you connect again. If something else still blocks traffic, run `cirquora system restore --dry-run` to see what would be removed, and check for a VPN or firewall manager that re-adds rules. |
| **Restore without a daemon** | `cirquora system restore` detects that the daemon does not answer and runs the standalone restore code itself (it needs administrator rights: `sudo cirquora system restore --yes` on Linux and macOS, an elevated prompt on Windows). The standalone `cirquora-restore` binary does the same. If neither can start, see `RESTORE.txt` shipped with the restore tool. |
| **C Tor: incomplete relay list**: `relay_list_incomplete` | The kill switch lets Tor reach its relays by a list the engine announces. Arti announces every relay before dialing it (exact); C Tor cannot, so with protection on the connect is refused. Use Arti (`cirquora config set engine arti`), or accept the weaker permit for that one connect with `cirquora system connect --accept-incomplete-relay-list` (relays missing from the list are blocked, so availability suffers). See [relay-allowlist.md](relay-allowlist.md). |
| `direct_egress_feature` | A setting would send the daemon's own traffic around Tor (`geoip_update_via=direct`). Set it back to `tor`. |
| `protection_unavailable` (exit 12) | The helper cannot install or verify the kill switch (missing `nft` or `pfctl`, permissions, unsupported platform). Connecting is refused on purpose. |
| No internet after the daemon or app was stopped | By design with protection on: a normal shutdown while connected leaves the kill switch in the kernel. Start the daemon and connect, or restore. |
| `engine stop` refused | Whole-system mode is connected: `cirquora system disconnect` first. |
| Nothing works but protection says Armed | Tor is up but the destination uses UDP (QUIC, VoIP), IPv6, or blocks Tor exits. UDP and IPv6 are blocked by design. Try the site over HTTPS in another application. |
| LAN printer or NAS unreachable | `system.lan_exempt` is off, or the device is outside the private ranges. |
| macOS or Windows | The backends were never run on a real system. Treat any problem there as expected and use the restore tool; please report what you saw. |

## Statistics

- The Statistics screen says collection is off: `cirquora config set stats.enabled true` (or the settings block at the bottom of the Statistics screen).
- Empty cards: exit IPs appear after probes have measured them; allow a few minutes after the first start.
- "Tor network now: no data": the engine did not report consensus facts (the mock engine and a not yet bootstrapped client do not).
- Traffic per exit IP does not add up to the total: bytes of an endpoint without a measured exit are counted in the total only ([how traffic is attributed](statistics.md#how-traffic-is-attributed-to-an-exit-ip)).

## Platform notes

- **macOS**: an unsigned or non-notarised build is blocked by Gatekeeper until you allow it (System Settings -> Privacy & Security). No release is signed yet.
- **Windows** *(never run here)*: the desktop app needs the WebView2 runtime; SmartScreen warns about unsigned builds. The IPC pipe uses a protected ACL (current user and SYSTEM); this is compile-verified only.
- **Linux** *(daemon and CLI run in containers; no real desktop session)*: the desktop build needs WebKitGTK 4.1 and appindicator libraries; AppImage needs FUSE (or extraction).

## FAQ

Moved to [faq.md](faq.md): what Cirquora is, uniqueness guarantees, limits, backends, security and privacy, platforms and updates.

## Reporting a bug

Open an issue with: OS and version, `cirquora version` output, engine (Arti or C Tor), what you did, and the relevant lines from `cirquora logs` or the **Export diagnostics** bundle (review it first; it contains engine state, settings and recent events but no traffic or passwords). For security problems follow [SECURITY.md](../SECURITY.md) and do not file a public issue.
