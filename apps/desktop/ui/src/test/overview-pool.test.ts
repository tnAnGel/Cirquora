import { describe, expect, it } from 'vitest';
import { poolStats } from '@/screens/Overview/poolStats';
import { COUNTRY_MAX, NETWORK_MAX, UNKNOWN_EXITS_MAX, capacityHint, countryMax, poolCapacity } from '@/screens/Locations/capacity';
import { logFileName } from '@/screens/Activity/logFile';
import type { ProxyStatus } from '@/api/types';

const st = (id: string, state: ProxyStatus['state'], uniq?: boolean | null): ProxyStatus => ({
  id, state, exit: null, latency_ms: null, uptime_secs: 0, active_connections: 0, bytes_in: 0, bytes_out: 0, last_error: null, last_check: null, exit_unique: uniq,
});

describe('poolStats', () => {
  it('counts duplicates, unique and unknown only among serving endpoints', () => {
    const m = { a: st('a', 'healthy', true), b: st('b', 'healthy', false), c: st('c', 'ready', null), d: st('d', 'stopped', false), e: st('e', 'failed') };
    const s = poolStats(['a', 'b', 'c', 'd', 'e', 'missing'], m);
    expect(s).toMatchObject({ serving: 3, unique: 1, duplicates: 1, unknown: 1, startable: 2, stoppable: 4 });
  });
  it('is zero for an empty pool', () => {
    expect(poolStats([], {})).toMatchObject({ serving: 0, duplicates: 0, startable: 0, stoppable: 0 });
  });
});

describe('capacity hint (docs/uniqueness.md, always an estimate)', () => {
  it('is an estimate, zero without exits, flags overuse', () => {
    expect(capacityHint(false, 0, 'US')).toMatchObject({ max: 0, over: false, estimate: true });
    expect(capacityHint(true, 2, 'NL')).toMatchObject({ max: 51, over: false, estimate: true });
    expect(capacityHint(true, 52, 'NL').over).toBe(true);
  });
  it('never exceeds the documented recommended max for the countries the doc lists', () => {
    const doc: Record<string, number> = { US: 120, DE: 85, NL: 60, SE: 15, RO: 10, CH: 6, AT: 11, FR: 5, LU: 8, IS: 7 };
    for (const [code, rec] of Object.entries(doc)) expect(countryMax(true, code), code).toBeLessThanOrEqual(rec);
    expect(countryMax(true, 'US')).toBe(COUNTRY_MAX);
  });
  it('prefers a live exit count over the snapshot, is bounded, and falls back for unknown countries', () => {
    expect(countryMax(true, 'NL', 40)).toBe(12);
    expect(countryMax(true, 'XX', 3)).toBe(1);
    expect(countryMax(true, 'US', 100000)).toBe(COUNTRY_MAX);
    expect(countryMax(true, 'ZZ')).toBe(UNKNOWN_EXITS_MAX);
    expect(countryMax(true, undefined, null)).toBe(UNKNOWN_EXITS_MAX);
  });
  it('sums only available countries and is bounded by the whole-network figure', () => {
    expect(poolCapacity([{ code: 'NL', available: true }, { code: 'DE', available: false }, { code: 'SE', available: true }])).toBe(51 + 10);
    expect(poolCapacity([{ code: 'US', available: true }, { code: 'DE', available: true }, { code: 'NL', available: true }, { code: 'XX', available: true, exit_ips: 900 }])).toBe(NETWORK_MAX);
  });
});

describe('logFileName', () => {
  it('has a stable timestamped form', () => {
    expect(logFileName(new Date(2026, 0, 2, 3, 4))).toBe('cirquora-events-20260102-0304.log');
  });
});
