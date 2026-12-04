# Configuration reference

Everything you can configure: application settings, endpoint and group fields, profiles, environment variables and daemon flags. Field names are the JSON/TOML names used in profiles, in `cirquora config get|set`, and on the IPC and HTTP interfaces.

## Contents

- [Where configuration is stored](#where-configuration-is-stored)
- [Application settings](#application-settings)
- [Whole-system mode settings](#whole-system-mode-settings)
- [Statistics settings](#statistics-settings)
- [GeoIP database](#geoip-database)
- [Resource limits](#resource-limits)
- [Endpoint fields](#endpoint-fields)
- [Group defaults and inheritance](#group-defaults-and-inheritance)
- [Geo policy and geo profiles](#geo-policy-and-geo-profiles)
- [Rotation policy](#rotation-policy)
- [Recovery settings](#recovery-settings)
- [Profiles](#profiles)
- [Updates (desktop app)](#updates-desktop-app)
- [Secrets](#secrets)
- [Environment variables](#environment-variables)
- [Daemon flags](#daemon-flags)
- [Validation rules](#validation-rules)

## Where configuration is stored

Settings, endpoints, groups and geo profiles live in the SQLite database `cirquora.db` in the data directory ([locations](getting-started.md#where-data-lives)). There is no hand-edited config file: change them in the UI, with `cirquora config set`, or by importing a profile. The desktop shell additionally keeps shell-only preferences in the same directory: `shell.json` (`{"close_to_tray": false}`; **Close to tray**, off by default) and `update.json` (update preferences, see [Updates](#updates-desktop-app)). They are not part of the settings table below and not exported with profiles.

## Application settings

`cirquora config get [key]` prints them; `config set <key> <value>` changes one (nested keys with a dot, e.g. `limits.max_endpoints`). Defaults are those of a fresh install.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | Interface language. |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | Interface theme. |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop: the app hosts the manager and closing it stops endpoints. Background: the app starts and uses `cirquora-daemon`; endpoints survive closing the window. Applies at the next app start. |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Tor backend. `c_tor` needs a separately installed `tor` (>= 0.4.7). `mock` is a fake engine for development and is only available in builds compiled with the `mock-engine` feature. Takes effect when the engine is (re)started. |
| `default_exit_country` | ISO 3166-1 alpha-2 or `null` | `null` | When a **new** endpoint has no geo policy of its own and no group geo default, this country is set as a non-strict allow list. |
| `unique_exit_default` | bool | `true` | Default of `unique_exit` for new endpoints. |
| `auto_reconnect` | bool | `true` | Stored and shown in Settings -> Health Monitoring. Endpoint recovery is actually governed by [recovery settings](#recovery-settings); this flag has no separate effect in the current code. |
| `dns_via_tor` | bool | `true` | Surfaced for transparency. Proxy endpoints always resolve names at the exit relay; there is no code path that resolves locally. Do not turn it off. |
| `health_interval_secs` | integer | `60` | Seconds between active exit probes of each endpoint. Valid 5-86400 (the UI offers 5-3600). |
| `notifications` | bool | `true` | Desktop notifications for engine and endpoint failures. |
| `start_minimized` | bool | `false` | Desktop app starts hidden (tray/taskbar). |
| `limits` | object | see below | [Resource limits](#resource-limits). |
| `api_enabled` | bool | `false` | Start the optional [HTTP API](api.md) (only in a daemon built with the `http-api` feature). |
| `api_port` | integer | `17650` | Loopback port of the HTTP API; at least 1024. |
| `telemetry` | bool | `false` | Always false; `true` is rejected. Cirquora has no telemetry. |
| `geoip_auto_update` | bool | `true` | Keep the [GeoIP database](#geoip-database) up to date automatically (check at start, then daily). |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | Download path of the GeoIP database. `direct` reveals your IP address to GitHub; never taken from an imported profile. |
| `geoip_asn` | bool | `true` | Also keep the ASN database (about 9 MB). |
| `geoip_city` | bool | `false` | Also keep the City database (about 50 MB). |
| `system` | object | see below | [Whole-system mode settings](#whole-system-mode-settings) (`system.mode`, `system.lanes`, ...). |
| `stats` | object | see below | [Statistics settings](#statistics-settings) (`stats.enabled`, `stats.retention_days`). |

`config set` stores a value as JSON when it parses as JSON, so `config set unique_exit_default false` is a boolean and `config set engine c_tor` a string.

## Whole-system mode settings

The `system` block of the settings ([guide](system-mode.md)). Print with `cirquora config get system`, change one field with `cirquora config set system.<field> <value>`, or use Settings -> Whole-system mode. Imported profiles never change these (the importer ignores the whole block). Everything is validated identically in the UI, CLI, IPC and the desktop shell; a value outside its range is rejected with `invalid_config` and nothing is saved.

| Key | Type | Default | Valid | Meaning |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | The last mode you connected. The Home button, `auto_connect` and `system_connect` without a mode reuse it. `cirquora system connect` stores it. |
| `system.ip_protection` | bool | `true` | | The kill switch. Turn it off with `cirquora system protection off` (needs confirmation), not by editing the setting while connected (refused). With it off, your real IP is exposed whenever Tor is down. |
| `system.lanes` | integer | `12` | **8-22** | Number of lanes (Tor identities). Applied live while connected (a new pool is swapped in without a gap). `connect --lanes N` stores it. |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | How new TCP connections choose a lane (sticky: the same destination keeps its lane). Live. |
| `system.lane_rotation_secs` | integer or `null` | `null` | at least 60 | Replace every lane's identity this often. Live. |
| `system.lan_exempt` | bool | `true` | | Private address ranges bypass Tor and the block (printers, NAS, the router). Next connect. |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | IPv6 is blocked, or routed into the tunnel. Next connect. `route` has not been run live on any platform. |
| `system.udp` | `"block"` | `"block"` | only `block` | Tor cannot carry UDP; it is dropped and counted. |
| `system.exit_countries` | list of ISO codes | `[]` | at most 64 | Allow list of exit countries for every lane. Next connect. |
| `system.auto_connect` | bool | `false` | | Reconnect whole-system mode when the daemon starts if it was the last mode connected. Never uses `--accept-incomplete-relay-list`. |

Helper location: `CIRQUORA_NETD_SOCKET` (environment variable) overrides the default socket of the helper (`/run/cirquora-netd/netd.sock` on Linux, `/var/run/cirquora-netd/netd.sock` on macOS, `\\.\pipe\cirquora-netd` on Windows); `CIRQUORA_NETD_STATE_DIR` overrides the helper's state directory (Linux, default `/var/lib/cirquora-netd`). The helper reads its own root-owned file `netd.json` (written by the installers: `reconcile_secs`, `engine_uids`, ...); it is not part of the application settings and not exported ([system-mode-install.md](system-mode-install.md)).

## Statistics settings

The `stats` block ([statistics](statistics.md)). Changes apply immediately.

| Key | Type | Default | Valid | Meaning |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | Record statistics locally. Turning it off stops recording at once; existing data stays until you clear it (`cirquora stats reset --yes`, or the settings block at the bottom of the Statistics screen). |
| `stats.retention_days` | integer | `365` | 7-3650 | How long data is kept. Older rows are deleted at start, once a day and right away when you shorten the period. |

Statistics live in the same `cirquora.db`. They never contain destinations, ports or client addresses.

## GeoIP database

Exit IPs are resolved to country, network (ASN) and city **locally** with the MaxMind GeoLite2 databases; no lookup service is contacted. You never have to manage them: they are downloaded on first launch and updated automatically ([design-notes.md](design-notes.md#geoip-database)).

* Location: `<data dir>/geoip/` with `GeoLite2-Country.mmdb`, optional `GeoLite2-ASN.mmdb` and `GeoLite2-City.mmdb`, a `.prev` copy of the previous file of each (fallback), and `meta.json` (ETag per file, build dates, last check, last update, source). Delete the directory to force a clean re-download.
* Source: `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>` (a mirror of MaxMind GeoLite2). Version check is a conditional request (`If-None-Match` with the stored ETag); a `304` costs a few hundred bytes.
* Schedule: first check about 5 seconds after start (waits until the Tor client is ready; the client is started on demand unless you stopped it), then every 24 hours with jitter; failures retry with backoff (5 minutes up to 6 hours). `cirquora geoip update` or **Check now** in Settings checks immediately.
* Path: through the Tor client by default (isolation key `sys:geoip`). `geoip_update_via: direct` downloads from this computer and shows GitHub your IP address.
* Safety: every file is size-limited, validated (real mmdb, right edition, plausible build date, full integrity walk, not older than the installed one) and swapped in atomically; a bad download never replaces a good database.
* Attribution: this product includes GeoLite2 data created by MaxMind, available from <https://www.maxmind.com> (GeoLite2 EULA, CC BY-SA 4.0). The databases are not bundled; they are downloaded at runtime.

## Resource limits

Enforced by the manager and the proxy layer. `cirquora config set limits.<name> <n>`.

| Key | Default | Valid | Meaning |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | Creating more fails with `limit_exceeded`. |
| `max_connections_total` | 8192 | >= 1 | Concurrent client connections across all endpoints; beyond it new connections are refused. |
| `max_connections_per_endpoint` | 512 | >= 1 | Concurrent connections per endpoint. |
| `max_parallel_health_checks` | 4 | >= 1 | Concurrent exit probes. |
| `max_parallel_starts` | 16 | >= 1 | Endpoints starting at the same time (`start --all`). |
| `event_queue_capacity` | 1024 | 16-1000000 | Bounded event queue; overflow is reported to subscribers as a lagged event. |
| `log_retention_rows` | 10000 | 100-1000000 | Activity-log rows kept in the database. |

The operating system's open-file limit also bounds the pool, see [troubleshooting](troubleshooting.md#too-many-open-files-emfile-with-large-pools).

## Endpoint fields

One entry of `proxies` in a profile (`ProxyConfig`).

| Field | Type | Default | Meaning |
|---|---|---|---|
| `id` | string | (required in profiles) | Stable identifier; any unique string (the UI generates UUIDs). CLI commands accept an id, a unique id prefix, or the name. |
| `name` | string | (required) | 1-64 printable characters, no control characters. |
| `group` | group id or `null` | `null` | Group the endpoint belongs to. |
| `listen_ip` | IP address | `127.0.0.1` in the UI | Listen address. Loopback unless `allow_external`. |
| `listen_port` | integer | (required) | 1024-65535. Must be unique per address; a wildcard address conflicts with every address on that port. |
| `protocol` | `"socks5"` \| `"http_connect"` | (required) | SOCKS5 (CONNECT only; no UDP, no BIND) or HTTP CONNECT. |
| `overrides` | object | `{}` | Per-endpoint overrides of group defaults: `geo`, `recovery`, `rotation`, `unique_exit`. See [inheritance](#group-defaults-and-inheritance). |
| `allow_external` | bool | `false` | Explicit opt-in for a non-loopback `listen_ip`. Requires `auth`. |
| `auth` | `{username, secret_ref}` or `null` | `null` | Username/password for the listener. Only a **reference** to the password is stored, see [Secrets](#secrets). |
| `auto_start` | bool | `false` | Start together with the engine. |
| `unique_exit` | bool | `true` | Enforce best-effort unique exit IPs for this endpoint. |
| `rotation` | rotation policy or `null` | `null` | Automatic or sticky rotation; `null` inherits the group default (else on demand only). |

## Group defaults and inheritance

A group (`groups` in a profile) has `id`, `name` (1-64 chars) and `defaults`: `geo`, `recovery`, `rotation`, `unique_exit`. For an endpoint the effective value is: the endpoint's own value if set, else the group's, else the application default (no geo restriction, default recovery settings, on-demand rotation). `unique_exit` on a group is only a **suggestion** used to pre-fill new endpoints in the UI; the flag that counts is the one on each endpoint. `cirquora inspect` shows the resolved values.

## Geo policy and geo profiles

| Field | Meaning |
|---|---|
| `allow` | Allowed exit countries (ISO alpha-2, stored upper case). Empty = any. |
| `exclude` | Excluded exit countries. |
| `strict` | `true`: fail (`no_exit_for_policy`) when no exit matches; never relax. `false`: the engine may use another exit and logs a warning. |

A country cannot be in both lists. A **geo profile** (`geo_profiles` in a profile) is `{id, name, policy}`: a saved policy that the UI copies onto endpoints or groups. Backend support differs (README [comparison](../README.md#arti-vs-c-tor)).

## Rotation policy

| Field | Meaning |
|---|---|
| `interval_secs` | New IP automatically every N seconds; 30-604800; `null` = on demand. |
| `sticky` | Never rotate automatically and never yield in a uniqueness conflict. Cannot be combined with `interval_secs`. |

## Recovery settings

| Field | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Automatic recovery of a degraded or failed endpoint. |
| `max_attempts` | 5 | Consecutive attempts before the endpoint stays `failed` (circuit breaker). UI: 1-100. |
| `base_backoff_ms` | 1000 | Initial exponential backoff (with jitter). UI: at least 100. |
| `max_backoff_ms` | 60000 | Backoff cap; at least the initial value. |
| `auto_recover` | `true` | Auto-recover after failure (UI: "Auto-recover after failure"). While you want the endpoint running, an endpoint that ends up `failed` (attempts exhausted, listener or engine error) is restarted again, every 30-60 s (jittered), without ever giving up. Documents stored before this field existed load with it on. |

### Auto-recover

Cirquora tracks two things separately: the **desired state** (running, because you started it, or stopped) and the **observed state** (`healthy`, `failed`, ...). Auto-recover only acts when the desired state is *running* and the observed state is `failed`. It never fights you: **stop** (single, group, **Stop all**), stopping the Tor client, deleting the endpoint, and shutting the app or daemon down all set the desired state to stopped, cancel a planned attempt and are never treated as failures. Failure signals that arrive while an endpoint is stopped are ignored. The desired state is not persisted across a daemon restart: after a restart only endpoints with `auto_start` come up, everything else starts stopped and stays so. Rotation (**New IP**), **Restart** and unique-exit enforcement are not failures either.

Sequence: the fast attempts governed by `enabled`, `max_attempts` and the backoff fields come first; when they are used up the endpoint becomes `failed` and, with `auto_recover` on, one more restart is tried after 30-60 s, then again after another 30-60 s, and so on. A **Start** from you resets everything (fast attempts again) and cancels the wait; sustained health (60 s) also resets the counters. `ProxyStatus.next_retry_at` (Unix seconds; shown in the UI as "next attempt in N s" and by `cirquora inspect`) is set while a restart is planned, and the activity log records `auto-recover: restarting the failed endpoint` and `auto-recovered: the endpoint is serving again`. The switch can be changed while the endpoint is running or failed and takes effect at once. Like the other recovery fields it is inherited from the group unless the endpoint has its own `recovery` block (the UI writes one only when the value differs from the inherited one).

## Profiles

A profile is the portable, versioned document for backup and bulk creation. Formats: JSON or TOML.

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version` is required; older versions are migrated on import.
- Export: `cirquora config export [--format json|toml] [-o file]`, or Settings -> Advanced. Exports contain **no secrets**.
- Import: `cirquora config validate <file>`, `config import <file> [--dry-run] [--replace]`, or Settings -> Advanced -> Import (limit 8 MB in the UI). Validation covers every entry; nothing is applied if anything is invalid. Merging reports id conflicts; `--replace` replaces all endpoints, groups and geo profiles.
- Security-relevant **settings** inside an imported file (`engine`, `api_enabled`, `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `system`) are never applied; the importer lists them. Imported endpoints that bind outside loopback or auto-start generate warnings.
- `settings` in the example is a placeholder: leave the key out or give a complete settings object (`cirquora config export` shows the shape). Endpoints and groups of the shape shown were verified by importing them into a running daemon.

## Updates (desktop app)

The desktop shell contains a signed updater (Settings -> About -> Updates: current version, **Check now**, **Check for updates automatically**, **Update channel** Stable or Beta). Preferences are stored in `update.json` (`auto_check`, default `true`; `channel`, default `stable`). It checks 45 seconds after start and then every 24 hours, only offers strictly newer versions (the stable channel never offers pre-releases), verifies a minisign signature against the public key built into the app, and installs only after you press **Install update** (the database is backed up first as `cirquora.db.pre-update-<version>`). **Status:** the code is in the tree, but the signing key and the first release do not exist yet, so a build without a real public key reports "Updates are not available in this build" and makes no network request; this is inactive until signing keys are configured, planned with the first release ([updater.md](updater.md)). The daemon and CLI never check for updates.

## Secrets

Endpoint passwords (for `auth`) are never written to the database, profiles, logs or diagnostics. `auth.secret_ref` is a name used to look the password up:

1. **OS keychain**, service name `dev.cirquora.app`, account = `secret_ref` (macOS Keychain, Windows Credential Manager, Secret Service on Linux). The desktop app writes it when you save an endpoint with credentials.
2. **Environment variable** `CIRQUORA_SECRET_<REF>` for headless daemons: `<REF>` is `secret_ref` upper-cased with every non-alphanumeric character replaced by `_` (`pool-1` becomes `CIRQUORA_SECRET_POOL_1`). The daemon tries the keychain first, then the environment.

On Linux without a Secret Service (headless servers, minimal desktops) the keychain is unavailable; use the environment variable. See [troubleshooting](troubleshooting.md#keychain-errors-on-linux).

## Environment variables

| Variable | Used by | Meaning |
|---|---|---|
| `CIRQUORA_DATA_DIR` | daemon, CLI, desktop | Data directory (default per OS). |
| `CIRQUORA_SOCKET` | daemon, CLI, desktop (flag `--socket` wins) | IPC socket path or Windows pipe name. The directory must be owned by you with mode 0700; the path must be shorter than the OS socket-path limit (about 104 characters on macOS, 108 on Linux). |
| `CIRQUORA_ENGINE` | desktop shell | Development override: `arti`, `ctor` or `mock` (`mock` needs a build with the `mock-engine` feature). |
| `CIRQUORA_TRAY` | desktop shell | `1` or `0` forces the "tray icon is visible" assumption used by **Close to tray** on Linux (otherwise guessed from `XDG_CURRENT_DESKTOP`). |
| `CIRQUORA_DAEMON_BIN` | desktop shell | Path of the `cirquora-daemon` binary to spawn in background mode. |
| `CIRQUORA_TOR_BIN` | C Tor backend | Path of the `tor` binary (otherwise `PATH`). Must be an absolute path to a non-world-writable executable. |
| `CIRQUORA_API_TOKEN` | daemon with `http-api` | Bearer token (at least 16 characters) instead of `<data_dir>/api-token`. A shorter value is silently ignored and the token file is used. |
| `CIRQUORA_UPDATE_ENDPOINT` | desktop shell | Overrides the update manifest URL (https only); see [Updates](#updates-desktop-app). |
| `CIRQUORA_NETD_SOCKET` | daemon, CLI, desktop shell | Socket (Windows: pipe) of the privileged helper `cirquora-netd`; see [whole-system settings](#whole-system-mode-settings). |
| `CIRQUORA_NETD_STATE_DIR` | helper (Linux) | State directory of the helper (plan, epoch, markers). |
| `CIRQUORA_SECRET_<REF>` | daemon | Listener password, see [Secrets](#secrets). |
| `RUST_LOG` | daemon | Log filter (overrides `--log`). |
| `NO_COLOR` | CLI | Disable colors. |

## Daemon flags

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]` (`--log` takes RUST_LOG syntax, default `info`). Without `--engine` the daemon uses the engine in the stored settings. Note the spelling: the flag value is `ctor`, while the stored setting value is `c_tor`. `--engine mock` exists only in builds with the `mock-engine` feature. `--tor-bin` (or `CIRQUORA_TOR_BIN`, then `PATH`) names the `tor` binary for C Tor; it is deliberately not a stored setting. The daemon runs in the foreground; stop it with `cirquora daemon stop`, SIGTERM or Ctrl-C. On Unix at startup it raises its open-file soft limit toward the hard limit (capped at 65535) and refuses to start with a clear message if `limits.max_endpoints` cannot fit.

## Validation rules

Applied identically at every boundary (UI, CLI, IPC, import, API):

- Name: 1-64 printable characters.
- Port: 1024-65535 (privileged ports are rejected), no two endpoints on the same address and port.
- Non-loopback `listen_ip` requires `allow_external: true` and `auth`.
- Rotation interval 30-604800 s, not together with `sticky`.
- Country codes are two ASCII letters; a country cannot be both allowed and excluded.
- Whole-system settings: lanes 8-22, rotation at least 60 s, at most 64 exit countries, `udp` only `block`.
- Statistics: `stats.retention_days` 7-3650.
- Settings: `language` is `en` or `ru`; `health_interval_secs` 5-86400; `api_port` >= 1024; `telemetry` must be false; limits within the ranges above.
