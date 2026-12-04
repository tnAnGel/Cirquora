# Performance methodology

Status: **first mock-backend measurements taken** (see Results: hardware, commit and run parameters are recorded there). These numbers measure Cirquora's own overhead only. **No Tor-network throughput or latency has been measured**; do not quote the figures below as Tor performance. Multi-hour soak runs and the 10-minute idle window of the methodology have not been run yet.

## Goals of the benchmarks

1. Find the practical ceiling of logical endpoints on given hardware, with the shared Tor client abstraction ([design notes](design-notes.md#one-engine-trait-shared-by-all-endpoints)).
2. Detect leaks (memory, file descriptors, tasks) over time.
3. Keep UI update cost bounded.

1000 logical endpoints is a configuration target, not a promise of 1000 independent circuits or unique IPs.

## Rules

- Main scale runs use the **mock backend** or an isolated local test network (e.g. a private Tor test network, if set up). Do not load the public Tor network. Live-network runs, if any, are small, rate limited, and reported separately.
- Local echo/HTTP servers are the destinations.
- Each run records: commit hash, build profile, OS and version, CPU model and core count, RAM, Rust version, backend and version, configuration (limits), and run date.
- Warm-up phase is discarded. Each scenario is repeated at least 5 times; report median and spread (min/max), not a single run.
- The benchmark harness lives under `benchmarks/` (standalone crate, not a workspace member) and is reproducible by one command: `cd benchmarks && cargo run --release -- run` (writes `benchmarks/results/bench-<date>-<commit>.{json,md}`). Each (N, repeat) runs in a fresh child process so RSS/FD numbers are not polluted by earlier runs.

## Scenarios

For each endpoint count N in {10, 50, 100, 250, 500, 1000}:

| Scenario | Description | Measured |
|---|---|---|
| Startup | Time to start N endpoints (bounded by `max_parallel_starts`) until all listeners are bound | time, peak RSS |
| Idle | N endpoints running, no traffic, health monitoring on, 10 minutes | RSS, FDs, threads, CPU % |
| Steady load | Fixed number of concurrent streams through the endpoints, fixed payload | throughput, connect latency p50/p95/p99, CPU %, RSS |
| Churn | Rapid connect/disconnect | FD count over time, error rate |
| Overload | Connections beyond limits | Rejection behaviour, latency of other endpoints, no crash |
| Failure | Failing one or many endpoints via mock | Recovery time, impact on healthy endpoints |
| Shutdown | Graceful stop with active streams | Time to exit, leaked tasks/FDs |
| UI update | Aggregated update rate to the UI with N rows | Updates per second, frame time |

Soak: at least one multi-hour run per release candidate (duration set when the harness exists) checking FD and RSS growth.

## Results

**These are mock-backend numbers. They measure Cirquora's own overhead (manager, listeners, health supervisors, metrics, SOCKS5 relay) and say nothing about Tor network performance.**

| Item | Value |
|---|---|
| Date (UTC) | 2026-12-02 |
| Commit | `8d0e255` (HEAD at run time; the working tree was dirty, recorded as `tree_dirty: true` in the raw JSON, so the numbers are not from a pristine checkout) |
| Build | `cargo build --release` of `benchmarks/` (standalone crate profile: opt-level 3, no LTO) |
| OS | macOS 15.7.7 (Darwin 24.6.0) |
| CPU / RAM | Apple M3 Max, 16 cores, 48 GiB |
| Rust | rustc 1.99.0 |
| Backend | `MockEngine` (in-process, 5 ms bootstrap, loopback echo upstream), health monitoring ON with default intervals, default limits (`max_parallel_starts` 16, 8192 connections total, 512 per endpoint) |
| Runs | 5 per N, each in a fresh process; cells are **median (min-max)** |
| Not as in methodology | Idle window is 10 s (methodology: 10 min). Load phases last 3 s (steady) / 8 s (churn). Shutdown includes the 1 s drain grace the harness configures (`proxy_shutdown_grace`) because 40-200 idle client streams are open. Load generator and echo server live in the same process as the manager (RSS/FD include their sockets only during load phases; idle numbers are taken before any client exists). |

### Summary table

| N endpoints | Startup (start-all, ms) | Idle RSS (MiB) | Idle FDs | Idle CPU (% of one core) | Steady throughput (echo MiB/s, 64 streams x 16 KiB) | Connect p95 (ms) | Shutdown (ms) |
|---|---|---|---|---|---|---|---|
| 10 | 7 (7-7) | 9.1 (9.1-9.2) | 25 | 0.10 (0.09-0.13) | 1141 (751-1226) | 10.17 (3.41-10.77) | 1112 (1109-1276) |
| 50 | 8 (7-10) | 10.4 (7.9-10.5) | 65 | 0.29 (0.24-0.38) | 1106 (1078-1283) | 2.85 (2.08-6.27) | 1120 (1107-1281) |
| 100 | 9 (8-11) | 12.0 (11.9-12.2) | 115 | 0.47 (0.31-0.77) | 1029 (840-1192) | 3.93 (3.00-8.81) | 1215 (1128-1250) |
| 250 | 11 (11-12) | 19.0 (17.9-20.1) | 265 | 0.97 (0.92-1.37) | 958 (942-991) | 2.46 (2.13-3.71) | 1226 (1114-1334) |
| 500 | 15 (15-17) | 30.2 (20.7-30.5) | 515 | 2.13 (1.55-3.01) | 982 (964-1115) | 2.27 (2.09-3.07) | 1141 (1110-1319) |
| 1000 | 27 (26-29) | 47.6 (39.5-52.2) | 1015 | 2.84 (2.68-3.24) | 978 (930-1103) | 2.45 (1.97-3.23) | 1109 (1109-1214) |

Startup is the time for `Manager::start_many` to return with every endpoint serving (mock bootstrap 5 ms, bounded by `max_parallel_starts`); creating the N endpoints beforehand (one SQLite write each) took 2 / 18 / 30 / 158 / 509 / 1936 ms for N = 10 / 50 / 100 / 250 / 500 / 1000. Idle FDs = one listener per endpoint plus about 15 baseline; threads were constant at 19; alive tokio tasks were 2 per endpoint plus 8 (28 ... 2008). Connect p95 = TCP connect + SOCKS5 handshake + upstream dial, measured in a bounded 2000-connection burst with 32 concurrent openers (a larger burst measures the OS ephemeral-port pool, not Cirquora).

### Traffic, open rate, UI events, leaks (medians)

| N | Echo exchange RTT p50 / p95 / p99 (ms) | Steady CPU (% of one core) | Connection opens/s (2000-conn burst) | Connect p50 / p99 (ms) | Errors | Status batches/s under churn (mean) | Min gap between batches (ms) | Lagged events | FD leak after shutdown | Task leak | Ports released |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 0.82 / 1.42 / 2.57 | 399 | 11359 | 1.09 / 33.80 | 0 | 3.62 | 248 | 0 | 0 | 0 | yes |
| 50 | 0.87 / 1.16 / 1.44 | 529 | 16611 | 1.68 / 4.70 | 0 | 4.00 | 248 | 0 | 0 | 0 | yes |
| 100 | 0.96 / 1.60 / 2.67 | 383 | 12753 | 1.48 / 32.30 | 0 | 4.00 | 247 | 0 | 0 | 0 | yes |
| 250 | 0.99 / 1.51 / 1.91 | 424 | 16647 | 1.77 / 3.73 | 0 | 4.00 | 249 | 0 | 0 | 0 | yes |
| 500 | 0.99 / 1.38 / 1.66 | 469 | 16829 | 1.82 / 2.88 | 0 | 4.00 | 249 | 0 | 0 | 0 | yes |
| 1000 | 0.99 / 1.38 / 1.66 | 458 | 15001 | 2.08 / 2.63 | 0 | 4.00 | 248 | 0 | 0 | 0 | yes |

"Steady CPU" counts the load generator and echo server too (same process), so it is an upper bound for Cirquora. The churn phase runs 32 connection-churn clients plus continuous stop/start cycling of endpoints for 8 s; the UI-event subscriber saw 4.00 batches/s (mean) at every N from 50 up, with a minimum gap of 242-249 ms, i.e. the 4 Hz cap holds on average. Because gaps are a few ms under 250 ms, an individual 1 s window can contain 5 batches (the recorded `max_batches_in_any_1s` is 5; not a rate violation, see Findings). FD and task counts after `shutdown()` with live client streams returned exactly to the pre-start baseline in all 30 runs, and every sampled listening port was released.

### Resource limits (max_endpoints 50, per-endpoint 32, global 64; one run)

| Check | Observed |
|---|---|
| Creating endpoints beyond `max_endpoints` | 50 created, 10 refused with `limit_exceeded` |
| 100 connections to one endpoint (cap 32) | 32 established, 68 refused, `active_connections` reported 32 |
| 3000 further connection attempts against the saturated endpoint | 3000 refused, 0 accepted; FDs 18 -> 146 while 64 held + client sockets open, back to 18 after release; RSS 11.0 -> 13.9 MiB |
| Established stream RTT p99 while being flooded | 0.71 ms before, 3.17 ms during |
| Global cap (64): second endpoint after the first holds 32 | 32 more accepted, 8 refused; a third endpoint got 0 of 5 (global exhausted); total reported 64 |
| After releasing everything | active 0, a new connection succeeded without restart |

### Data-plane micro profile at 1000 endpoints (W19, 2026-12-03, measured; loaded shared machine, single runs unless noted)

`cirquora-bench worker --scenario micro --n 1000` (bare `ProxyServer`s on `MockEngine`, no Manager/health/storage) and `--scenario publisher --n 1000`:

| Item | Before | After |
|---|---|---|
| Per listener: RSS / fds / tasks | 2.7-2.8 KiB / 1 / 1 (no extra fds or tasks) | unchanged |
| Idle CPU, 1000 bare listeners (5 s) | 0.001 % of one core | unchanged |
| RSS per held connection (in-process, includes bench client + echo + mock stream) | 100.6 KiB | 72.6 KiB (relay buffers now adaptive 2 KiB -> 16 KiB) |
| Tasks / fds per held connection (in-process) | 2 / 4 | unchanged |
| Ports rebindable right after shutdown (1000 of 1000, live connection open) | yes | yes |
| Publisher tick, 1000 idle endpoints | about 390 us (full snapshot + diff; same as the one-change tick) | 0.004 us (O(1) change-stamp fast path) |
| Publisher tick with one changed endpoint | 387 us | 387 us (snapshot itself is 162 us) |
| Full-Manager idle CPU, N=1000, 20 s window (3 runs each, median) | 2.59 % | 2.16 % |
| Full-Manager idle CPU after a 60 s warm-up (1 run) | n/a | 1.51 % |

The remaining idle CPU of the full stack is not in the proxy or metrics layers: a `sample` of the worker shows threads parked, with the active stacks in health probes (socket/connect/send) and in `cirquora_daemon::pool::ExitPool::uniqueness` (an O(N) scan over all endpoints per probe) plus `Endpoint::snapshot`, all in `cirquora-daemon`.

### Findings from the benchmark and end-to-end work

0. **Relay never flushed (fixed; found by the live smoke, invisible to every mock test).** Arti's `DataStream` buffers writes until `flush()`; `crates/cirquora-proxy/src/relay.rs` (`pump`) and the HTTP-CONNECT leftover write in `http.rs` only called `write_all`, so through the real Tor engine the endpoints reported healthy (the exit probe flushes) but proxied TLS/HTTP requests hung (`curl: SSL_ERROR_SYSCALL`, empty reply). Fix applied (two lines): `w.flush().await?` after each `write_all` in `pump`, and `|| up.flush().await.is_err()` after the leftover write. Regression test: `tests/e2e/tests/flush_semantics.rs` (a stream that only delivers on flush; fails without the fix). Live result after the fix: two endpoints fetched `https://check.torproject.org/api/ip` through `socks5h`, `IsTor: true`, exits 185.246.190.83 and 192.42.116.44 (one-off check on 2026-12-02, not a performance measurement).
1. **FIXED. `IpcClient` leaked its connection when dropped (real bug, `crates/cirquora-ipc/src/client.rs`).** The handle now carries a shared drop guard (`Arc<DropGuard>`) that cancels the reader/writer tasks when the last clone is dropped; the former `#[ignore]`d regression tests in `tests/e2e/tests/ipc_client_leak.rs` pass and a unit test in `crates/cirquora-ipc/tests/ipc.rs` covers the clone semantics. Original finding: The reader task holds an `Arc<Inner>` clone, so `impl Drop for Inner` (which cancels the tasks) never runs when the user drops their handle; the socket stays open until the peer closes it. Observed end to end: after 64 rapid connect/ping/drop cycles the daemon's IPC cap (`max_connections` 64) is exhausted and all further clients get `Disconnected`. A GUI that reconnects repeatedly would eventually lock itself out. Reproduced by the ignored tests in `tests/e2e/tests/ipc_client_leak.rs`. Minimal fix: give the public handle its own drop guard.

   ```diff
   -pub struct IpcClient { inner: Arc<Inner> }
   +pub struct IpcClient { inner: Arc<Inner>, _guard: Arc<tokio_util::sync::DropGuard> }
   ...
   -        IpcClient { inner }
   +        IpcClient { inner, _guard: Arc::new(cancel.drop_guard()) }
   ```
   (`cancel` is the token created in `from_io`; the `Clone` derive keeps working because the guard is shared; the last handle dropping cancels reader/writer, which closes the socket.)
2. **Status batches can be a few ms closer than 250 ms** (gaps 242-249 ms, up to 5 batches in a 1 s window, mean exactly 4.00/s). `crates/cirquora-metrics/src/publisher.rs:204` uses `MissedTickBehavior::Skip`; `Delay` would guarantee gaps >= the period. Cosmetic; the mean cap is respected.
3. No leaks found: FDs, tasks and ports return to baseline after shutdown at every N; no unbounded growth under connection floods; limits reject gracefully and recover.


### Real Tor (Arti, 2026-12-03/04; short runs, not a 24 h soak)

Capacity ramp 10/25/50 and a 12-15 minute mini-soak at 50 endpoints over the public Tor network: 96-100 % request success, p50 about 0.9-1.4 s, p95 about 1.6-4.2 s, RSS 40-100 MiB, about 75 fds and 19 threads at 50 endpoints, no RSS/fd growth visible in 15 minutes (slopes are noise-level, not a 24 h result). Found: `start`/`start --all` with more than 32 endpoints fails for the excess (per-connection IPC in-flight cap), and failed endpoints do not self-recover. Details, limits and the 24 h command: [soak-results.md](soak-results.md).
