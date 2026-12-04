## Run 2026-12-04 00:27:07 +0200

### Soak (50 endpoints, 12 min)

* RSS MiB first/min/max/last: {'first': 9.3, 'min': 9.3, 'max': 99.7, 'last': 99.7}; fds: {'first': 24, 'min': 20, 'max': 78, 'last': 75}; threads: {'min': 19, 'max': 20, 'last': 19}
* Traffic: {'requests': 25, 'ok': 25, 'success_pct': 100.0, 'p50_ms': 887.0, 'p95_ms': 1562.0, 'max_ms': 3194}
* Final: {'n': 50, 'states': {'healthy': 49, 'failed': 1}, 'healthy': 49, 'serving': 49, 'distinct': 49, 'unique_true': 49, 'dup': 0}
* Slope [all_after_warmup]: {'samples': 228, 'rss_mib_per_hour': 44.7, 'fds_per_hour': 29.46, 'threads_per_hour': 0.0}
* Slope [before_outage_after_warmup]: {'samples': 36, 'rss_mib_per_hour': 1.04, 'fds_per_hour': -25.55, 'threads_per_hour': 0.0}
* Slope [after_outage_recovery]: {'samples': 168, 'rss_mib_per_hour': 4.39, 'fds_per_hour': -2.18, 'threads_per_hour': 0.0}
* Rotations: 2 batches, ok 4, ip changed 4, median 5.7s
* Outage: {'at_s': 289, 'in_progress': False, 'engine_stop_secs': 0.0, 'engine_stop_err': None, 'requests_during_outage_ok': 0, 'requests_during_outage': 5, 'engine_start_secs': 0.1, 'engine_start_err': None, 'engine_state': {'state': 'ready'}, 'start_all_rc': 0, 'start_all_secs': 0.0, 'recovery_to_all_healthy_secs': None, 'unique_after_recovery': '49/50', 'healthy_after': 49, 'requests_after_ok': 10, 'requests_after': 10}
* Endpoints stuck non-healthy > 5 min: none
* Activity log: {'error': {'count': 2, 'top': [('health: recovering -> failed', 2)]}, 'warn': {'count': 65, 'top': [('health: ready -> degraded', 23), ('health: healthy -> degraded', 22), ('health: degraded -> recovering', 20)]}}
