import { useMemo } from 'react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import './chart-tokens.css';
import { cn } from '@/components/ui/cn';
import { formatNumber, formatPercent } from './format';
import { paletteColor, safePos } from './scale';
import type { Datum, ValueFormatter } from './types';

export interface BarListProps {
  /** Rows; sorted by value desc and cut to `maxRows`. Zero/NaN/negative values render as an empty bar. */
  data: Datum[];
  /** Chart name for the list's accessible label. */
  title: string;
  /** Value formatter (default: localised number). */
  format?: ValueFormatter;
  /** Show the share-of-total column (default true). */
  showShare?: boolean;
  /** Keep only the N largest rows (default: all). */
  maxRows?: number;
  /** Render labels in the mono font (IP addresses). */
  monoLabels?: boolean;
  /** One colour for all bars (default: the accent `--chart-1`); set `rankColors` to use the palette per rank instead. */
  color?: string;
  rankColors?: boolean;
  /** Row click (makes rows buttons). */
  onSelect?: (d: Datum) => void;
  /** Currently selected row id (adds a visible selected style + aria-current). */
  selectedId?: string;
  /** Text when there is nothing to show. */
  emptyLabel?: string;
  className?: string;
}

/** Horizontal ranked bars: label (+badge/sub), mono value, share. Rows are real buttons when `onSelect` is given. */
export function BarList({ data, title, format, showShare = true, maxRows, monoLabels, color, rankColors, onSelect, selectedId, emptyLabel, className }: BarListProps) {
  const { t } = useTranslation();
  const fmt = format ?? ((n: number) => formatNumber(n));
  const { rows, total, max } = useMemo(() => {
    const all = (data ?? []).map((d) => ({ ...d, value: safePos(d.value) })).sort((a, b) => b.value - a.value);
    const rows = maxRows ? all.slice(0, Math.max(1, maxRows)) : all;
    return { rows, total: all.reduce((s, d) => s + d.value, 0), max: rows.reduce((m, d) => Math.max(m, d.value), 0) };
  }, [data, maxRows]);

  if (rows.length === 0) {
    return <p className={cn('py-6 text-center text-sm text-fg-subtle', className)}>{emptyLabel ?? t('charts.noData')}</p>;
  }

  return (
    <ul aria-label={title} className={cn('m-0 flex list-none flex-col gap-0.5 p-0', className)}>
      {rows.map((d, i) => {
        const pct = max > 0 ? (d.value / max) * 100 : 0;
        const fill = d.color ?? (rankColors ? paletteColor(i) : (color ?? 'var(--chart-1)'));
        const inner: ReactNode = (
          <>
            <span className="flex min-w-0 items-center gap-1.5">
              <span className="mono w-5 shrink-0 text-right text-xs text-fg-subtle">{i + 1}</span>
              {d.badge}
              <span className="min-w-0">
                <span className={cn('block truncate', monoLabels && 'mono')} title={d.label}>
                  {d.label}
                </span>
                {d.sub && (
                  <span className="block truncate text-xs text-fg-subtle" title={d.sub}>
                    {d.sub}
                  </span>
                )}
              </span>
            </span>
            <span className="mono ml-auto text-right text-fg">{fmt(d.value)}</span>
            {showShare && <span className="mono w-12 text-right text-fg-subtle">{total > 0 ? formatPercent(d.value / total) : '–'}</span>}
            <span aria-hidden className="col-span-full h-1.5 overflow-hidden rounded-full bg-surface-2">
              <span className="block h-full rounded-full transition-[width] duration-300" style={{ width: d.value > 0 ? `max(3px, ${pct}%)` : 0, background: fill }} />
            </span>
          </>
        );
        const cls = cn(
          'grid w-full grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-x-3 gap-y-1 rounded-md px-2 py-1.5 text-left text-sm',
          selectedId === d.id && 'bg-selected shadow-[inset_2px_0_0_var(--c-accent)]',
        );
        return (
          <li key={d.id}>
            {onSelect ? (
              <button type="button" aria-current={selectedId === d.id || undefined} onClick={() => onSelect(d)} className={cn(cls, 'hover:bg-hover active:bg-pressed')}>
                {inner}
              </button>
            ) : (
              <div className={cls}>{inner}</div>
            )}
          </li>
        );
      })}
    </ul>
  );
}
