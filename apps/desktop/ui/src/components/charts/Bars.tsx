import { useId, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import './chart-tokens.css';
import { cn } from '@/components/ui/cn';
import { ChartTooltip } from './ChartTooltip';
import { PlotSlider } from './PlotSlider';
import { formatCompact, formatNumber } from './format';
import { linear, niceTicks, paletteColor, safePos } from './scale';
import type { Tone, ValueFormatter } from './types';
import { useChartSize } from './useChartSize';

export interface BarCategory {
  id: string;
  /** X-axis label (thinned automatically when crowded). */
  label: string;
  /** Longer label for tooltip / table (default: `label`). */
  fullLabel?: string;
}
export interface BarSeries {
  id: string;
  label: string;
  color?: string;
  /** One value per category (missing -> 0; NaN/negative -> 0). */
  values: number[];
}

export interface BarsProps {
  categories: BarCategory[];
  series: BarSeries[];
  /** Chart name for the aria summary / slider. */
  title: string;
  /** Stack series instead of grouping them side by side. */
  stacked?: boolean;
  /** Plot height in px (default 200). */
  height?: number;
  format?: ValueFormatter;
  axisFormat?: ValueFormatter;
  /** Per-category tone (single-series use, e.g. latency tiers): colours with ok/warn/danger AND a hatch pattern, so tone is not colour-only. */
  tones?: Tone[];
  /** Print the value above each bar when it fits. */
  valueLabels?: boolean;
  /** Called when a column is clicked / activated with Enter. */
  onSelect?: (categoryId: string) => void;
  className?: string;
}

const M = { top: 14, right: 8, bottom: 26 };
const TONE_COLOR: Record<Tone, string> = { good: 'var(--c-ok)', fair: 'var(--c-warn)', poor: 'var(--c-danger)', neutral: 'var(--chart-other)' };

/** Vertical columns (grouped or stacked) with nice y axis, hover/keyboard tooltip and thinned x labels. */
export function Bars({ categories, series, title, stacked, height = 200, format, axisFormat, tones, valueLabels, onSelect, className }: BarsProps) {
  const { t } = useTranslation();
  const uid = useId().replace(/:/g, '');
  const [ref, size] = useChartSize<HTMLDivElement>(480);
  const fmt: ValueFormatter = format ?? ((n) => formatNumber(n));
  const afmt: ValueFormatter = axisFormat ?? format ?? ((n) => formatCompact(n));
  const [idx, setIdx] = useState<number | null>(null);
  const [py, setPy] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);

  const n = categories.length;
  const ser = useMemo(
    () => series.map((s, i) => ({ ...s, color: s.color ?? paletteColor(i), vals: categories.map((_, k) => safePos(s.values?.[k])) })),
    [series, categories],
  );
  const totals = useMemo(() => categories.map((_, k) => ser.reduce((a, s) => a + s.vals[k]!, 0)), [categories, ser]);
  const vmax = stacked ? Math.max(0, ...totals) : Math.max(0, ...ser.flatMap((s) => s.vals));
  const y = useMemo(() => niceTicks(0, vmax > 0 ? vmax : 1, 5), [vmax]);

  const W = size.width;
  const yl = y.ticks.map((v) => afmt(v));
  const left = Math.min(96, Math.max(34, Math.max(...yl.map((l) => l.length), 2) * 6.4 + 12));
  const pw = Math.max(40, W - left - M.right);
  const ph = Math.max(50, height - M.top - M.bottom);
  const sy = linear(y.min, y.max, M.top + ph, M.top);
  const band = n > 0 ? pw / n : pw;
  const groupW = Math.min(band * 0.72, 64 * (stacked ? 1 : Math.max(1, ser.length)));
  const barW = stacked ? groupW : Math.max(2, groupW / Math.max(1, ser.length) - 1.5);
  const maxLabelChars = Math.max(1, ...categories.map((c) => c.label.length));
  const every = Math.max(1, Math.ceil((maxLabelChars * 6.4 + 10) / Math.max(1, band)));
  const empty = n === 0 || vmax <= 0;

  const cur = idx != null && idx < n ? idx : null;
  const catLabel = (k: number) => categories[k]?.fullLabel ?? categories[k]?.label ?? '';
  const rows = cur != null ? ser.map((s) => ({ color: s.color, label: s.label, value: fmt(s.vals[cur]!), shape: 'square' as const })) : [];
  if (cur != null && stacked && ser.length > 1) rows.push({ color: 'transparent', label: t('charts.total'), value: fmt(totals[cur]!), shape: 'square' });
  const spoken = cur != null ? `${catLabel(cur)}. ${rows.map((r) => `${r.label} ${r.value}`).join(', ')}` : '';
  const topIdx = totals.length ? totals.indexOf(Math.max(...totals)) : -1;
  const summary =
    empty || topIdx < 0 ? t('charts.seriesEmpty', { title }) : t('charts.barsSummary', { title, count: n, top: `${catLabel(topIdx)} ${fmt(stacked ? totals[topIdx]! : Math.max(...ser.map((s) => s.vals[topIdx]!)))}` });

  const tone = (k: number): Tone | undefined => tones?.[k];

  return (
    <div ref={ref} className={cn('relative w-full select-none', className)} style={{ height }}>
      <svg role="img" aria-label={summary} width={W} height={height} className="block overflow-visible">
        <defs>
          <pattern id={`${uid}-fair`} patternUnits="userSpaceOnUse" width="7" height="7" patternTransform="rotate(45)">
            <line x1="0" y1="0" x2="0" y2="7" stroke="var(--chart-sep)" strokeWidth="2.5" opacity="0.7" />
          </pattern>
          <pattern id={`${uid}-poor`} patternUnits="userSpaceOnUse" width="6" height="6">
            <circle cx="3" cy="3" r="1.4" fill="var(--chart-sep)" opacity="0.75" />
          </pattern>
        </defs>
        {y.ticks.map((v, i) => (
          <g key={v}>
            <line x1={left} x2={left + pw} y1={sy(v)} y2={sy(v)} stroke="var(--chart-grid)" strokeDasharray={v === 0 ? undefined : '3 4'} />
            <text x={left - 8} y={sy(v)} dy="0.32em" textAnchor="end" fontSize={11} fill="var(--chart-axis)" className="mono">
              {yl[i]}
            </text>
          </g>
        ))}
        {categories.map((c, k) => {
          const cx = left + band * k + band / 2;
          let acc = 0;
          const tn = tone(k);
          return (
            <g key={c.id} opacity={cur != null && cur !== k ? 0.55 : 1} style={{ transition: 'opacity 120ms' }}>
              {ser.map((s, si) => {
                const v = s.vals[k]!;
                const h = Math.max(0, sy(0) - sy(v));
                const x = stacked ? cx - barW / 2 : cx - groupW / 2 + si * (barW + 1.5);
                const yTop = stacked ? sy(acc + v) : sy(v);
                acc += v;
                if (v <= 0) return null;
                const fill = tn ? TONE_COLOR[tn] : s.color;
                return (
                  <g key={s.id}>
                    <rect x={x} y={yTop} width={barW} height={h} rx={2} fill={fill} stroke={stacked ? 'var(--chart-sep)' : undefined} strokeWidth={stacked ? 1 : 0} className="cq-bar-rise" />
                    {tn === 'fair' && <rect x={x} y={yTop} width={barW} height={h} rx={2} fill={`url(#${uid}-fair)`} />}
                    {tn === 'poor' && <rect x={x} y={yTop} width={barW} height={h} rx={2} fill={`url(#${uid}-poor)`} />}
                  </g>
                );
              })}
              {valueLabels && totals[k]! > 0 && band > 36 && (
                <text x={cx} y={sy(stacked ? totals[k]! : Math.max(...ser.map((s) => s.vals[k]!))) - 5} textAnchor="middle" fontSize={11} fill="var(--c-fg)" className="mono">
                  {fmt(stacked ? totals[k]! : Math.max(...ser.map((s) => s.vals[k]!)))}
                </text>
              )}
              {k % every === 0 && (
                <text x={cx} y={M.top + ph + 16} textAnchor="middle" fontSize={11} fill="var(--chart-axis)">
                  {c.label}
                </text>
              )}
            </g>
          );
        })}
        {cur != null && <rect x={left + band * cur} y={M.top} width={band} height={ph} fill="var(--c-hover)" opacity={0.25} pointerEvents="none" />}
      </svg>
      {empty && (
        <div className="pointer-events-none absolute flex items-center justify-center text-sm text-fg-subtle" style={{ left, top: M.top, width: pw, height: ph }}>
          {t('charts.noData')}
        </div>
      )}
      <PlotSlider
        rect={{ left, top: M.top, width: pw, height: ph }}
        count={n}
        index={cur}
        onIndex={(i) => {
          setIdx(i);
          setPy(null);
        }}
        onPointer={(pt) => {
          if (!pt) {
            if (!focused) setIdx(null);
            setPy(null);
            return;
          }
          setIdx(Math.max(0, Math.min(n - 1, Math.floor(pt.x / band))));
          setPy(pt.y + M.top);
        }}
        onFocusChange={(f) => {
          setFocused(f);
          setIdx(f ? (i) => i ?? 0 : null);
        }}
        onClick={onSelect && cur != null ? () => onSelect(categories[cur]!.id) : undefined}
        label={title}
        valueText={spoken}
      />
      {cur != null && (
        <ChartTooltip x={left + band * cur + band / 2} y={py ?? M.top + ph / 2} width={W} height={height} title={catLabel(cur)} rows={rows.map((r) => (r.color === 'transparent' ? { ...r, color: undefined } : r))} />
      )}
    </div>
  );
}

