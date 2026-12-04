# Statistics

Cirquora keeps a small local record of how you used Tor: which exit IP addresses it found and used, how much traffic went through the program and through which exit, and how often identities changed. It is shown on the **Statistics** screen of the app and through `cirquora stats` ([CLI](cli.md#cirquora-stats)). Nothing ever leaves your machine.

This page describes the feature from the user side.

## What is collected

Only facts that were measured:

- **Exit IP addresses of Tor**, found by the periodic exit probes of your endpoints, with country, network (ASN and organization) and city from the local GeoIP database. For each exit: first and last time seen, how many times an endpoint landed on it, how long an endpoint held it, bytes in/out and connections attributed to it.
- **Traffic**: bytes in and out and the number of client connections, per hour, per endpoint and per exit IP.
- **Identity changes**: every time an endpoint's exit changed or its identity was rotated ("New IP", automatic rotation, replacement of a duplicate exit, a natural circuit change seen by a probe).
- **Probe results**: successes, failures and latency tiers (up to 350 ms, up to 800 ms, slower).
- **Tor client**: how many times it became ready and for how many seconds it was ready.
- **Duplicates**: how many unique-exit searches ended with a duplicate exit left unresolved.
- **Tor network facts**, only when the engine can tell: relays and exit relays in the current consensus. Otherwise the screen says "no data".

## What is never collected

- Destinations: no domains, URLs or IP addresses of the sites you visit, and no ports.
- Clients: no addresses of the programs or devices that use your proxy.
- Content of traffic.
- Anything about the user, the machine or the network outside Tor's exit addresses.

The database has no column for any of these and no API accepts them. The test suite checks the database file, the exports, the reports and the activity log for the destination and client addresses of real test traffic.

## How traffic is attributed to an exit IP

Tor does not tell Cirquora which exit relay each individual connection used. Cirquora therefore attributes the bytes of an endpoint to **the exit IP that endpoint had at its last successful probe** (the probe uses the same isolation key as the endpoint's traffic, so it measures the same circuits). Treat per-IP traffic as "approximately attributed to the last measured exit":

- Right before an endpoint's exit changes, the bytes moved so far are handed over, so they stay with the old exit.
- Circuits can change between two probes; the bytes of that gap go to the exit measured last.
- Bytes of an endpoint that has no measured exit yet (for example right after a start, before the first probe) are counted in the totals and in a separate *unattributed* counter. The per-IP sums therefore equal the total minus exactly that amount; nothing is guessed.
- The totals are exact: they equal the counters of the endpoints. The few bytes of the daemon's own local liveness check on an endpoint are included in the byte totals (about five bytes per check), but not in the connection count, which counts client connections only.

"Exit IPs found" is the number of **distinct exit IPs observed by probes**. The number of relays and exit relays in the current consensus is shown next to it as background information when the engine provides it.

## Controls

At the bottom of the **Statistics** screen (or with `cirquora config set`):

| Setting | Default | Meaning |
|---|---|---|
| `stats.enabled` | on | Collect statistics locally. Turning it off stops recording immediately; existing data stays until you clear it. |
| `stats.retention_days` | 365 | How long data is kept (7 to 3650 days). Older rows are deleted automatically (at start, once a day and right away when you shorten the period). |

- **Export** (JSON or CSV): the exit-IP table, `cirquora stats export --format csv --out exits.csv`. CSV cells that could be interpreted as spreadsheet formulas are neutralized.
- **Clear statistics**: deletes everything (`cirquora stats reset --yes`). The database size is bounded by the retention period and by hard row caps, whatever the traffic.

## For integrators

Statistics are aggregated (hourly and daily rows), not events. The daemon writes them in batches without touching the traffic path.

- IPC commands (see `crates/cirquora-ipc/src/proto.rs`): `stats_report {range, exit_sort, limit, tz_offset_minutes}`, `stats_overview`, `stats_exit_ips {sort, limit, offset, search}` (answers `{rows, total}`), `stats_export {format}` (answers `{format, text}`; the daemon refuses exports above 48 MiB), `stats_reset`. Event topic `stats`: `stats_updated`, at most once per 5 s and only when something was recorded.
- Desktop app commands: `stats_report`, `stats_overview`, `stats_exit_ips` (rows only), `stats_export` (text), `stats_reset`; event `cirquora://stats-updated`.
- HTTP API (read-only): `GET /v1/stats/overview`, `GET /v1/stats/report?range=` ([API](api.md#statistics)).
- Time ranges: day (hourly buckets), week (6 hours), month (daily), year (weekly), all (calendar months). The heatmap uses the viewer's UTC offset (`tz_offset_minutes`; UTC over HTTP).
- Sources of events are endpoint ids and, for system mode, `lane:N`; all of them go through the daemon's single recorder (`Manager::stats_recorder()`).
