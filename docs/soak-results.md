# Real-Tor capacity ramp and mini-soak (Arti engine)

Measured 2026-12-03/04 with `scripts/soak/soak.sh` (harness: `scripts/soak/soak.py`). NOT run in CI.

**Machine and build.** Mac15,9, 16 logical CPUs, 48 GiB RAM, macOS 15.7.7, home network, public Tor network. `cirquora-daemon`/`cirquora` 0.1.0, release profile, `--engine arti`, macOS aarch64. Endpoints: socks5, `unique_exit=true`, loopback ports 44100+. Traffic is deliberately light: HTTPS GET of api.ipify.org through socks5h.

**Limits of this measurement (read first).**
* It is a 12-15 minute run, NOT a 24 h result. The RSS/fd slopes below are extrapolations from 15 minutes of data with a Tor warm-up and an engine restart inside the window; they are noise-level and prove nothing about a leak either way. The owner's 24 h run is `scripts/soak/soak.sh --hours 24` (use `caffeinate -i`); `--hours 24 --dry-run` prints the plan (1440 request batches, 144 New-IP rounds, 1 outage, ~17280 samples) and runs a 1-minute smoke. The dry run was executed once and passed (5 endpoints, 12/12 requests ok, rotation 3/3, outage recovery 8.3 s).
* Single run per step, one machine, one network, one time of day. The numbers vary run to run (see the two soak runs).
* The soak was cut short by a bug found in the first soak (below), so two soak runs exist: `run-20261203-v5/` (ramp 10/25/50 + a soak whose outage recovery was blocked by the bug) and `run-20261203-v5-soak/` (12 min soak after the harness workaround).

## Capacity ramp (`run-20261203-v5/capacity.csv`)

| Endpoints | start cmd | all healthy | unique exits | requests ok | p50 / p95 (ms) | RSS (MiB) | fds | threads |
|---|---|---|---|---|---|---|---|---|
| 10 | 4.5 s | 12.0 s | 10/10 in 16.5 s | 100 % (30/30) | 1072 / 2068 | 61 | 46 | 20 |
| 25 | 0.0 s | 14.0 s | 25/25 in 18.1 s | 98.7 % (74/75) | 944 / 2109 | 77 | 54 | 19 |
| 50 | 0.0 s | not reached in 300 s (49/50) | 49/50 after 602 s | 96.0 % (144/150) | 1408 / 4189 (max 25.5 s) | 41 (ps RSS; fluctuates 41-87 on this run) | 75 | 19 |

`start cmd` is how long the CLI call took (it returns once endpoints are accepted, not healthy). At 50 endpoints one endpoint (ep-31) hit "timed out at exit" and went `failed`; with unique-exit enabled the pool kept rotating exits for a long time (slow convergence: 602 s vs 18 s at 25). RSS is `ps` resident memory; Arti directory data is cached, so the per-endpoint cost is small (order of 0.5-1 MiB/endpoint here), but a single sample at each step is not a model.

## Mini-soak at 50 endpoints

| | Run 1 (15 min planned) | Run 2 (12 min) |
|---|---|---|
| Light requests (5 per minute) | 40/40 ok, p50 1040 ms, p95 2002 ms | 25/25 ok, p50 887 ms, p95 1562 ms |
| "New IP" rounds (2 endpoints each) | 1 round done, 2/2 changed + unique, 9.8 s | 2 rounds, 4/4 changed + unique, 3.5 s and 7.9 s (one needed 3 attempts) |
| RSS min / max (MiB) | 42 / 68 | 9 (before start) / 100 |
| fds / threads (max) | 79 / 19 | 78 / 20 |
| Slope RSS (MiB/h), all after warm-up | +35.6 (before outage +23.6, after -49.6) | +44.7 (before outage +1.0, after +4.4) |
| Slope fds (/h) | -48 | +29 |
| Slope threads (/h) | -3.6 | 0.0 |
| Endpoints non-healthy > 5 min | ep-45 (failed, exit timeout) | none (ep-15 failed during recovery, see below) |
| Activity log | 2 errors (`recovering -> failed`), 48 warnings (degraded/recovering flapping) | 2 errors (same), 65 warnings |

Extrapolation caveat: the RSS slope swings from -50 to +45 MiB/h between the two runs and between segments of one run, i.e. the sign is not even stable. Over 15 minutes it can only say "no fast runaway" (a leak of > 100 MiB/h would be visible). Threads were flat (18-20); fds followed the endpoint count (about 20 idle, 75-79 with 50 endpoints) and returned to that level after the outage.

## Recovery test (engine_stop, 60 s, engine_start over IPC)

* `engine_stop`: stops all 50 endpoints and the Tor client; requests through endpoints during the outage: 0/5 ok (expected). `engine_start`: returns in 0.1-0.5 s with state `ready`, and per the documented behaviour endpoints stay `stopped` until started (50/50 `stopped` right after).
* Run 2 (chunks of 24 `start`): 49/50 endpoints were healthy again; ep-15 stayed `failed` (exit timeout) and never self-recovered; after a manual `cirquora start ep-15` it became `ready` then `degraded`. The harness therefore did not measure an "all healthy" time (reported `None`; it waits 600 s). The time to 49/50 was not timestamped (an observation at ~7 min after `engine_start` already showed 49 healthy). With 5 endpoints (dry run) all were healthy 8.3 s after `engine_start`. After recovery 10/10 requests through endpoints were ok.
* Run 1: recovery only reached 32/50 because of the bug below.

## Bugs found (no crates edited)

1. **`cirquora start`/`start --all` with more than 32 endpoints starts only 32; the rest fail with "too many in-flight requests" (exit code 10).** Reproduced deterministically (50 endpoints: 32 ready, 18 `stopped`; running it again starts only ~12 more per call). Cause: `run_ops` in `crates/cirquora-cli/src/cmds.rs:433` spawns one IPC request per endpoint on one connection, while the IPC server caps concurrent requests per connection at `max_inflight_per_conn = 32` (`crates/cirquora-ipc/src/server.rs:53`, rejection at line 449). Same pattern affects `stop`/`rotate` with > 32 targets. Minimal fix in the CLI (limit concurrency below the cap):
```diff
-    let mut set = JoinSet::new();
+    let mut set = JoinSet::new();
+    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(24)); // < server max_inflight_per_conn (32)
     for (i, t) in targets.iter().enumerate() {
         let c = c.clone();
+        let gate = gate.clone();
         ...
         set.spawn(async move {
+            let _p = gate.acquire_owned().await;
             let r: Result<ProxyView, CliError> = c.call(cmd).await.map_err(Into::into);
```
   The harness works around it (`start_chunked`, 24 per call). The GUI/IPC path through `start_many` is not affected.
2. **A `failed` endpoint (exit timeout during start/recovery) never retries by itself** (observed twice: ep-45, ep-15, plus ep-31 in the ramp). With 49/50 healthy the pool is permanently one short until an operator restarts it. Worth deciding whether `failed` after a Tor timeout should auto-retry with backoff.
3. Harness-only: `recovery_to_all_healthy_secs` is `None` when one endpoint stays failed; a "99 % healthy" time would be more informative (not changed).

Raw data: `scripts/soak/results/run-20261203-v5/` and `run-20261203-v5-soak/` (`samples.csv` every 5 s, `requests.csv`, `status.csv` every 30 s, `capacity.csv`, `summary.json/md`; ~180 KB total). `run-20261203/` is the earlier aborted partial run.
