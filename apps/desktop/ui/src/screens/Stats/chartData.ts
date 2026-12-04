/** Pure builders turning a `StatsReport` into chart inputs (no React). Everything is derived from measured data. */
import type { Datum, HistogramBin, Tone } from '@/components/charts';
import type { AsnStat, CountryStat, EndpointStat, ExitIpStat, ExitSort, Histogram, TimePoint } from '@/api/stats';
import { countryName } from '@/lib/format';
import { fmtBytes, fmtDuration, fmtInt } from './format';
import { asnBytes, countryBytes, exitBytes } from './model';

/** The three sorts the "top exit IPs" chart offers (the table also offers last-seen). */
export const TOP_SORTS = ['traffic', 'times_used', 'seconds_used'] as const satisfies readonly ExitSort[];
export type TopSort = (typeof TOP_SORTS)[number];

export function countryData(rows: CountryStat[], lang: string): Datum[] {
  return rows.map((c) => ({ id: c.country, label: countryName(c.country, lang), value: countryBytes(c), sub: c.country }));
}
export function asnData(rows: AsnStat[]): Datum[] {
  return rows.map((a) => ({ id: `AS${a.asn}`, label: a.org ? `${a.org}` : `AS${a.asn}`, value: asnBytes(a), sub: `AS${a.asn}` }));
}

export function exitValue(r: ExitIpStat, sort: TopSort): number {
  return sort === 'traffic' ? exitBytes(r) : sort === 'times_used' ? r.times_used : r.seconds_used;
}
export function exitFormatter(sort: TopSort, lang: string): (n: number) => string {
  return sort === 'traffic' ? (n) => fmtBytes(n, lang) : sort === 'times_used' ? (n) => fmtInt(n, lang) : (n) => fmtDuration(n, lang);
}
/** Top exits by the chosen metric. The backend already sorted by it; we still re-sort and cut defensively. */
export function topExitData(rows: ExitIpStat[], sort: TopSort, lang: string, n = 10): Datum[] {
  return [...rows]
    .sort((a, b) => exitValue(b, sort) - exitValue(a, sort))
    .slice(0, n)
    .map((r) => ({
      id: r.ip,
      label: r.ip,
      value: exitValue(r, sort),
      sub: [r.country ? countryName(r.country, lang) : null, r.asn_org].filter(Boolean).join(' · ') || undefined,
    }));
}

export function endpointData(rows: EndpointStat[], n = 10): Datum[] {
  return [...rows]
    .sort((a, b) => b.bytes_in + b.bytes_out - (a.bytes_in + a.bytes_out))
    .slice(0, n)
    .map((e) => ({ id: e.id, label: e.name, value: e.bytes_in + e.bytes_out }));
}

/** Latency tiers exactly as the interface colours them: 0-350 good, 351-800 acceptable, above 800 poor. */
export function latencyBins(h: Histogram, tr: (k: 'good' | 'fair' | 'poor') => string): HistogramBin[] {
  return h.counts.map((value, i) => {
    const hi = h.bounds[i];
    const lo = i === 0 ? 0 : (h.bounds[i - 1] ?? 0) + 1;
    const tone: Tone = hi == null ? 'poor' : hi <= 350 ? 'good' : hi <= 800 ? 'fair' : 'poor';
    const label = hi == null ? `>${h.bounds[i - 1] ?? 0} ms` : `${lo}–${hi} ms`;
    return { id: `b${i}`, label, fullLabel: `${tr(tone === 'good' ? 'good' : tone === 'fair' ? 'fair' : 'poor')}: ${label}`, value, tone };
  });
}

export function uniquenessData(rate: number | null, changes: number, dup: number, labels: { unique: string; dup: string }): Datum[] {
  if (rate == null || changes <= 0) return [];
  const d = Math.min(changes, Math.max(0, dup));
  return [
    { id: 'unique', label: labels.unique, value: changes - d },
    { id: 'dup', label: labels.dup, value: d, color: 'var(--chart-sep)' },
  ];
}

/** Maps a series to the area chart's ms timestamps. */
export function seriesPoints(points: TimePoint[], pick: (p: TimePoint) => number) {
  return points.map((p) => ({ t: p.ts * 1000, v: pick(p) }));
}
