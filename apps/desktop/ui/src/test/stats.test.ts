import { beforeEach, describe, expect, it } from 'vitest';
import {
  STATS_RETENTION_DEFAULT_DAYS,
  defaultStatsSettings,
  flattenPages,
  normalizeStatsSettings,
  validateStatsSettings,
} from '@/api/stats';
import type { ExitIpStat, StatsReport, StatsRange } from '@/api/stats';
import { buildDemoModel, bucketFor, createStatsDemo, matchesExit, mulberry32, sortExits } from '@/api/dev/statsBackend';
import { fmtBytes, fmtDuration, fmtInt, fmtPercent, flagEmoji, isoDay } from '@/screens/Stats/format';
import { DEFAULT_RANGE, RANGE_STORAGE_KEY, decimate, heatTotal, mostUsedIps, networkLine, probeSuccess, readRange, rebucket, reportState, stepOptions, topWithOther, writeRange } from '@/screens/Stats/model';
import { columnsFor } from '@/screens/Stats/ExitTable';
import { asnData, countryData, latencyBins, topExitData, uniquenessData } from '@/screens/Stats/chartData';

const END = Date.UTC(2026, 11, 4, 12) / 1000;
const demo = (o = {}) => createStatsDemo({ endTs: END, days: 30, nIps: 150, seed: 7, ...o });

describe('stats settings validation (mirror of StatsSettings::validate)', () => {
  it('accepts 7..3650 and rejects everything else', () => {
    for (const d of [7, 8, 365, 3650]) expect(validateStatsSettings({ enabled: true, retention_days: d })).toEqual([]);
    for (const d of [0, 6, 3651, -1, 12.5, NaN]) expect(validateStatsSettings({ enabled: true, retention_days: d })[0]?.key).toBe('retentionRange');
  });
  it('defaults are on with one year and old files without a stats block normalise', () => {
    expect(defaultStatsSettings()).toEqual({ enabled: true, retention_days: STATS_RETENTION_DEFAULT_DAYS });
    expect(normalizeStatsSettings(undefined)).toEqual(defaultStatsSettings());
    expect(normalizeStatsSettings({ enabled: false })).toEqual({ enabled: false, retention_days: 365 });
  });
  it('flattenPages concatenates pages', () => {
    expect(flattenPages(undefined)).toEqual([]);
    expect(flattenPages({ pages: [[{ ip: 'a' }], [{ ip: 'b' }]] as ExitIpStat[][], pageParams: [0, 100] }).map((r) => r.ip)).toEqual(['a', 'b']);
  });
});

describe('formatters', () => {
  it('formats bytes with locale units and decimal separator', () => {
    expect(fmtBytes(0, 'en')).toBe('0 B');
    expect(fmtBytes(1536, 'en')).toBe('1.5 KB');
    expect(fmtBytes(1536, 'ru')).toBe('1,5 КБ');
    expect(fmtBytes(5 * 1024 ** 3, 'en')).toBe('5 GB');
    expect(fmtBytes(-1, 'en')).toBe('–');
    expect(fmtBytes(null, 'en')).toBe('–');
  });
  it('formats durations, percents, integers, dates', () => {
    expect(fmtDuration(45, 'en')).toBe('45s');
    expect(fmtDuration(3 * 86400 + 4 * 3600, 'en')).toBe('3d 4h');
    expect(fmtDuration(7500, 'ru')).toBe('2ч 5мин');
    expect(fmtPercent(0.974, 'en')).toBe('97.4%');
    expect(fmtPercent(null, 'en')).toBe('–');
    expect(fmtInt(22479, 'en')).toBe('22,479');
    expect(isoDay(Date.UTC(2026, 11, 4))).toBe('2026-12-04');
    expect(flagEmoji('de')).toBe('\u{1F1E9}\u{1F1EA}');
    expect(flagEmoji('XYZ')).toBe('');
  });
});

describe('range persistence', () => {
  beforeEach(() => localStorage.clear());
  it('defaults to 7 days, remembers a choice, ignores garbage', () => {
    expect(readRange()).toBe(DEFAULT_RANGE);
    writeRange('year');
    expect(localStorage.getItem(RANGE_STORAGE_KEY)).toBe('year');
    expect(readRange()).toBe('year');
    localStorage.setItem(RANGE_STORAGE_KEY, 'decade');
    expect(readRange()).toBe(DEFAULT_RANGE);
  });
});

describe('series helpers', () => {
  const pts = Array.from({ length: 48 }, (_, i) => ({ ts: 1_700_000_000 - (1_700_000_000 % 3600) + i * 3600, bytes_in: 10, bytes_out: 1, connections: 2, identity_changes: 1, distinct_exits: i % 3 }));
  it('offers only steps that are not finer than the measured bucket', () => {
    expect(stepOptions(3600)).toEqual([3600, 86400, 604800]);
    expect(stepOptions(86400)).toEqual([86400, 604800]);
    expect(stepOptions(604800)).toEqual([604800]);
  });
  it('re-bucketing preserves sums; distinct exits are a max, not a sum', () => {
    const days = rebucket(pts, 3600, 86400);
    expect(days.reduce((s, p) => s + p.bytes_in, 0)).toBe(480);
    expect(days.reduce((s, p) => s + p.connections, 0)).toBe(96);
    expect(Math.max(...days.map((d) => d.distinct_exits))).toBeLessThanOrEqual(2);
    expect(days.length).toBeLessThanOrEqual(3);
    expect(rebucket(pts, 3600, 3600)).toBe(pts);
  });
  it('decimation keeps totals and caps the length', () => {
    const d = decimate(pts, 10);
    expect(d.length).toBeLessThanOrEqual(10);
    expect(d.reduce((s, p) => s + p.bytes_in, 0)).toBe(480);
    expect(decimate(pts, 100)).toBe(pts);
  });
  it('topWithOther folds the rest and omits an empty remainder', () => {
    const r = topWithOther([5, 1, 9, 3, 0], 2, (x) => x);
    expect(r.top).toEqual([9, 5]);
    expect(r.other).toEqual({ count: 3, value: 4 });
    expect(topWithOther([1, 2], 5, (x) => x).other).toBeNull();
    expect(topWithOther([4, 0, 0], 1, (x) => x).other).toBeNull();
  });
});

describe('dev demo backend is deterministic and internally consistent', () => {
  it('same seed and end give the same model; different seed differs', () => {
    const a = buildDemoModel(1, END, 10, 40);
    const b = buildDemoModel(1, END, 10, 40);
    expect(a.recs).toEqual(b.recs);
    expect(buildDemoModel(2, END, 10, 40).recs).not.toEqual(a.recs);
    const r = mulberry32(5);
    expect([r(), r()].every((x) => x >= 0 && x < 1)).toBe(true);
  });
  it('every aggregation sums to the same totals', () => {
    const d = demo();
    for (const range of ['day', 'week', 'month', 'year', 'all'] as StatsRange[]) {
      const rep = d.report(range, 'traffic', 20, 0);
      const tot = rep.overview.totals;
      const seriesIn = rep.series.points.reduce((s, p) => s + p.bytes_in, 0);
      const seriesOut = rep.series.points.reduce((s, p) => s + p.bytes_out, 0);
      expect(seriesIn).toBe(tot.bytes_in);
      expect(seriesOut).toBe(tot.bytes_out);
      expect(rep.series.points.reduce((s, p) => s + p.connections, 0)).toBe(tot.connections);
      expect(rep.series.points.reduce((s, p) => s + p.identity_changes, 0)).toBe(tot.identity_changes);
      expect(rep.countries.reduce((s, c) => s + c.bytes_in + c.bytes_out, 0)).toBe(tot.bytes_in + tot.bytes_out);
      expect(rep.countries.reduce((s, c) => s + c.times_used, 0)).toBe(tot.identity_changes);
      expect(rep.asns.reduce((s, c) => s + c.bytes_in + c.bytes_out, 0)).toBe(tot.bytes_in + tot.bytes_out);
      expect(heatTotal(rep.heatmap.bytes)).toBe(tot.bytes_in + tot.bytes_out);
      expect(rep.latency.counts.reduce((a, b) => a + b, 0)).toBe(tot.probes_ok);
      expect(rep.countries.length).toBe(tot.countries_seen);
      expect(rep.top_endpoints.reduce((s, e) => s + e.bytes_in + e.bytes_out, 0)).toBeLessThanOrEqual(tot.bytes_in + tot.bytes_out);
      expect(rep.series.bucket_secs).toBe(bucketFor(range, 30 * 86400));
    }
  });
  it('the exit table sums to the all-time total and per-IP rows add up to country rows', () => {
    const d = demo();
    const all = d.report('all', 'traffic', 1, 0);
    const rows: ExitIpStat[] = [];
    for (let off = 0; ; off += 100) {
      const page = d.exitIps({ sort: 'traffic', limit: 100, offset: off, search: '' });
      rows.push(...page);
      if (page.length < 100) break;
    }
    expect(rows.length).toBe(all.overview.totals.exit_ips_seen);
    expect(new Set(rows.map((r) => r.ip)).size).toBe(rows.length);
    expect(rows.reduce((s, r) => s + r.bytes_in + r.bytes_out, 0)).toBe(all.overview.totals.bytes_in + all.overview.totals.bytes_out);
    expect(rows.reduce((s, r) => s + r.times_used, 0)).toBe(all.overview.totals.identity_changes);
    for (const r of rows) expect(r.first_seen).toBeLessThanOrEqual(r.last_seen);
  });
  it('sorts descending by each key with stable tie-breaking, and pages do not overlap', () => {
    const d = demo();
    for (const s of ['traffic', 'times_used', 'seconds_used', 'last_seen'] as const) {
      const p1 = d.exitIps({ sort: s, limit: 20, offset: 0, search: '' });
      const p2 = d.exitIps({ sort: s, limit: 20, offset: 20, search: '' });
      const key = (r: ExitIpStat) => (s === 'traffic' ? r.bytes_in + r.bytes_out : s === 'last_seen' ? r.last_seen : r[s]);
      const all = [...p1, ...p2];
      for (let i = 1; i < all.length; i++) expect(key(all[i - 1]!)).toBeGreaterThanOrEqual(key(all[i]!));
      expect(new Set(all.map((r) => r.ip)).size).toBe(40);
    }
    const a = [{ ip: 'b', times_used: 1 }, { ip: 'a', times_used: 1 }, { ip: 'c', times_used: 3 }] as ExitIpStat[];
    expect(sortExits(a, 'times_used').map((r) => r.ip)).toEqual(['c', 'a', 'b']);
  });
  it('search matches IP, country, ASN (with and without AS), organisation and city', () => {
    const d = demo();
    const row = d.exitIps({ sort: 'traffic', limit: 1, offset: 0, search: '' })[0]!;
    expect(matchesExit(row, row.ip)).toBe(true);
    expect(matchesExit(row, row.ip.slice(0, 5))).toBe(true);
    expect(matchesExit(row, row.country!.toLowerCase())).toBe(true);
    expect(matchesExit(row, `AS${row.asn}`)).toBe(true);
    expect(matchesExit(row, String(row.asn))).toBe(true);
    expect(matchesExit(row, row.asn_org!.slice(0, 4).toUpperCase())).toBe(true);
    expect(matchesExit(row, 'no-such-thing-xyz')).toBe(false);
    expect(matchesExit(row, '   ')).toBe(true);
    const hits = d.exitIps({ sort: 'traffic', limit: 500, offset: 0, search: `AS${row.asn}` });
    expect(hits.length).toBeGreaterThan(0);
    expect(hits.every((h) => h.asn === row.asn)).toBe(true);
  });
  it('the top exits of a report follow the requested sort', () => {
    const d = demo();
    const rep = d.report('month', 'times_used', 10, 0);
    const v = rep.top_exits.map((r) => r.times_used);
    expect([...v].sort((a, b) => b - a)).toEqual(v);
  });
  it('uniqueness is the unique share of identity changes', () => {
    const rep = demo().report('all', 'traffic', 1, 0);
    const t = rep.overview.totals;
    expect(rep.uniqueness_success_rate).toBeCloseTo(1 - t.duplicate_unresolved / t.identity_changes, 10);
    expect(uniquenessData(rep.uniqueness_success_rate, t.identity_changes, t.duplicate_unresolved, { unique: 'u', dup: 'd' }).reduce((s, x) => s + x.value, 0)).toBe(t.identity_changes);
    expect(uniquenessData(null, 0, 0, { unique: 'u', dup: 'd' })).toEqual([]);
  });
  it('retention deletes older data, clear empties everything, bad retention is refused', () => {
    const d = demo();
    const before = d.report('all', 'traffic', 1, 0).overview.totals.bytes_in;
    d.applySettings({ enabled: true, retention_days: 7 });
    const after = d.report('all', 'traffic', 1, 0).overview;
    expect(after.totals.bytes_in).toBeLessThan(before);
    expect(after.since).toBeGreaterThanOrEqual(END - 7 * 86400);
    expect(() => d.applySettings({ enabled: true, retention_days: 6 })).toThrow();
    let events = 0;
    d.onUpdate(() => events++);
    d.reset();
    const empty = d.report('all', 'traffic', 5, 0);
    expect(empty.overview.totals.bytes_in).toBe(0);
    expect(empty.top_exits).toEqual([]);
    expect(empty.uniqueness_success_rate).toBeNull();
    expect(d.exitIps({ sort: 'traffic', limit: 10, offset: 0, search: '' })).toEqual([]);
    expect(events).toBe(1);
  });
  it('disabled collection is reported honestly and data is kept', () => {
    const d = demo({ settings: { enabled: false, retention_days: 365 } });
    const o = d.report('week', 'traffic', 1, 0).overview;
    expect(o.collecting).toBe(false);
    expect(o.totals.bytes_in).toBeGreaterThan(0);
    expect(o.live_exit_ips).toBe(0);
  });
  it('exports contain exit-IP aggregates only: JSON is flagged demo, CSV has a header and one row per IP, no destinations', () => {
    const d = demo();
    const csv = d.exportText('csv').split('\n');
    expect(csv[0]).toBe('ip,country,asn,asn_org,city,first_seen,last_seen,times_used,seconds_used,bytes_in,bytes_out,connections');
    expect(csv.length - 1).toBe(d.report('all', 'traffic', 1, 0).overview.totals.exit_ips_seen);
    const json = JSON.parse(d.exportText('json')) as { demo: boolean; exit_ips: unknown[] };
    expect(json.demo).toBe(true);
    expect(json.exit_ips.length).toBe(csv.length - 1);
    expect(Object.keys(json.exit_ips[0] as object).sort()).toEqual(['asn', 'asn_org', 'bytes_in', 'bytes_out', 'city', 'connections', 'country', 'first_seen', 'ip', 'last_seen', 'seconds_used', 'times_used']);
    expect(Object.keys(json).sort()).toEqual(['demo', 'exit_ips', 'generated_at', 'settings', 'since']);
  });
  it('the network note is empty when the engine reports no consensus', () => {
    expect(networkLine(demo({ noNetwork: true }).report('day', 'traffic', 1, 0).overview.network)).toBeNull();
    expect(networkLine(demo().report('day', 'traffic', 1, 0).overview.network)).toEqual({ relays: 7412, exits: 2086 });
  });
});

describe('view model', () => {
  const rep = (o: Partial<StatsReport['overview']> = {}, t: Partial<StatsReport['overview']['totals']> = {}): StatsReport => {
    const r = demo().report('week', 'traffic', 5, 0);
    return { ...r, overview: { ...r.overview, ...o, totals: { ...r.overview.totals, ...t } } };
  };
  const zero = { bytes_in: 0, bytes_out: 0, connections: 0, probes_ok: 0, probes_failed: 0, exit_ips_seen: 0, identity_changes: 0 };
  it('states: loading, error, empty (collecting), disabled (not collecting, nothing stored), ready', () => {
    expect(reportState(undefined, true, false)).toBe('loading');
    expect(reportState(undefined, false, true)).toBe('error');
    expect(reportState(rep({ collecting: true }, zero), false, false)).toBe('empty');
    expect(reportState(rep({ collecting: false }, zero), false, false)).toBe('disabled');
    expect(reportState(rep({ collecting: false }), false, false)).toBe('ready');
    expect(reportState(rep(), false, false)).toBe('ready');
  });
  it('probe success is never invented', () => {
    expect(probeSuccess(rep({}, { probes_ok: 0, probes_failed: 0 }))).toBeNull();
    expect(probeSuccess(rep({}, { probes_ok: 97, probes_failed: 3 }))).toBeCloseTo(0.97);
  });
  it('top-3 most used ignores unused rows', () => {
    const rows = [{ ip: 'a', times_used: 5, bytes_in: 0, bytes_out: 0 }, { ip: 'b', times_used: 9, bytes_in: 0, bytes_out: 0 }, { ip: 'c', times_used: 0, bytes_in: 0, bytes_out: 0 }, { ip: 'd', times_used: 7, bytes_in: 0, bytes_out: 0 }, { ip: 'e', times_used: 6, bytes_in: 0, bytes_out: 0 }] as ExitIpStat[];
    expect([...mostUsedIps(rows)].sort()).toEqual(['b', 'd', 'e']);
  });
  it('table columns adapt to the width', () => {
    expect(columnsFor(1100).map((c) => c.id)).toContain('first');
    expect(columnsFor(800).map((c) => c.id)).not.toContain('first');
    expect(columnsFor(500).map((c) => c.id)).toEqual(['ip', 'country', 'used', 'traffic']);
  });
  it('chart builders: latency tiers match the interface colours; top-8 inputs are bytes', () => {
    const bins = latencyBins({ bounds: [350, 800], counts: [5, 3, 1] }, (k) => k);
    expect(bins.map((b) => b.tone)).toEqual(['good', 'fair', 'poor']);
    expect(bins.map((b) => b.label)).toEqual(['0–350 ms', '351–800 ms', '>800 ms']);
    const r = rep();
    expect(countryData(r.countries, 'en').reduce((s, d) => s + d.value, 0)).toBe(r.overview.totals.bytes_in + r.overview.totals.bytes_out);
    expect(asnData(r.asns)[0]!.sub).toMatch(/^AS\d+$/);
    expect(topExitData(r.top_exits, 'seconds_used', 'en', 3)).toHaveLength(3);
  });
});
