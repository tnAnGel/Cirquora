# Local HTTP API (optional)

## Contents

- [Enabling it](#enabling-it)
- [Security properties](#security-properties)
- [Resources](#resources)
- [Examples](#examples-verified-against-the-daemon-mock-engine)
- [Exit IPs, uniqueness and rotation](#exit-ips-uniqueness-and-rotation)

Status: **partially implemented** behind the `http-api` cargo feature of `cirquora-daemon` (off in default builds; also off at runtime unless `api_enabled`). Implemented routes: `GET /v1/status`, `GET /v1/proxies`, `POST /v1/proxies/{id}/start`, `POST /v1/proxies/{id}/stop`, `POST /v1/proxies/{id}/rotate` (new exit IP for one endpoint), `GET|POST /v1/groups`, `GET /v1/stats/overview` and `GET /v1/stats/report?range=day|week|month|year|all[&exit_sort=..][&limit=N]` (read-only usage statistics, see [statistics](statistics.md); resetting and exporting are not exposed over HTTP), `GET /v1/system/status` (read-only whole-system mode status, see [system-mode](system-mode.md); connecting, disconnecting and the kill-switch switch are not exposed over HTTP), `GET /v1/geoip` (read-only status of the local GeoIP database: `state`, `version`, `build_epoch`, `source`, `last_checked`, `last_updated`, `error`, `waiting_for_tor`, `editions`); covered by the daemon's `http_api` tests (mock engine) and exercised by hand with `curl` for this page. Every other resource in the table below is **planned** and not served (the daemon answers 404; a wrong method on a served path answers 405). [openapi.yaml](openapi.yaml) (OpenAPI 3.1, validated with `openapi-spec-validator`) describes the intended full contract: each operation is tagged `x-status: implemented` or `planned`.

## Enabling it

1. Build the daemon with the feature: `cargo build --release -p cirquora-daemon --features http-api`. Release binaries and the default build do not include the API.
2. Turn it on in the stored settings and restart the daemon: `cirquora config set api_enabled true` (optionally `api_port`, default 17650).
3. Read the token from `<data_dir>/api-token` (generated on first start: 64 hex characters, mode 0600 on Unix, owner-only ACL on Windows) or set `CIRQUORA_API_TOKEN` (at least 16 characters; a shorter value is silently ignored) before starting the daemon. The daemon logs `local HTTP API enabled (loopback only)` with the address when it is up; a port that cannot be bound is a startup error.

The desktop shell does not start the HTTP API itself; the "Local HTTP API" switch in Settings -> Integrations only stores the flag read by a daemon built with `http-api`. The text in that screen about the token being shown once and kept in the keychain describes the intended design; the daemon currently uses the file or the environment variable as described here.

## Security properties

- **Disabled by default** (`api_enabled = false`).
- **Loopback only.** Binds to `127.0.0.1` (IPv4 only; `[::1]` is not listened on) on `api_port` (default 17650, at least 1024). A non-loopback bind is not supported.
- **Token authentication.** Every request needs `Authorization: Bearer <token>`. The token comes from `CIRQUORA_API_TOKEN` or is generated on first enablement into `<data_dir>/api-token` (file mode 0600 on Unix); keychain storage and rotation are planned, not implemented. Constant-time comparison.
- No CORS headers are sent; browser pages from other origins cannot read responses. Requests whose `Host` header is not `127.0.0.1:<port>`, `localhost:<port>` or `[::1]:<port>` are rejected with 403 before the token is looked at (DNS-rebinding defence); a `Host` without the port is rejected too.
- Request bodies are limited to 64 KiB (413) and validated with the same validators as IPC; unknown JSON fields are rejected.
- The GUI and CLI do not use this API; they use local IPC.
- No telemetry endpoints, no request logging of bodies.

## Resources

Planned unless listed as implemented above.

| Resource | Methods |
|---|---|
| `/v1/status` | GET engine and system status |
| `/v1/system/status` | GET whole-system mode status: `SystemStatus` object (**implemented**, read-only) |
| `/v1/proxies` | GET list, POST create |
| `/v1/proxies/{id}` | GET, PATCH, DELETE |
| `/v1/proxies/{id}/start`, `/stop`, `/restart` | POST |
| `/v1/proxies/{id}/rotate` | POST new exit IP for this endpoint only (**implemented**) |
| `/v1/groups` | GET, POST |
| `/v1/groups/{id}` | GET, PATCH, DELETE |
| `/v1/locations` | GET countries the backend can currently select |
| `/v1/activity` | GET bounded activity log (filters: level, component, since, limit) |
| `/v1/config/export` | GET versioned profile (no secrets) |
| `/v1/version` | GET |

Errors use a common body `{ "code": "<code>", "message": "..." }` with the HTTP status mapped from the code: 400 `invalid_config`, 404 `not_found`, 409 `port_in_use`, 422 `no_exit_for_policy`, 429 `limit_exceeded`, 504 `timeout`, 500 for every other code (for example `engine`, `storage`). Authentication failures use the same body: 401 with code `unauthorized` (missing or wrong token) and 403 with code `unauthorized` (bad `Host`). Two cases are not JSON-shaped: a request body that does not deserialize (wrong shape or an unknown field) is answered 422 with a plain-text message by the HTTP layer, and an oversized body 413.

Exit country and exit IP fields are observations and may be null.

## Examples (verified against the daemon, mock engine)

Output below was captured from a real daemon built with `--features mock-engine,http-api`, API on port 17655 (URLs below show the default 17650), three endpoints running. The `198.18.x.x` and `198.19.x.x` addresses are the mock engine's fake exits.

```console
$ TOKEN=$(cat "$DATA_DIR/api-token")
$ curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/status
{"active_connections":0,"endpoints":{"bootstrapping":0,"degraded":0,"failed":0,"healthy":3,"ready":0,"recovering":0,"starting":0,"stopped":0,"stopping":0},"engine":{"kind":"mock","percent":null,"reason":null,"state":"ready"}}
$ curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/proxies
[{"id":"p1","name":"pool-1","group":null,"listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5","state":"healthy","exit":{"country":"DE","ip":"198.18.63.108"},"exit_unique":true,"unique_exit":true,"ip_changed_at":1796328778,"last_check":1796328778,"latency_ms":0,"uptime_secs":10,"active_connections":0,"bytes_in":0,"bytes_out":0,"last_error":null}, ...]
$ curl -s -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/proxies/p1/rotate
{"proxy":{...,"exit":{"country":"DE","ip":"198.18.142.66"},"exit_unique":true,...},"rotation":{"attempts":1,"error":null,"new_ip":"198.18.142.66","ok":true,"old_ip":"198.18.63.108","pending":false,"unique":true}}
$ curl -s -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/proxies/p3/stop     # then .../start
{"id":"p3","name":"pool-3","state":"stopped",...}
$ curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/geoip
{"state":"missing","version":null,"build_epoch":null,"source":null,"last_checked":null,"last_updated":null,"error":null,"waiting_for_tor":false,"editions":[]}
$ curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/stats/overview
{"collecting":true,"since":1796330000,"totals":{"bytes_in":0,"bytes_out":0,"connections":0,"sessions":1,"engine_uptime_secs":0,"identity_changes":0,"probes_ok":6,"probes_failed":0,"exit_ips_seen":3,"countries_seen":3,"asns_seen":0,"duplicate_unresolved":0},"network":{"relays_known":null,"exit_relays_known":null,"exit_countries_known":null,"taken_at":null},"live_exit_ips":3}
$ curl -s -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"name":"api-g"}' http://127.0.0.1:17650/v1/groups
{"id":"f4c9f859-d0c7-4f64-b2c9-614587db0ba1","name":"api-g","proxy_count":0,"state_summary":{}}
$ curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:17650/v1/groups
[{"id":"f4c9f859-...","name":"api-g","proxy_count":0,"state_summary":{}}]
$ curl -s -o /dev/null -w "%{http_code}\n" http://127.0.0.1:17650/v1/status        # no token
401
$ curl -s -H "Authorization: Bearer $TOKEN" -H "Host: evil.com:17650" http://127.0.0.1:17650/v1/status
{"code":"unauthorized","message":"unexpected Host header"}                          # HTTP 403
$ curl -s -H "Authorization: Bearer $TOKEN" -X POST http://127.0.0.1:17650/v1/proxies/zz/start
{"code":"not_found","message":"not found: proxy zz"}                                 # HTTP 404
$ curl -s -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"name":""}' http://127.0.0.1:17650/v1/groups
{"code":"invalid_config","message":"invalid configuration: name must be 1-64 printable characters"}   # HTTP 400
```

`POST /v1/groups` takes `{"name": "..."}` (no other fields) and returns 201. `GET /v1/groups` items carry `proxy_count` and `state_summary` (counts per health state). `start` and `stop` answer 200 with the endpoint object once the operation finished (`start` waits until the endpoint is serving or failed); a freshly started endpoint is usually `ready` and becomes `healthy` after its first exit probe, and a stopped one keeps its last observed `exit`. Proxy objects are flat: `id`, `name`, `group`, `listen_ip`, `listen_port`, `protocol`, `state`, `exit` (`country`, `ip`), `latency_ms`, `uptime_secs`, `active_connections`, `bytes_in`, `bytes_out`, `last_error`, `last_check` and `ip_changed_at` (unix seconds), `exit_unique`, `unique_exit`. The list route ignores query parameters.

## Statistics

`GET /v1/stats/overview` returns the lifetime overview (`collecting`, `since`, `totals`, `network`, `live_exit_ips`); `GET /v1/stats/report?range=` returns everything the Statistics screen shows for a range (`day`, `week` (default), `month`, `year`, `all`), optionally `exit_sort` (`traffic`, `times_used`, `seconds_used`, `last_seen`) and `limit` (1-1000 top exit IPs, default 20). An unknown parameter or value answers 400 `invalid_config`. Both routes are read-only and need the bearer token like every other route; the heatmap is in UTC. Everything is measured and local: destinations and clients are never recorded (see [statistics](statistics.md)). The example output above is from the mock engine; `network` is all `null` when the engine cannot report consensus facts.

## Whole-system mode

`GET /v1/system/status` returns the measured `SystemStatus` of whole-system mode ([system-mode](system-mode.md)): `mode`, `state` (`{"state":"connected"}`, `{"state":"connecting","lanes_up":3,"lanes_total":12}`, `blocked`, ...), `protection` (`off`, `armed`, `blocking` with `since_ms`, `unavailable` with `reason`), `ip_protection_enabled`, `lanes_total`, `lanes_alive`, `lanes[]` (id, health state, measured exit, latency, flows, bytes, errors, `ip_changed_at`, `last_ok`, `duplicate_exit`), `exit_countries`, `median_latency_ms`, `active_flows`, `blocked_udp_packets`, `bytes_in`, `bytes_out`, `last_error`. A daemon without the helper or without whole-system mode answers a `disconnected` status. Read-only on purpose: the commands (`system_connect`, `system_disconnect`, `system_restore`, `system_set_protection`, `system_refresh_lanes`) and the events (`system`, `system_blocked`, topic `system`) are local IPC only, like the CLI and the desktop app use them.

## Exit IPs, uniqueness and rotation

Each proxy object also carries `ip_changed_at` (unix seconds), `exit_unique` and `unique_exit`:

- `exit_unique` is **measured**: `true` when no other serving endpoint currently has the same exit IP, `false` for a measured duplicate, `null` when unknown.
- `unique_exit` is the per-endpoint option (default on). Cirquora then enforces uniqueness itself, best effort: after an endpoint becomes ready it probes the exit IP, and if another serving endpoint shares it, only this endpoint's isolation key is rotated (new circuits) and the exit is probed again, up to a bounded number of attempts. If that fails the endpoint stays up but is marked `degraded` with `last_error` "could not obtain a unique exit IP (pool larger than available exits for policy?)". Tor does not guarantee distinct exits (exits are chosen bandwidth-weighted), so this is not a guarantee.

`POST /v1/proxies/{id}/rotate` returns `{ "proxy": <proxy>, "rotation": {ok, old_ip, new_ip, attempts, unique, pending, error} }` after the rotation converged (bounded wait of about 50 s; otherwise `pending: true` and it continues in the daemon). Unknown id: 404. Endpoint not running: HTTP 200 with `rotation.error = "endpoint is not running"` and `ok: false`.
