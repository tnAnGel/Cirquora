import { useId, useMemo, useRef, useState } from 'react';
import type { PointerEvent as RPointerEvent, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import './chart-tokens.css';
import { cn } from '@/components/ui/cn';
import { ChartTooltip } from './ChartTooltip';
import { formatNumber, formatPercent } from './format';
import { groupTopN, paletteColor, safePos } from './scale';
import type { Datum, ValueFormatter } from './types';
import type { Grouped } from './scale';
import { useChartSize } from './useChartSize';

export interface DonutProps {
  /** Segments (any order; zero/NaN/negative values are dropped). */
  data: Datum[];
  /** Chart name, used in the `aria-label` summary. */
  title: string;
  /** Value formatter for legend, tooltip and total (default: localised number). */
  format?: ValueFormatter;
  /** Fold everything beyond the N largest into an "Other" segment (default: no grouping). */
  maxSegments?: number;
  /** Text under the centre value (default: the localised "Total"). */
  centerLabel?: string;
  /** Centre value override (default: formatted sum of the segments). */
  centerValue?: string;
  /** Outer diameter in px (default 176; use ~96 with `legend={false}` for the small variant). */
  size?: number;
  /** Ring thickness in px (default ~16% of size). */
  thickness?: number;
  /** Show the legend with value + share (default true). */
  legend?: boolean;
  /** Called when a segment or legend row is activated (click / Enter). */
  onSelect?: (d: Grouped) => void;
  /** Override for the empty-state text. */
  emptyLabel?: string;
  /** Animate the first draw (ignored under prefers-reduced-motion). Default true. */
  animate?: boolean;
  /** Slot rendered after the legend (e.g. a footnote). */
  footer?: ReactNode;
  className?: string;
}

const TAU = Math.PI * 2;

function arcPath(cx: number, cy: number, r0: number, r1: number, a0: number, a1: number): string {
  const p = (r: number, a: number) => `${(cx + r * Math.sin(a)).toFixed(2)},${(cy - r * Math.cos(a)).toFixed(2)}`;
  const large = a1 - a0 > Math.PI ? 1 : 0;
  return `M${p(r1, a0)}A${r1},${r1},0,${large},1,${p(r1, a1)}L${p(r0, a1)}A${r0},${r0},0,${large},0,${p(r0, a0)}Z`;
}

/** Ring chart with centre total, hover/focus highlight + tooltip, legend with value and share, thin separators and an animated draw. */
export function Donut({
  data,
  title,
  format,
  maxSegments,
  centerLabel,
  centerValue,
  size = 176,
  thickness,
  legend = true,
  onSelect,
  emptyLabel,
  animate = true,
  footer,
  className,
}: DonutProps) {
  const { t } = useTranslation();
  const uid = useId().replace(/:/g, '');
  const fmt = format ?? ((n: number) => formatNumber(n));
  const [box, boxSize] = useChartSize<HTMLDivElement>(size);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const [active, setActive] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const [tip, setTip] = useState<{ x: number; y: number } | null>(null);

  const segs = useMemo<Grouped[]>(() => {
    const keep = maxSegments ?? Number.MAX_SAFE_INTEGER;
    const grouped = groupTopN(data, keep, t('charts.other'));
    // groupTopN assigns palette colours by rank unless a datum brought its own.
    return grouped.map((g, i) => ({ ...g, color: data.find((d) => d.id === g.id)?.color ?? g.color ?? paletteColor(i) }));
  }, [data, maxSegments, t]);

  const total = segs.reduce((s, d) => s + safePos(d.value), 0);
  const empty = total <= 0;
  const S = Math.max(64, size);
  const th = Math.max(6, Math.min(thickness ?? Math.round(S * 0.16), S / 2 - 8));
  const r1 = S / 2 - 3;
  const r0 = r1 - th;
  const cx = S / 2;
  const hot = active ?? pinned;
  const hotSeg = segs.find((s) => s.id === hot) ?? null;
  const circ = TAU * ((r0 + r1) / 2);

  let acc = 0;
  const arcs = segs.map((s) => {
    const a0 = (acc / total) * TAU;
    acc += s.value;
    const a1 = (acc / total) * TAU;
    return { s, a0, a1 };
  });

  const summary = empty
    ? t('charts.donutEmpty', { title })
    : t('charts.donutSummary', { title, count: segs.length, total: fmt(total), top: `${segs[0]!.label} ${fmt(segs[0]!.value)} (${formatPercent(segs[0]!.share)})` });

  const move = (e: RPointerEvent, id: string) => {
    const r = wrapRef.current?.getBoundingClientRect();
    if (!r) return;
    setActive(id);
    setTip({ x: e.clientX - r.left, y: e.clientY - r.top });
  };
  const leave = () => {
    setActive(null);
    setTip(null);
  };
  const choose = (s: Grouped) => {
    if (onSelect) onSelect(s);
    else setPinned((p) => (p === s.id ? null : s.id));
  };

  return (
    <div className={cn('flex flex-wrap items-center gap-x-6 gap-y-4', className)}>
      <div
        ref={(el) => {
          wrapRef.current = el;
          box(el);
        }}
        className="relative mx-auto shrink-0"
        style={{ width: S, height: S, maxWidth: '100%' }}
        onPointerLeave={leave}
      >
        <svg role="img" aria-label={summary} viewBox={`0 0 ${S} ${S}`} className="block size-full overflow-visible">
          {animate && !empty && (
            <defs>
              <mask id={`${uid}-m`} maskUnits="userSpaceOnUse" x="0" y="0" width={S} height={S}>
                <circle
                  cx={cx}
                  cy={cx}
                  r={(r0 + r1) / 2}
                  fill="none"
                  stroke="#fff"
                  strokeWidth={th + 8}
                  strokeDasharray={circ}
                  transform={`rotate(-90 ${cx} ${cx})`}
                  className="cq-donut-sweep"
                  style={{ ['--cq-len' as string]: circ }}
                />
              </mask>
            </defs>
          )}
          {empty ? (
            <circle cx={cx} cy={cx} r={(r0 + r1) / 2} fill="none" stroke="var(--chart-cell)" strokeWidth={th} />
          ) : (
            <g mask={animate ? `url(#${uid}-m)` : undefined}>
              {arcs.map(({ s, a0, a1 }) => {
                const isHot = hot === s.id;
                const mid = (a0 + a1) / 2;
                const shift = isHot ? 3 : 0;
                const common = {
                  fill: s.color,
                  stroke: 'var(--chart-sep)',
                  strokeWidth: 1.5,
                  opacity: hot && !isHot ? 0.45 : 1,
                  style: { transform: `translate(${Math.sin(mid) * shift}px, ${-Math.cos(mid) * shift}px)`, transition: 'opacity 120ms, transform 120ms', cursor: 'pointer' },
                  onPointerMove: (e: RPointerEvent) => move(e, s.id),
                  onClick: () => choose(s),
                };
                return a1 - a0 > TAU - 1e-4 ? (
                  <circle key={s.id} cx={cx} cy={cx} r={(r0 + r1) / 2} {...common} fill="none" stroke={s.color} strokeWidth={th} />
                ) : (
                  <path key={s.id} {...common} d={arcPath(cx, cx, r0, r1, a0, a1)} />
                );
              })}
            </g>
          )}
        </svg>
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center" style={{ padding: th + 6 }}>
          {empty ? (
            <span className="text-sm text-fg-subtle">{emptyLabel ?? t('charts.noData')}</span>
          ) : hotSeg ? (
            <>
              <span className="mono max-w-full truncate font-medium leading-tight" style={{ fontSize: Math.max(11, S * 0.1) }}>
                {formatPercent(hotSeg.share)}
              </span>
              <span className="max-w-full truncate text-xs text-fg-muted">{hotSeg.label}</span>
            </>
          ) : (
            <>
              <span className="mono max-w-full truncate font-medium leading-tight" style={{ fontSize: Math.max(11, S * 0.115) }}>
                {centerValue ?? fmt(total)}
              </span>
              <span className="max-w-full truncate text-xs text-fg-muted">{centerLabel ?? t('charts.total')}</span>
            </>
          )}
        </div>
        {tip && hotSeg && (
          <ChartTooltip
            x={tip.x}
            y={tip.y}
            width={boxSize.width || S}
            height={S}
            rows={[{ color: hotSeg.color, label: hotSeg.label, value: fmt(hotSeg.value) }, { label: t('charts.share'), value: formatPercent(hotSeg.share) }]}
            footer={hotSeg.sub}
          />
        )}
      </div>

      {legend && !empty && (
        <ul className="m-0 flex min-w-[min(100%,200px)] flex-1 list-none flex-col gap-0.5 p-0">
          {segs.map((s) => (
            <li key={s.id}>
              <button
                type="button"
                aria-pressed={onSelect ? undefined : pinned === s.id}
                onClick={() => choose(s)}
                onPointerEnter={() => setActive(s.id)}
                onPointerLeave={() => setActive(null)}
                onFocus={() => setActive(s.id)}
                onBlur={() => setActive(null)}
                className={cn(
                  'grid w-full grid-cols-[12px_minmax(0,1fr)_auto_44px] items-center gap-2 rounded-md px-2 py-1 text-left text-sm',
                  'hover:bg-hover active:bg-pressed',
                  (hot === s.id) && 'bg-hover',
                )}
              >
                <span aria-hidden className="size-2.5 rounded-[2px]" style={{ background: s.color }} />
                <span className="flex min-w-0 items-center gap-1.5">
                  {s.badge}
                  <span className="truncate" title={s.label}>
                    {s.label}
                  </span>
                </span>
                <span className="mono text-fg-muted">{fmt(s.value)}</span>
                <span className="mono text-right text-fg-subtle">{formatPercent(s.share)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {footer}
    </div>
  );
}
