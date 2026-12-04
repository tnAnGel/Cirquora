import type { HealthState, ProxyStatus } from '@/api/types';
import { isServing } from '@/lib/status';

export interface PoolStats {
  /** Serving endpoints whose exit IP is shared with another serving endpoint (measured, not guessed). */
  duplicates: number;
  /** Serving endpoints with a measured unique exit IP. */
  unique: number;
  /** Serving endpoints whose uniqueness is not known yet. */
  unknown: number;
  startable: number;
  stoppable: number;
  serving: number;
}

/** Derives pool-level numbers from live statuses only. */
export function poolStats(order: string[], statuses: Record<string, ProxyStatus | undefined>): PoolStats {
  const s: PoolStats = { duplicates: 0, unique: 0, unknown: 0, startable: 0, stoppable: 0, serving: 0 };
  const stopped = (st: HealthState) => st === 'stopped' || st === 'failed';
  for (const id of order) {
    const st = statuses[id];
    if (!st) continue;
    if (stopped(st.state)) s.startable++;
    if (st.state !== 'stopped' && st.state !== 'stopping') s.stoppable++;
    if (!isServing(st.state)) continue;
    s.serving++;
    if (st.exit_unique === false) s.duplicates++;
    else if (st.exit_unique === true) s.unique++;
    else s.unknown++;
  }
  return s;
}
