import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import './chart-tokens.css';
import { cn } from '@/components/ui/cn';
import { ChartTooltip } from './ChartTooltip';
import { PlotSlider } from './PlotSlider';
import { formatNumber, hourLabel as defaultHourLabel, weekdayNames } from './format';
import { safePos } from './scale';
import type { ValueFormatter } from './types';
import { useChartSize } from './useChartSize';

export interface HeatmapProps {
  /** 7 rows (weekdays, first = `weekStartsOn`) x 24 columns (hours). Missing cells are 0; NaN/negative -> 0. */
  values: number[][];
  title: string;
  /** What the numbers are ("Connections"), used in tooltips and the table. */
  valueLabel: string;
  format?: ValueFormatter;
  /** 1 = Monday first (default), 0 = Sunday first. */
  weekStartsOn?: 0 | 1;
  /** Localised weekday labels (7). Default: Intl short names in the active language. */
  dayLabels?: string[];
  /** Hour label for tooltips (default "14:00"). */
  hourLabel?: (h: number) => string;
  className?: string;
}

const LEVELS = [0.2, 0.4, 0.62, 0.82, 1];
const LABEL_W = 34;
const M = { top: 4, bottom: 18 };

/** 7x24 activity heatmap with a 5-step intensity scale, legend, tooltips and arrow-key navigation. */
export function Heatmap({ values, title, valueLabel, format, weekStartsOn = 1, dayLabels, hourLabel = defaultHourLabel, className }: HeatmapProps) {
  const { t, i18n } = useTranslation();
  const fmt: ValueFormatter = format ?? ((n) => formatNumber(n));
  const [ref, size] = useChartSize<HTMLDivElement>(480);
  const [idx, setIdx] = useState<number | null>(null);
  const [pt, setPt] = useState<{ x: number; y: number } | null>(null);
  const [focused, setFocused] = useState(false);

  const days = useMemo(() => (dayLabels && dayLabels.length >= 7 ? dayLabels : weekdayNames(i18n.language, weekStartsOn)), [dayLabels, i18n.language, weekStartsOn]);
  const grid = useMemo(() => Array.from({ length: 7 }, (_, d) => Array.from({ length: 24 }, (_, h) => safePos(values?.[d]?.[h]))), [values]);
  const max = useMemo(() => Math.max(0, ...grid.flat()), [grid]);

  const W = size.width;
  const pw = Math.max(120, W - LABEL_W);
  const cw = pw / 24;
  const ch = Math.max(14, Math.min(26, cw));
  const ph = ch * 7;
  const H = M.top + ph + M.bottom;
  const level = (v: number) => (v <= 0 || max <= 0 ? -1 : Math.min(4, Math.floor((v / max) * 5 - 1e-9)));
  const empty = max <= 0;

  const cur = idx;
  const cd = cur != null ? Math.floor(cur / 24) : 0;
  const chh = cur != null ? cur % 24 : 0;
  const curVal = cur != null ? grid[cd]![chh]! : 0;
  const cellText = cur != null ? t('charts.heatCell', { day: days[cd], hour: hourLabel(chh) }) : '';
  let peak = 0;
  for (let i = 1; i < 168; i++) if (grid[Math.floor(i / 24)]![i % 24]! > grid[Math.floor(peak / 24)]![peak % 24]!) peak = i;
  const summary = empty
    ? t('charts.seriesEmpty', { title })
    : t('charts.heatSummary', { title, peak: `${days[Math.floor(peak / 24)]} ${hourLabel(peak % 24)}, ${fmt(grid[Math.floor(peak / 24)]![peak % 24]!)}` });
  const hourEvery = pw < 360 ? 6 : pw < 560 ? 3 : 2;

  return (
    <div className={cn('w-full select-none', className)}>
      <div ref={ref} className="relative w-full" style={{ height: H }}>
        <svg role="img" aria-label={summary} width={W} height={H} className="block overflow-visible">
          {days.slice(0, 7).map((d, r) => (
            <text key={r} x={LABEL_W - 8} y={M.top + r * ch + ch / 2} dy="0.32em" textAnchor="end" fontSize={11} fill="var(--chart-axis)">
              {d}
            </text>
          ))}
          {Array.from({ length: 24 }, (_, h) =>
            h % hourEvery === 0 ? (
              <text key={h} x={LABEL_W + h * cw + cw / 2} y={M.top + ph + 13} textAnchor="middle" fontSize={11} fill="var(--chart-axis)" className="mono">
                {String(h).padStart(2, '0')}
              </text>
            ) : null,
          )}
          {grid.map((row, d) =>
            row.map((v, h) => {
              const lv = level(v);
              const x = LABEL_W + h * cw + 1;
              const y = M.top + d * ch + 1;
              return (
                <g key={`${d}-${h}`}>
                  <rect x={x} y={y} width={Math.max(1, cw - 2)} height={ch - 2} rx={3} fill="var(--chart-cell)" />
                  {lv >= 0 && <rect x={x} y={y} width={Math.max(1, cw - 2)} height={ch - 2} rx={3} fill="var(--chart-heat)" opacity={LEVELS[lv]} />}
                </g>
              );
            }),
          )}
          {cur != null && <rect x={LABEL_W + chh * cw + 0.5} y={M.top + cd * ch + 0.5} width={Math.max(1, cw - 1)} height={ch - 1} rx={3} fill="none" stroke="var(--c-fg)" strokeWidth={1.5} pointerEvents="none" />}
        </svg>
        <PlotSlider
          rect={{ left: LABEL_W, top: M.top, width: pw, height: ph }}
          count={168}
          index={cur}
          rowStep={24}
          onIndex={(i) => {
            setIdx(i);
            setPt({ x: LABEL_W + (i % 24) * cw + cw / 2, y: M.top + Math.floor(i / 24) * ch + ch / 2 });
          }}
          onPointer={(p) => {
            if (!p) {
              if (!focused) setIdx(null);
              setPt(null);
              return;
            }
            const h = Math.max(0, Math.min(23, Math.floor(p.x / cw)));
            const d = Math.max(0, Math.min(6, Math.floor(p.y / ch)));
            setIdx(d * 24 + h);
            setPt({ x: LABEL_W + h * cw + cw / 2, y: M.top + d * ch + ch / 2 });
          }}
          onFocusChange={(f) => {
            setFocused(f);
            if (f) {
              setIdx((i) => i ?? 0);
              setPt((p) => p ?? { x: LABEL_W + cw / 2, y: M.top + ch / 2 });
            } else setIdx(null);
          }}
          label={title}
          valueText={cur != null ? `${cellText}: ${fmt(curVal)}` : ''}
        />
        {cur != null && pt && <ChartTooltip x={pt.x} y={pt.y} width={W} height={H} title={cellText} rows={[{ label: valueLabel, value: fmt(curVal), color: 'var(--chart-heat)' }]} />}
      </div>
      <div className="mt-2 flex items-center justify-end gap-2 text-xs text-fg-subtle" aria-hidden>
        <span className="mono">0</span>
        <span>{t('charts.heatLow')}</span>
        <span className="flex gap-0.5">
          <span className="size-3 rounded-[3px]" style={{ background: 'var(--chart-cell)' }} />
          {LEVELS.map((o) => (
            <span key={o} className="relative size-3 overflow-hidden rounded-[3px]" style={{ background: 'var(--chart-cell)' }}>
              <span className="absolute inset-0" style={{ background: 'var(--chart-heat)', opacity: o }} />
            </span>
          ))}
        </span>
        <span>{t('charts.heatHigh')}</span>
        <span className="mono">{fmt(max)}</span>
      </div>
    </div>
  );
}
