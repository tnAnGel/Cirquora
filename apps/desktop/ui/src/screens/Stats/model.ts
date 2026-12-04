/** Pure view-model logic for the Statistics screen (no React): range persistence, series re-bucketing, grouping, states. */
import { STATS_RANGES } from '@/api/stats';
import type { AsnStat, CountryStat, ExitIpStat, StatsReport, StatsRange, TimePoint } from '@/api/stats';

export const RANGE_STORAGE_KEY = 'cirquora.stats.range';
export const DEFAULT_RANGE: StatsRange = 'week';

export function readRange(): StatsRange {
  try {
    const v = localStorage.getItem(RANGE_STORAGE_KEY);
    return STATS_RANGES.includes(v as StatsRange) ? (v as StatsRange) : DEFAULT_RANGE;
  } catch {
    return DEFAULT_RANGE;
  }
}
export function writeRange(r: StatsRange): void {
  try {
    localStorage.setItem(RANGE_STORAGE_KEY, r);
  } catch {
    /* storage unavailable: the choice just is not remembered */
  }
}

// ---------------------------------------------------------------- series

export const HOUR_S = 3600;
export const DAY_S = 86400;
export const WEEK_S = 7 * DAY_S;

/** Steps the chart can show: the native bucket and coarser ones (never finer than measured). */
export function stepOptions(nativeSecs: number): number[] {
  return [HOUR_S, DAY_S, WEEK_S].filter((s) => s >= nativeSecs);
}

/**
 * Sums buckets into coarser ones (aligned to the step; days/weeks align to the UTC epoch grid, like the backend's
 * buckets). `distinct_exits` of a merged bucket is the MAX of its parts (a lower bound: distinct counts do not add).
 */
export function rebucket(points: TimePoint[], nativeSecs: number, stepSecs: number): TimePoint[] {
  if (stepSecs <= nativeSecs || points.length === 0) return points;
  const out = new Map<number, TimePoint>();
  for (const p of points) {
    const ts = Math.floor(p.ts / stepSecs) * stepSecs;
    const cur = out.get(ts);
    if (!cur) out.set(ts, { ...p, ts });
    else {
      cur.bytes_in += p.bytes_in;
      cur.bytes_out += p.bytes_out;
      cur.connections += p.connections;
      cur.identity_changes += p.identity_changes;
      cur.distinct_exits = Math.max(cur.distinct_exits, p.distinct_exits);
    }
  }
  return [...out.values()].sort((a, b) => a.ts - b.ts);
}

/** Cheap decimation for sparklines and big series: keeps `max` evenly spaced buckets by summing neighbours. */
export function decimate(points: TimePoint[], max: number): TimePoint[] {
  if (points.length <= max || max < 2) return points;
  const k = Math.ceil(points.length / max);
  const out: TimePoint[] = [];
  for (let i = 0; i < points.length; i += k) {
    const part = points.slice(i, i + k);
    out.push(part.reduce((a, p) => ({ ...a, bytes_in: a.bytes_in + p.bytes_in, bytes_out: a.bytes_out + p.bytes_out, connections: a.connections + p.connections, identity_changes: a.identity_changes + p.identity_changes, distinct_exits: Math.max(a.distinct_exits, p.distinct_exits) })));
  }
  return out;
}

// ---------------------------------------------------------------- grouping

export interface Slice {
  id: string;
  /** Raw label (country code / "AS123"); the screen localises it. */
  value: number;
  isOther?: boolean;
}

/** Top `n` by `value`, the rest folded into one "other" entry (omitted when the rest is empty or zero). */
export function topWithOther<T>(items: T[], n: number, value: (t: T) => number): { top: T[]; other: { count: number; value: number } | null } {
  const sorted = [...items].sort((a, b) => value(b) - value(a));
  const top = sorted.slice(0, n);
  const rest = sorted.slice(n);
  const v = rest.reduce((s, r) => s + value(r), 0);
  return { top, other: rest.length > 0 && v > 0 ? { count: rest.length, value: v } : null };
}

export const countryBytes = (c: CountryStat) => c.bytes_in + c.bytes_out;
export const asnBytes = (a: AsnStat) => a.bytes_in + a.bytes_out;
export const exitBytes = (e: ExitIpStat) => e.bytes_in + e.bytes_out;

// ---------------------------------------------------------------- states

export type ReportState = 'loading' | 'error' | 'disabled' | 'empty' | 'ready';

export function hasData(r: StatsReport | undefined): boolean {
  if (!r) return false;
  const t = r.overview.totals;
  return t.exit_ips_seen > 0 || t.bytes_in + t.bytes_out > 0 || t.connections > 0 || t.probes_ok > 0 || t.identity_changes > 0;
}

/**
 * Honest screen state. Collection off + nothing stored -> "disabled". Collection on + nothing yet -> "empty"
 * (collection started at ...). Collection off but data exists -> "ready" (the screen adds a banner).
 */
export function reportState(r: StatsReport | undefined, isLoading: boolean, isError: boolean): ReportState {
  if (!r) return isError ? 'error' : isLoading ? 'loading' : 'loading';
  if (hasData(r)) return 'ready';
  return r.overview.collecting ? 'empty' : 'disabled';
}

/** Probe success as a fraction, or null when there were no probes (never an invented 100 %). */
export function probeSuccess(r: StatsReport): number | null {
  const { probes_ok: ok, probes_failed: bad } = r.overview.totals;
  return ok + bad > 0 ? ok / (ok + bad) : null;
}

export function networkLine(n: StatsReport['overview']['network']): { relays: number; exits: number } | null {
  if (n.relays_known == null || n.exit_relays_known == null) return null;
  return { relays: n.relays_known, exits: n.exit_relays_known };
}

/** Top 3 by times used (ties excluded when everything is equal/zero): ids of the "most used" badge holders. */
export function mostUsedIps(rows: ExitIpStat[]): Set<string> {
  return new Set([...rows].filter((r) => r.times_used > 0).sort((a, b) => b.times_used - a.times_used || exitBytes(b) - exitBytes(a)).slice(0, 3).map((r) => r.ip));
}

export function heatMax(bytes: number[][]): number {
  let m = 0;
  for (const row of bytes) for (const v of row) if (v > m) m = v;
  return m;
}

/** Sum of the heatmap (must equal the report's total traffic). */
export function heatTotal(bytes: number[][]): number {
  return bytes.reduce((s, row) => s + row.reduce((a, v) => a + v, 0), 0);
}
