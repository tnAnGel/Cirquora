import { useId, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import './chart-tokens.css';
import { cn } from '@/components/ui/cn';
import { ChartTooltip } from './ChartTooltip';
import { PlotSlider } from './PlotSlider';
import { formatCompact, formatTimeFull, formatTimeTick } from './format';
import { cleanPoints, linear, lttb, monotonePath, nearestIndex, niceTicks, paletteColor, safe, timeTicks } from './scale';
import type { TimeSeries, TooltipExtraRow, ValueFormatter } from './types';
import { useChartSize } from './useChartSize';

export interface AreaChartProps {
  /** One or more series (e.g. in / out). Points need not be sorted; non-finite values are clamped to 0. */
  series: TimeSeries[];
  /** Chart name for the `aria-label` summary and the keyboard slider. */
  title: string;
  /** Plot height in px (default 220). Width follows the container (320-1400 px). */
  height?: number;
  /** Value formatter for tooltip and summary (e.g. `formatBytesL`). Default: localised number. */
  format?: ValueFormatter;
  /** Y-axis tick formatter (default: `format`, falling back to compact numbers). */
  axisFormat?: ValueFormatter;
  /** 'area' (gradient fill, default) or 'line'. */
  variant?: 'area' | 'line';
  /** Decimate each series with LTTB above this many points (default 500). */
  maxPoints?: number;
  /** Extra tooltip rows for a timestamp (e.g. connections, identity changes). Called with the hovered point's `t`. */
  tooltipExtra?: (tMs: number) => TooltipExtraRow[] | undefined;
  /** Fix the time domain (Unix ms), e.g. to show the full selected range even if data is sparse. */
  xDomain?: [number, number];
  /** Lower bound of the y axis (default 0). */
  yMin?: number;
  className?: string;
}

const DASHES = ['', '6 3', '2 3', '8 3 2 3'];
const M = { top: 10, right: 12, bottom: 24 };

/** Time-series area (or line) chart: smooth monotone curve, nice axes, crosshair + tooltip with all series, keyboard navigation, LTTB decimation. */
export function AreaChart({ series, title, height = 220, format, axisFormat, variant = 'area', maxPoints = 500, tooltipExtra, xDomain, yMin = 0, className }: AreaChartProps) {
  const { t } = useTranslation();
  const uid = useId().replace(/:/g, '');
  const [ref, size] = useChartSize<HTMLDivElement>(480);
  const fmt: ValueFormatter = format ?? ((n) => formatCompact(n));
  const afmt: ValueFormatter = axisFormat ?? format ?? ((n) => formatCompact(n));
  const [idx, setIdx] = useState<number | null>(null);
  const [py, setPy] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);

  const data = useMemo(
    () =>
      series.map((s, i) => ({
        id: s.id,
        label: s.label,
        color: s.color ?? paletteColor(i),
        dash: DASHES[i % DASHES.length]!,
        pts: lttb(cleanPoints(s.points), Math.max(3, maxPoints)),
      })),
    [series, maxPoints],
  );

  const primary = useMemo(() => data.reduce<(typeof data)[number]['pts']>((best, s) => (s.pts.length > best.length ? s.pts : best), []), [data]);
  const nPts = primary.length;
  const primaryT = useMemo(() => primary.map((p) => p.t), [primary]);

  const dom = useMemo(() => {
    let t0 = Infinity;
    let t1 = -Infinity;
    let v0 = Math.min(0, safe(yMin));
    let v1 = -Infinity;
    for (const s of data) {
      for (const p of s.pts) {
        if (p.t < t0) t0 = p.t;
        if (p.t > t1) t1 = p.t;
        if (p.v > v1) v1 = p.v;
        if (p.v < v0) v0 = p.v;
      }
    }
    if (xDomain && Number.isFinite(xDomain[0]) && Number.isFinite(xDomain[1]) && xDomain[1] > xDomain[0]) [t0, t1] = xDomain;
    if (!Number.isFinite(t0)) [t0, t1] = [0, 1];
    if (t1 === t0) [t0, t1] = [t0 - 30 * 60_000, t1 + 30 * 60_000];
    const y = niceTicks(safe(yMin) > v0 ? safe(yMin) : v0, Number.isFinite(v1) && v1 > 0 ? v1 : 1, 5);
    return { t0, t1, y };
  }, [data, xDomain, yMin]);

  const W = size.width;
  const yLabels = dom.y.ticks.map((v) => afmt(v));
  const left = Math.min(96, Math.max(34, Math.max(...yLabels.map((l) => l.length), 2) * 6.4 + 12));
  const pw = Math.max(40, W - left - M.right);
  const ph = Math.max(60, height - M.top - M.bottom);
  const sx = linear(dom.t0, dom.t1, left, left + pw);
  const sy = linear(dom.y.min, dom.y.max, M.top + ph, M.top);
  const span = dom.t1 - dom.t0;
  const xTicks = useMemo(() => timeTicks(dom.t0, dom.t1, Math.max(2, Math.floor(pw / 90))), [dom.t0, dom.t1, pw]);
  const base = sy(Math.max(dom.y.min, 0));

  const paths = useMemo(
    () =>
      data.map((s) => {
        const xy = s.pts.map((p) => [sx(p.t), sy(p.v)] as [number, number]);
        const line = monotonePath(xy);
        const area = xy.length > 1 ? `${line}L${xy[xy.length - 1]![0].toFixed(1)},${base.toFixed(1)}L${xy[0]![0].toFixed(1)},${base.toFixed(1)}Z` : '';
        return { line, area, xy };
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [data, W, height, dom.t0, dom.t1, dom.y.min, dom.y.max, left],
  );

  const empty = nPts === 0;
  const cur = idx != null && idx < nPts ? idx : null;
  const curT = cur != null ? primary[cur]!.t : null;
  const rows =
    curT != null
      ? data
          .filter((s) => s.pts.length > 0)
          .map((s) => {
            const p = s.pts[nearestIndex(s.pts.map((q) => q.t), curT)]!;
            return { color: s.color, label: s.label, value: fmt(p.v), shape: s.dash ? ('dash' as const) : ('line' as const), p };
          })
      : [];
  const extra = curT != null ? (tooltipExtra?.(curT) ?? []) : [];
  const when = curT != null ? formatTimeFull(curT, span) : '';
  const spoken = curT != null ? `${when}. ${[...rows, ...extra].map((r) => `${r.label} ${r.value}`).join(', ')}` : '';

  const last = data
    .filter((s) => s.pts.length > 0)
    .map((s) => `${s.label} ${fmt(s.pts[s.pts.length - 1]!.v)}`)
    .join(', ');
  const summary = empty
    ? t('charts.seriesEmpty', { title })
    : t('charts.seriesSummary', { title, series: data.length, points: nPts, from: formatTimeFull(dom.t0, span), to: formatTimeFull(dom.t1, span), last });

  const onPointer = (pt: { x: number; y: number } | null) => {
    if (!pt) {
      if (!focused) setIdx(null);
      setPy(null);
      return;
    }
    setIdx(nearestIndex(primaryT, dom.t0 + (pt.x / pw) * span));
    setPy(pt.y + M.top);
  };

  const cx = cur != null ? sx(primary[cur]!.t) : 0;

  return (
    <div ref={ref} className={cn('relative w-full select-none', className)} style={{ height }}>
      <svg role="img" aria-label={summary} width={W} height={height} className="block overflow-visible">
        <defs>
          {data.map((s, i) => (
            <linearGradient key={s.id} id={`${uid}-g${i}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor={s.color} stopOpacity={0.3} />
              <stop offset="100%" stopColor={s.color} stopOpacity={0} />
            </linearGradient>
          ))}
          <clipPath id={`${uid}-c`}>
            <rect x={left} y={M.top - 2} width={pw} height={ph + 4} />
          </clipPath>
        </defs>
        {dom.y.ticks.map((v, i) => (
          <g key={v}>
            <line x1={left} x2={left + pw} y1={sy(v)} y2={sy(v)} stroke="var(--chart-grid)" strokeWidth={1} strokeDasharray={v === 0 ? undefined : '3 4'} />
            <text x={left - 8} y={sy(v)} dy="0.32em" textAnchor="end" fontSize={11} fill="var(--chart-axis)" className="mono">
              {yLabels[i]}
            </text>
          </g>
        ))}
        {!empty && xTicks.map((tk, i) => (
          <text key={tk} x={sx(tk)} y={M.top + ph + 16} textAnchor={i === 0 && sx(tk) - left < 20 ? 'start' : i === xTicks.length - 1 && left + pw - sx(tk) < 20 ? 'end' : 'middle'} fontSize={11} fill="var(--chart-axis)">
            {formatTimeTick(tk, span)}
          </text>
        ))}
        {!empty && (
          <g clipPath={`url(#${uid}-c)`} className="cq-chart-fade">
            {variant === 'area' && paths.map((p, i) => p.area && <path key={`a${data[i]!.id}`} d={p.area} fill={`url(#${uid}-g${i})`} />)}
            {paths.map((p, i) => (
              <path key={`l${data[i]!.id}`} d={p.line} fill="none" stroke={data[i]!.color} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" strokeDasharray={data[i]!.dash || undefined} />
            ))}
            {paths.map((p, i) => p.xy.length === 1 && <circle key={`d${data[i]!.id}`} cx={p.xy[0]![0]} cy={p.xy[0]![1]} r={3.5} fill={data[i]!.color} />)}
          </g>
        )}
        {cur != null && (
          <g pointerEvents="none">
            <line x1={cx} x2={cx} y1={M.top} y2={M.top + ph} stroke="var(--chart-axis)" strokeWidth={1} strokeDasharray="2 3" />
            {rows.map((r, i) => (
              <circle key={i} cx={sx(r.p.t)} cy={sy(r.p.v)} r={4} fill={r.color} stroke="var(--c-surface)" strokeWidth={2} />
            ))}
          </g>
        )}
      </svg>
      {empty && (
        <div className="pointer-events-none absolute flex items-center justify-center text-sm text-fg-subtle" style={{ left, top: M.top, width: pw, height: ph }}>
          {t('charts.noData')}
        </div>
      )}
      <PlotSlider
        rect={{ left, top: M.top, width: pw, height: ph }}
        count={nPts}
        index={cur}
        onIndex={(i) => {
          setIdx(i);
          setPy(null);
        }}
        onPointer={onPointer}
        onFocusChange={(f) => {
          setFocused(f);
          if (f) setIdx((i) => i ?? nPts - 1);
          else setIdx(null);
        }}
        label={title}
        valueText={spoken}
      />
      {cur != null && (
        <ChartTooltip
          x={cx}
          y={py ?? M.top + ph / 2}
          width={W}
          height={height}
          title={when}
          rows={[...rows, ...extra.map((e) => ({ label: e.label, value: e.value }))]}
        />
      )}
    </div>
  );
}

/** Same as `AreaChart` with `variant="line"` (no fill). */
export function LineChart(props: Omit<AreaChartProps, 'variant'>) {
  return <AreaChart {...props} variant="line" />;
}
