import { formatNumber, formatPercent, formatTimeFull, weekdayNames, hourLabel } from './format';
import { cleanPoints, groupTopN, safePos } from './scale';
import type { BarCategory, BarSeries } from './Bars';
import type { ChartTable, Datum, TimeSeries, ValueFormatter } from './types';

/**
 * Builders for the accessible text alternative ("View as table"). They take exactly the data the chart takes,
 * so chart and table can never disagree. Pass the result to `ChartCard`'s `table` prop.
 */

/** Ranked list / donut data -> Label | Value | Share (sorted by value, zero rows dropped). */
export function rankedTable(caption: string, data: Datum[], headers: { label: string; value: string; share: string }, format: ValueFormatter = (n) => formatNumber(n), lang?: string): ChartTable {
  const rows = (data ?? []).map((d) => ({ d, v: safePos(d.value) })).sort((a, b) => b.v - a.v);
  const total = rows.reduce((s, r) => s + r.v, 0);
  return {
    caption,
    columns: [headers.label, headers.value, headers.share],
    rows: rows.map((r) => [r.d.label, format(r.v), total > 0 ? formatPercent(r.v / total, lang) : '–']),
  };
}

/** Donut data after top-N grouping (what the ring actually shows). */
export function donutTable(caption: string, data: Datum[], maxSegments: number, otherLabel: string, headers: { label: string; value: string; share: string }, format: ValueFormatter = (n) => formatNumber(n), lang?: string): ChartTable {
  const g = groupTopN(data, maxSegments, otherLabel);
  return { caption, columns: [headers.label, headers.value, headers.share], rows: g.map((d) => [d.label, format(d.value), formatPercent(d.share, lang)]) };
}

/** Time series -> Time | series1 | series2 ... (union of timestamps, undecimated, newest last). */
export function seriesTable(caption: string, timeHeader: string, series: TimeSeries[], format: ValueFormatter = (n) => formatNumber(n), lang?: string): ChartTable {
  const cleaned = series.map((s) => cleanPoints(s.points));
  const times = [...new Set(cleaned.flatMap((p) => p.map((q) => q.t)))].sort((a, b) => a - b);
  const span = times.length > 1 ? times[times.length - 1]! - times[0]! : 0;
  const lookup = cleaned.map((p) => new Map(p.map((q) => [q.t, q.v])));
  return {
    caption,
    columns: [timeHeader, ...series.map((s) => s.label)],
    rows: times.map((tm) => [formatTimeFull(tm, span, lang), ...lookup.map((m) => (m.has(tm) ? format(m.get(tm)!) : '–'))]),
  };
}

/** Bars / histogram -> Category | series... */
export function barsTable(caption: string, categoryHeader: string, categories: BarCategory[], series: BarSeries[], format: ValueFormatter = (n) => formatNumber(n)): ChartTable {
  return {
    caption,
    columns: [categoryHeader, ...series.map((s) => s.label)],
    rows: categories.map((c, k) => [c.fullLabel ?? c.label, ...series.map((s) => format(safePos(s.values?.[k])))]),
  };
}

/** 7x24 heatmap -> one row per weekday, 24 hour columns. */
export function heatmapTable(caption: string, dayHeader: string, values: number[][], format: ValueFormatter = (n) => formatNumber(n), lang?: string, weekStartsOn: 0 | 1 = 1, dayLabels?: string[]): ChartTable {
  const days = dayLabels && dayLabels.length >= 7 ? dayLabels : weekdayNames(lang, weekStartsOn);
  return {
    caption,
    columns: [dayHeader, ...Array.from({ length: 24 }, (_, h) => hourLabel(h))],
    rows: Array.from({ length: 7 }, (_, d) => [days[d]!, ...Array.from({ length: 24 }, (_, h) => format(safePos(values?.[d]?.[h])))]),
  };
}
