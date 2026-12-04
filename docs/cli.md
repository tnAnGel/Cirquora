# CLI reference

Binary: `cirquora` (`crates/cirquora-cli`). Status: implemented and covered by integration tests against the daemon library and binary on Unix (the test suite is gated to Unix; verified on macOS). Every command below was also run by hand against a real daemon built with the mock engine (fake exit IPs); the `rotate` example further down is from live Tor. The Windows named-pipe transport is untested. Flags and output may still change before the first release.

The CLI is a thin client of the daemon over local IPC ([design-notes.md](design-notes.md#ipc-and-daemon-model)); the desktop app uses the same commands. It does **not** start a daemon: run `cirquora-daemon` first (exit code 3 means none is reachable).

## Contents

- [Global flags](#global-flags) and [exit codes](#exit-codes)
- [Commands](#commands): status, list, start, stop, rotate, inspect, config, groups, logs, geoip, stats, system, daemon stop, version
- [Examples](#examples)
- [Safety behaviour](#safety-behaviour)

Creating or deleting individual endpoints is not a CLI command: create endpoints in the desktop UI (one by one, or N at once with **New group of proxies...**) or with `cirquora config import` (see [configuration](configuration.md#profiles) and [creating a pool](user-guide.md#creating-a-pool)).

## Global flags

| Flag | Meaning |
|---|---|
| `--json` | Machine-readable output on stdout (one JSON document per command). Errors go to stderr as JSON when set. |
| `--socket <path>` | Override the daemon socket/pipe path. Default: per-user runtime location. Also read from the `CIRQUORA_SOCKET` environment variable. |
| `--timeout <secs>` | Request timeout (default 10; 240 for `start`, 120 for `rotate`; `geoip update` and `daemon stop` have their own longer defaults, see below). |
| `--no-color` | Disable ANSI color. Also honors `NO_COLOR`. |
| `-q, --quiet` | Suppress non-essential output. |
| `-v, --verbose` | Increase client-side log verbosity (repeatable). |

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | Generic failure |
| 2 | Usage error (invalid arguments) |
| 3 | Daemon not running / cannot connect |
| 4 | Not found (proxy, group) |
| 5 | Invalid configuration |
| 6 | Port conflict |
| 7 | Limit exceeded |
| 8 | No exit available for geo policy |
| 9 | Timeout |
| 10 | Operation completed partially (batch commands; details in output) |
| 11 | `helper_missing`: the privileged network helper is not installed or not reachable (whole-system mode; nothing was changed) |
| 12 | `protection_unavailable`: the helper cannot install or verify the kill switch on this machine |
| 13 | `wrong_state`: the command does not fit the current state (connect while connected, refresh while disconnected, ...) |
| 14 | `unsupported`: whole-system mode is not compiled into this daemon |

Codes 4 to 9 correspond to `CirquoraError::code()` values (`not_found`, `invalid_config`, `port_in_use`, `limit_exceeded`, `no_exit_for_policy`, `timeout`).

## Commands

### `cirquora status`
Show daemon and engine state: engine kind, engine state (bootstrap percent), counts of endpoints by health state, active connections, aggregate throughput.
Exit 0 if the daemon answers (even if the engine failed); 3 otherwise. The text view names the C Tor engine `c-tor`; JSON and settings use `c_tor`. `--json` returns an object with `daemon_version`, `engine` (`kind`, `state` as an object such as `{"state":"ready"}`), `endpoints` (counts per health state plus `total`), `connections`, `traffic`.

### `cirquora list`
List proxy endpoints.
Flags: `--group <name|id>`, `--state <state>` (one of the nine health states; an unknown value exits 2), `--country <cc>`, `--sort <field>` (`id`, `name` (default), `status`, `group`, `port`, `country`, `latency`, `uptime`), `--no-header`.
Columns: id, status, name, group, local endpoint, exit country, exit IP, UNIQUE, latency, uptime. Unknown values print `-`, never a placeholder value. A stopped endpoint keeps showing its last observed exit until it is probed again, with UNIQUE `-`.
`UNIQUE` is **measured**: `unique` when no other serving endpoint currently has the same exit IP, `DUP` (red on a terminal) when at least one does, `-` when unknown. A note on stderr counts the duplicates. `--json` output carries `status.exit_unique` and `status.ip_changed_at` per endpoint.

### `cirquora start <target...>`
Start endpoints by id, unique id prefix or name, or `--group <g>` or `--all`; with none of these the command exits 2. If the engine is stopped it is started first (this is how a headless daemon gets going). Waits until the endpoint leaves Starting/Bootstrapping unless `--no-wait`. Output is one line per endpoint (`ok    pool-1 (127.0.0.1:10801) -> ready`). Exit 10 if some failed.

### `cirquora stop <target...>`
Stop endpoints (same selectors). Graceful by default; `--force` closes active connections immediately (draining is bounded by the daemon in any case). `--all` asks for confirmation; without a terminal it requires `-y/--yes` or exits 2.

### `cirquora rotate <target...>`
New identity: get a new exit IP for the given endpoints (ids, names, `--group <g>` or `--all`) while every other endpoint keeps its circuits. Each endpoint gets a fresh isolation identity and its exit is probed again; if the endpoint has `unique_exit` (the default) and another serving endpoint shares the new IP, it is rotated again, up to 8 attempts. The new IP is also made to differ from the old one (best effort). Existing connections keep their old circuit; new connections use the new one.
With `--all` / `--group` only serving endpoints are rotated; naming a stopped endpoint is an error. Flag: `--no-wait` (rotation continues in the daemon; results are reported `pending`).
Output: `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))` per endpoint (`..    <name>: rotating in the background` with `--no-wait`, `FAIL  <name>: <error>` on failure); `--json` prints `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}`. Exit 10 if some endpoints failed; a single failing endpoint exits 1 with its error, for example `could not obtain a unique exit IP (pool larger than available exits for policy?)`.
Uniqueness is enforced by Cirquora on a best-effort basis; Tor does not guarantee distinct exits (see [arti-backend-notes.md](arti-backend-notes.md)).

### `cirquora inspect <target>`
Show one endpoint in detail: configuration (resolved with group inheritance), state, last error, last check time, connections, traffic, observed exit info (marked as observation), whether that exit is unique in the pool, when the IP last changed, the effective rotation policy, recent events.
Flag: `--events <n>` (default 10).

### `cirquora config`
Subcommands:
- `config get [key]` / `config set <key> <value>`: application settings. Keys are the [settings](configuration.md#application-settings) names, nested with a dot (`limits.max_endpoints`). The value is parsed as JSON when possible, otherwise taken as a string; engine values are `arti`, `c_tor`, `mock`. Engine and listener-affecting changes take effect after the engine or daemon restarts.
- `config export [--format json|toml] [-o file]`: versioned profile export (no secrets).
- `config import <file> [--dry-run] [--replace]`: validates and, unless `--dry-run`, applies; migrates older `schema_version`s. Merges by default (entries with an existing id are reported as conflicts, nothing is changed and the exit code is 5); `--replace` replaces all endpoints, groups and geo profiles. Security-relevant settings inside an imported file are not applied and are listed on stderr; warnings are printed for non-loopback or auto-start endpoints.
- `config path`: print data and config directories and the socket path the CLI would use.
- `config validate <file>`.
Invalid input exits 5 and prints the validation errors.

### `cirquora groups`
- `groups list` (id, name, endpoints, serving)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]` (deleting keeps the endpoints, ungrouped; without a terminal `--yes` is required)
- `groups start <group>` / `groups stop <group>` (`nothing to start` / `nothing to stop` when the group has no matching endpoints)

### `cirquora logs`
Show the bounded activity log.
Flags: `--level <error|warn|info|debug>`, `--component <name>`, `--since <duration|timestamp>`, `-n, --lines <n>` (default 50), `-f, --follow`, `--grep <text>` (case-insensitive). `--since` accepts `30s`, `10m`, `2h`, `1d`, unix seconds or an RFC 3339 UTC timestamp.
Logs never contain user traffic, destinations or secrets; `--follow` runs until interrupted.

### `cirquora geoip`
Local GeoIP database (see [configuration](configuration.md#geoip-database)).
- `geoip status`: state (`missing`, `downloading`, `ready`, `updating`, `error`), build date, last check and last update, source (`tor` or `direct`), installed editions, last error. `--json` prints the `GeoipStatus` object.
- `geoip update [--no-wait]`: check for a newer database now and wait for the result (bounded by `--timeout`, default 600 s); `--no-wait` only triggers the check. If the wait is cut off by `--timeout` the command exits 1 ("timed out waiting for the GeoIP check") while the daemon keeps going. The app does this on its own; use it to force a check or in scripts. The mock engine has no network, so there the state stays `missing`.

### `cirquora stats`
Local usage statistics (measured only, never destinations or clients; see [statistics](statistics.md)).
- `stats [--range day|week|month|year|all] [--json]`: summary of the range (default `week`): traffic in/out, connections, distinct exit IPs seen and live now, countries and networks, identity changes, probe success, uniqueness rate, Tor client sessions and ready time, Tor network facts (or "no data from the engine"), the top 10 exit IPs by traffic and the countries. `--json` prints the full `StatsReport`.
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`: table of exit IPs (IP, country, network, times used, time held, in, out, last seen). `--limit` 1-1000 (default 20); `--search` matches an IP prefix, a country code, an ASN or an organization. `--json` prints `{"rows": [...], "total": n}`.
- `stats export [--format json|csv] [--out FILE]`: the exit-IP table as JSON or CSV on stdout, or in `FILE` (mode 0600). The daemon refuses exports above 48 MiB (use `stats exits --limit/--offset`).
- `stats reset [--yes]`: delete all statistics. Asks for confirmation on a terminal; without a terminal `--yes` is required (exit 2). Collection continues if it is enabled.

Collection and retention are settings: `cirquora config set stats.enabled false`, `cirquora config set stats.retention_days 90` (7-3650); changes apply immediately.

### `cirquora system`
Whole-system mode: all TCP traffic of this computer through Tor with the IP-exposure protection (kill switch). Guide: [system-mode.md](system-mode.md). Needs the privileged helper `cirquora-netd` for everything except `status`, `lanes` and `restore --dry-run`; without it `connect` exits 11 and changes nothing.

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`: connect the mode (default `whole-system`; the chosen mode is saved as `system.mode`, which the desktop app's one button and `auto_connect` reuse). `--lanes` must be 8-22 (a value outside the range, or not a number, exits 2 before any request; the daemon validates again, exit 5). `--no-protection` connects without the kill switch: your real IP is exposed if Tor fails; it needs confirmation (`--yes`, or exit 2 when not interactive) and is saved until `system protection on`. `--lanes` and `--no-protection` are stored in the settings. `--accept-incomplete-relay-list` WEAKENS the kill switch (needs confirmation like `--no-protection`): the C Tor engine cannot list every relay it will dial, so by default a protected connect with it is refused (`relay_list_incomplete`); the flag accepts a best-effort firewall permit for Tor's connections for this connect only (never saved). For `whole-system` the command waits (up to `--timeout`, default 180 s) until the state is `connected` or `degraded` and prints progress on stderr; `--no-wait` returns once the rules and the TUN are installed and measured. Exit 0 connected/degraded, 9 still connecting at the timeout (the network stays protected), 11/12/13 see the table above, 1 failed. `--mode proxy-pool` starts the engine and every configured endpoint (no helper involved).
- `system disconnect [--restore-network]`: block, tear down, disarm (reverse order). `--restore-network` also runs the stateless emergency restore. Proxy endpoints are not touched (use `stop --all`).
- `system status [--json]`: mode, state (`connected (12/12 lanes)`, `BLOCKED`, ...), protection (measured: `on (armed)`, `on (BLOCKING since ...)`, `OFF`, `UNAVAILABLE`), lanes alive, exit countries, median latency, flows, traffic, blocked UDP packets, last error. `--json` prints the `SystemStatus` object. Exit 0 whenever the daemon answers.
- `system lanes [--json]`: one line per lane (LANE, STATE, EXIT IP, CC, LATENCY, FLOWS, IN, OUT, IP AGE, DUP). Every value is measured; `-` when unknown; `DUP` marks an exit IP shared with another live lane. `--json` prints the array of lane objects. Empty (and a note) when not connected.
- `system refresh [<lane-id>...]`: new identity for the given lanes, all lanes when none are given. Exit 13 when not connected.
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`: emergency restore, removes every rule, route, TUN device and DNS override; idempotent. Asks for confirmation (non-interactive without `--yes`: exit 2). **Works without the daemon**: if the daemon is not running (or cannot reach its helper) the command runs the same code as the `cirquora-restore` binary directly and says so on stderr (needs administrator rights). `--dry-run` never contacts the daemon and changes nothing; it prints the commands that would run (`--platform` shows another platform's; only with `--dry-run`).
- `system protection on|off [--yes]`: switch the kill switch at runtime. `off` always needs confirmation (`--yes`, or exit 2 when not interactive) and is refused while the network is blocked because Tor is unhealthy (exit 13; use `system restore` if you need the network back).

### `cirquora daemon stop`
Ask the daemon to stop gracefully (IPC command `shutdown`): it stops all endpoints and the engine, releases ports and removes the socket. The CLI waits until the socket stops accepting connections (bounded by `--timeout`, default 30 s). Exit 3 if no daemon is running, 9 if the daemon accepted the request but is still running. Authorization is the socket's owner-only permission, like every other command. `--json` prints `{"stopped": true}`.

### `cirquora version`
Print client version, daemon version (if reachable), engine backend and version, build target. `--json` supported. Works without a daemon (exit 0; daemon fields absent).

## Examples

The `rotate` output below is real, from a pool on the live Tor network (Arti). The other outputs were produced by a daemon with the mock engine (fake `198.18.x.x` exits), which is why the latency is `0ms`:

```console
$ cirquora status
Engine:       mock (ready)
Endpoints:    3 total, 3 serving, 0 with problems
              healthy 3
...
$ cirquora list --country DE
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP         UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:10801  DE    198.18.63.108   unique  0ms      7s
$ cirquora rotate pool-1
ok    pool-1: 204.8.96.81 -> 147.90.235.20 (unique, 1 attempt(s))
$ cirquora rotate --all --no-wait
..    pool-1: rotating in the background
$ cirquora inspect pool-1 --events 5
$ cirquora logs -f --level warn
$ cirquora --json list | jq '.[].status.exit'
{ "country": "DE", "ip": "198.18.96.38" }
$ cirquora config export --format toml -o backup.toml
exported to backup.toml
$ cirquora config set unique_exit_default false
unique_exit_default updated
$ cirquora config import pool.json --dry-run
would apply: 3 added, 0 updated, 0 removed
$ cirquora daemon stop
daemon stopped
```

Whole-system mode (daemon with the mock engine and the mock helper, as in the tests; fake `198.18.x.x` exits):

```console
$ cirquora system connect --lanes 8
connecting (0/8 lanes up)
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
$ cirquora system lanes
LANE  STATE    EXIT IP        CC  LATENCY  FLOWS  IN      OUT     IP AGE  DUP
0     healthy  198.18.40.17   DE  0 ms     0      0 B     0 B     -       -
...
$ cirquora system restore --dry-run --platform linux
DRY RUN: nothing was changed. Commands that would run:
...
```

Scripting: with `--json` the exit code still carries the error class, so `cirquora rotate p1 || echo "rc=$?"` works (rotating a stopped endpoint exits 1 with `endpoint is not running`, an unknown name exits 4). A start of many endpoints returns exit 10 if only some of them started. `--json list` objects have the shape `{config, effective, status}`; the listen port is `.config.listen_port`.

## Safety behaviour

- Destructive commands prompt unless `--yes`; in non-interactive mode without `--yes` they fail with exit 2.
- Enabling non-loopback listening is not available via a single flag; it requires the explicit opt-in and auth fields defined in the config and prints a warning.
