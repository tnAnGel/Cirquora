import type { Datum } from './types';

/** Finite number or 0 (charts never throw or draw NaN). */
export function safe(n: unknown): number {
  return typeof n === 'number' && Number.isFinite(n) ? n : 0;
}
/** Finite and >= 0 or 0. */
export function safePos(n: unknown): number {
  const v = safe(n);
  return v > 0 ? v : 0;
}

/** Palette colour for index i (wraps). */
export function paletteColor(i: number): string {
  return `var(--chart-${(((i % 8) + 8) % 8) + 1})`;
}
export const OTHER_COLOR = 'var(--chart-other)';

export interface Ticks {
  ticks: number[];
  min: number;
  max: number;
}

/** "Nice" 1/2/5 x 10^k axis ticks covering [min,max]. Degenerate or non-finite input gives a sane 0..1 axis. */
export function niceTicks(min: number, max: number, count = 5): Ticks {
  let lo = safe(min);
  let hi = safe(max);
  if (hi < lo) [lo, hi] = [hi, lo];
  if (hi === lo) {
    if (hi === 0) return { ticks: [0, 0.5, 1], min: 0, max: 1 };
    const pad = Math.abs(hi) * 0.5;
    lo -= pad;
    hi += pad;
  }
  const n = Math.max(2, count);
  const raw = (hi - lo) / (n - 1);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const step = (norm <= 1.5 ? 1 : norm <= 3 ? 2 : norm <= 7 ? 5 : 10) * mag;
  const start = Math.floor(lo / step) * step;
  const end = Math.ceil(hi / step) * step;
  const ticks: number[] = [];
  for (let v = start, i = 0; v <= end + step * 1e-9 && i < 50; v += step, i++) ticks.push(Math.round(v / step) * step);
  return { ticks, min: start, max: end };
}

/** Linear scale domain -> range. Zero-width domains map to the range midpoint. */
export function linear(d0: number, d1: number, r0: number, r1: number): (v: number) => number {
  const span = d1 - d0;
  if (!Number.isFinite(span) || span === 0) return () => (r0 + r1) / 2;
  const k = (r1 - r0) / span;
  return (v) => r0 + (safe(v) - d0) * k;
}

/** Fritsch-Carlson monotone cubic through the points (never overshoots, so a gradient area can't dip below 0). */
export function monotonePath(pts: [number, number][]): string {
  const n = pts.length;
  if (n === 0) return '';
  const f = (v: number) => (Math.round(v * 100) / 100).toString();
  if (n === 1) return `M${f(pts[0]![0])},${f(pts[0]![1])}`;
  if (n === 2) return `M${f(pts[0]![0])},${f(pts[0]![1])}L${f(pts[1]![0])},${f(pts[1]![1])}`;
  const dx: number[] = [];
  const m: number[] = [];
  for (let i = 0; i < n - 1; i++) {
    const w = pts[i + 1]![0] - pts[i]![0];
    dx.push(w);
    m.push(w === 0 ? 0 : (pts[i + 1]![1] - pts[i]![1]) / w);
  }
  const t: number[] = new Array<number>(n);
  t[0] = m[0]!;
  t[n - 1] = m[n - 2]!;
  for (let i = 1; i < n - 1; i++) t[i] = m[i - 1]! * m[i]! <= 0 ? 0 : (m[i - 1]! + m[i]!) / 2;
  for (let i = 0; i < n - 1; i++) {
    if (m[i] === 0) {
      t[i] = 0;
      t[i + 1] = 0;
      continue;
    }
    const a = t[i]! / m[i]!;
    const b = t[i + 1]! / m[i]!;
    const h = Math.hypot(a, b);
    if (h > 3) {
      t[i] = (3 * a * m[i]!) / h;
      t[i + 1] = (3 * b * m[i]!) / h;
    }
  }
  let d = `M${f(pts[0]![0])},${f(pts[0]![1])}`;
  for (let i = 0; i < n - 1; i++) {
    const w = dx[i]! / 3;
    d += `C${f(pts[i]![0] + w)},${f(pts[i]![1] + t[i]! * w)},${f(pts[i + 1]![0] - w)},${f(pts[i + 1]![1] - t[i + 1]! * w)},${f(pts[i + 1]![0])},${f(pts[i + 1]![1])}`;
  }
  return d;
}

/**
 * Largest-Triangle-Three-Buckets downsampling: keeps visual shape (peaks) with `threshold` points.
 * Input must be sorted by x. Returns the input unchanged when it is already small enough.
 */
export function lttb<T extends { t: number; v: number }>(data: T[], threshold: number): T[] {
  const n = data.length;
  if (threshold >= n || threshold < 3) return data;
  const out: T[] = [data[0]!];
  const every = (n - 2) / (threshold - 2);
  let a = 0;
  for (let i = 0; i < threshold - 2; i++) {
    const s = Math.floor((i + 1) * every) + 1;
    const e = Math.min(Math.floor((i + 2) * every) + 1, n);
    let avgT = 0;
    let avgV = 0;
    for (let j = s; j < e; j++) {
      avgT += data[j]!.t;
      avgV += data[j]!.v;
    }
    const len = Math.max(1, e - s);
    avgT /= len;
    avgV /= len;
    const rs = Math.floor(i * every) + 1;
    const re = Math.floor((i + 1) * every) + 1;
    const pa = data[a]!;
    let best = -1;
    let pick = rs;
    for (let j = rs; j < re; j++) {
      const area = Math.abs((pa.t - avgT) * (data[j]!.v - pa.v) - (pa.t - data[j]!.t) * (avgV - pa.v));
      if (area > best) {
        best = area;
        pick = j;
      }
    }
    out.push(data[pick]!);
    a = pick;
  }
  out.push(data[n - 1]!);
  return out;
}

/** Sanitise + sort a series by time, dropping non-finite timestamps and clamping values. */
export function cleanPoints(points: { t: number; v: number }[] | undefined): { t: number; v: number }[] {
  if (!points) return [];
  const out: { t: number; v: number }[] = [];
  for (const p of points) {
    if (p && Number.isFinite(p.t)) out.push({ t: p.t, v: safe(p.v) });
  }
  let sorted = true;
  for (let i = 1; i < out.length; i++) if (out[i]!.t < out[i - 1]!.t) sorted = false;
  return sorted ? out : out.sort((x, y) => x.t - y.t);
}

/** Index of the entry of ascending `xs` nearest to `x` (-1 when empty). */
export function nearestIndex(xs: number[], x: number): number {
  if (xs.length === 0) return -1;
  let lo = 0;
  let hi = xs.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (xs[mid]! < x) lo = mid + 1;
    else hi = mid;
  }
  if (lo > 0 && Math.abs(xs[lo - 1]! - x) <= Math.abs(xs[lo]! - x)) return lo - 1;
  return lo;
}

export interface Grouped extends Datum {
  /** Share of the total, 0..1. */
  share: number;
}

/**
 * Top-N + "Other" grouping: sorts by value desc, keeps the `n` largest positive entries, folds the rest into one
 * `other` entry (only when it is non-zero and there are more than n). Adds `share`. Palette colours are assigned
 * by rank; "Other" is neutral grey. Non-finite/negative values count as 0 and zero entries are dropped.
 */
export function groupTopN(data: Datum[], n: number, otherLabel: string, otherId = '__other'): Grouped[] {
  const items = (data ?? [])
    .map((d) => ({ ...d, value: safePos(d.value) }))
    .filter((d) => d.value > 0)
    .sort((a, b) => b.value - a.value);
  const total = items.reduce((s, d) => s + d.value, 0);
  const keep = Math.max(1, Math.floor(n));
  const head = items.slice(0, items.length > keep ? keep : items.length);
  const rest = items.length > keep ? items.slice(keep) : [];
  const out: Datum[] = head.map((d, i) => ({ ...d, color: d.color ?? paletteColor(i) }));
  if (rest.length > 0) {
    out.push({ id: otherId, label: otherLabel, value: rest.reduce((s, d) => s + d.value, 0), color: OTHER_COLOR, sub: `${rest.length}` });
  }
  return out.map((d) => ({ ...d, share: total > 0 ? d.value / total : 0 }));
}

const MIN = 60_000;
const HR = 3_600_000;
const DY = 86_400_000;
const TIME_STEPS = [MIN, 5 * MIN, 15 * MIN, 30 * MIN, HR, 3 * HR, 6 * HR, 12 * HR, DY, 2 * DY, 7 * DY, 14 * DY, 30 * DY, 90 * DY, 365 * DY];

/** Calendar-aligned time ticks (local time for steps up to a day) with at most `target` entries inside [t0, t1]. */
export function timeTicks(t0: number, t1: number, target: number): number[] {
  if (!Number.isFinite(t0) || !Number.isFinite(t1) || t1 <= t0) return Number.isFinite(t0) ? [t0] : [];
  const want = Math.max(2, target);
  const step = TIME_STEPS.find((s) => (t1 - t0) / s <= want) ?? TIME_STEPS[TIME_STEPS.length - 1]!;
  const off = step <= DY ? -new Date(t0).getTimezoneOffset() * MIN : 0;
  const out: number[] = [];
  for (let t = Math.ceil((t0 + off) / step) * step - off; t <= t1 && out.length < 50; t += step) out.push(t);
  return out.length > 0 ? out : [t0, t1];
}
