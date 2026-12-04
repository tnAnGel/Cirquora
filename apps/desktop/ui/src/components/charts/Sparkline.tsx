import { useId, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { linear, monotonePath, safe } from './scale';
import type { ValueFormatter } from './types';
import { formatCompact } from './format';

export interface SparklineProps {
  /** Values oldest -> newest. Non-finite values become 0; fewer than 2 points draw a flat baseline. */
  values: number[];
  /** CSS colour (default: accent). */
  color?: string;
  /** Pixel height (default 28); width fills the container. */
  height?: number;
  /** Gradient fill under the line (default true). */
  fill?: boolean;
  /** Formatter for the accessible summary (default compact number). */
  format?: ValueFormatter;
  /** Override for the accessible label. */
  ariaLabel?: string;
  className?: string;
}

/** Tiny trend line for KPI cards. Stretches to the container width, strokes stay crisp (non-scaling). */
export function Sparkline({ values, color = 'var(--chart-1)', height = 28, fill = true, format, ariaLabel, className }: SparklineProps) {
  const { t } = useTranslation();
  const uid = useId().replace(/:/g, '');
  const fmt = format ?? ((n: number) => formatCompact(n));
  const v = useMemo(() => (values ?? []).map(safe), [values]);
  const W = 100;
  const pad = 2;
  const { line, area } = useMemo(() => {
    if (v.length < 2) return { line: `M0,${height - pad}L${W},${height - pad}`, area: '' };
    const lo = Math.min(...v);
    const hi = Math.max(...v);
    const sx = linear(0, v.length - 1, 0, W);
    const sy = linear(lo === hi ? lo - 1 : lo, lo === hi ? hi + 1 : hi, height - pad, pad);
    const xy = v.map((y, i) => [sx(i), sy(y)] as [number, number]);
    const line = monotonePath(xy);
    return { line, area: `${line}L${W},${height}L0,${height}Z` };
  }, [v, height]);
  const label = ariaLabel ?? (v.length === 0 ? t('charts.sparkEmpty') : t('charts.sparkSummary', { n: v.length, first: fmt(v[0]!), last: fmt(v[v.length - 1]!) }));
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${W} ${height}`} preserveAspectRatio="none" className={className} style={{ width: '100%', height, display: 'block' }}>
      {fill && area && (
        <>
          <defs>
            <linearGradient id={`${uid}-g`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor={color} stopOpacity={0.3} />
              <stop offset="100%" stopColor={color} stopOpacity={0} />
            </linearGradient>
          </defs>
          <path d={area} fill={`url(#${uid}-g)`} />
        </>
      )}
      <path d={line} fill="none" stroke={v.length < 2 ? 'var(--chart-grid)' : color} strokeWidth={1.75} vectorEffect="non-scaling-stroke" strokeLinejoin="round" strokeLinecap="round" />
    </svg>
  );
}
