## Run 2026-12-03 23:48:28 +0200

### Capacity ramp

| Endpoints | start cmd (s) | all healthy (s) | unique exits | start to all unique (s) | req ok % | p50 / p95 (ms) | RSS (MiB) | fds | threads | CPU % |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 (+10) | 4.5 | 12.0 | 10/10 (distinct IPs 10) | 16.5 | 100.0 (30/30) | 1072.0 / 2067.9 | 61.2 | 46 | 20 | 1.6 |
| 25 (+15) | 0.0 | 14.0 | 25/25 (distinct IPs 25) | 18.1 | 98.7 (74/75) | 944.0 / 2109.3 | 77.0 | 54 | 19 | 0.1 |
| 50 (+25) | 0.0 | None | 49/50 (distinct IPs 49) | 601.8 | 96.0 (144/150) | 1408.0 / 4189.3 | 41.4 | 75 | 19 | 0.0 |

### Soak (50 endpoints, 15 min)

* RSS MiB first/min/max/last: {'first': 42.2, 'min': 42.2, 'max': 68.4, 'last': 61.4}; fds: {'first': 75, 'min': 20, 'max': 79, 'last': 59}; threads: {'min': 18, 'max': 19, 'last': 18}
* Traffic: {'requests': 40, 'ok': 40, 'success_pct': 100.0, 'p50_ms': 1040.0, 'p95_ms': 2001.8, 'max_ms': 3076}
* Final: {'n': 50, 'states': {'healthy': 32, 'stopped': 18}, 'healthy': 32, 'serving': 32, 'distinct': 32, 'unique_true': 32, 'dup': 0}
* Slope [all_after_warmup]: {'samples': 254, 'rss_mib_per_hour': 35.56, 'fds_per_hour': -48.03, 'threads_per_hour': -3.64}
* Slope [before_outage_after_warmup]: {'samples': 63, 'rss_mib_per_hour': 23.58, 'fds_per_hour': -1.06, 'threads_per_hour': 0.0}
* Slope [after_outage_recovery]: {'samples': 168, 'rss_mib_per_hour': -49.56, 'fds_per_hour': -11.96, 'threads_per_hour': -6.35}
* Rotations: 1 batches, ok 2, ip changed 2, median 9.8s
* Outage: {'at_s': 451, 'in_progress': False, 'engine_stop_secs': 0.0, 'engine_stop_err': None, 'requests_during_outage_ok': 0, 'requests_during_outage': 5, 'engine_start_secs': 0.5, 'engine_start_err': None, 'engine_state': {'state': 'ready'}, 'start_all_rc': 10, 'start_all_secs': -0.0, 'recovery_to_all_healthy_secs': None, 'unique_after_recovery': '32/50', 'healthy_after': 32, 'requests_after_ok': 10, 'requests_after': 10}
* Endpoints stuck non-healthy > 5 min: {'ep-45': {'state': 'failed', 'since_s': 61, 'err': 'timeout: tor: operation timed out at exit: Timed out while waiting for answer from exit'}}
* Activity log: {'error': {'count': 2, 'top': [('health: recovering -> failed', 2)]}, 'warn': {'count': 48, 'top': [('health: ready -> degraded', 17), ('health: degraded -> recovering', 17), ('health: healthy -> degraded', 14)]}}
