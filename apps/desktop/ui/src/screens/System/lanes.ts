import type { HealthState } from '@/api/types';
import type { LaneStatus, SystemStatus } from './data';
import { isServing, isTransitional } from '@/lib/status';

/** Lane filter buckets (state). `alive` = serving traffic (ready, healthy or degraded). */
export type LaneFilter = 'all' | 'alive' | 'starting' | 'failed' | 'stopped';
export const LANE_FILTERS: LaneFilter[] = ['all', 'alive', 'starting', 'failed', 'stopped'];

export function laneBucket(s: HealthState): Exclude<LaneFilter, 'all'> {
  if (isServing(s)) return 'alive';
  if (isTransitional(s)) return 'starting';
  if (s === 'failed') return 'failed';
  return 'stopped';
}

export function laneCounts(lanes: LaneStatus[]): Record<LaneFilter, number> {
  const c: Record<LaneFilter, number> = { all: lanes.length, alive: 0, starting: 0, failed: 0, stopped: 0 };
  for (const l of lanes) c[laneBucket(l.state)]++;
  return c;
}

/** State filter + free-text search over id, exit IP and country (case-insensitive). Order is the lane id. */
export function filterLanes(lanes: LaneStatus[], filter: LaneFilter, search: string): LaneStatus[] {
  const q = search.trim().toLowerCase();
  return lanes
    .filter((l) => {
      if (filter !== 'all' && laneBucket(l.state) !== filter) return false;
      if (!q) return true;
      return [String(l.id), l.exit?.ip ?? '', l.exit?.country ?? ''].some((v) => v.toLowerCase().includes(q));
    })
    .sort((a, b) => a.id - b.id);
}

/** Median over the lanes that report a latency (even count: mean of the two middle values, rounded). */
export function medianLatency(lanes: LaneStatus[]): number | null {
  const v = lanes.filter((l) => isServing(l.state) && l.latency_ms != null).map((l) => l.latency_ms as number).sort((a, b) => a - b);
  if (v.length === 0) return null;
  const m = v.length >> 1;
  return v.length % 2 ? v[m]! : Math.round((v[m - 1]! + v[m]!) / 2);
}

export interface LaneSummary {
  alive: number;
  total: number;
  countries: string[];
  medianMs: number | null;
  udpBlocked: number;
}

/** Header numbers: prefer what the core measured; fall back to deriving from the lane rows. */
export function summarize(s: SystemStatus): LaneSummary {
  const countries = s.exit_countries.length
    ? s.exit_countries
    : [...new Set(s.lanes.filter((l) => isServing(l.state)).map((l) => l.exit?.country).filter((c): c is string => !!c))];
  return {
    alive: s.lanes_alive,
    total: s.lanes_total,
    countries: [...countries].sort(),
    medianMs: s.median_latency_ms ?? medianLatency(s.lanes),
    udpBlocked: s.blocked_udp_packets,
  };
}
