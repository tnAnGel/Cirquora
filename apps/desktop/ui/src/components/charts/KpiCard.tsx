import type { ReactNode } from 'react';
import { ArrowDown, ArrowUp, Info, Minus } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { cn } from '@/components/ui/cn';
import { Tooltip } from '@/components/ui/Tooltip';
import { Sparkline } from './Sparkline';

export interface KpiDelta {
  /** Display text, e.g. "+12%" or "+1.2 GB". */
  value: string;
  direction: 'up' | 'down' | 'flat';
  /** Meaning of the change: good (accent/ok), bad (danger), neutral (muted, default). */
  tone?: 'good' | 'bad' | 'neutral';
}

export interface KpiCardProps {
  /** Short caption, e.g. "Unique exit IPs". */
  label: string;
  /** The measured value, already formatted. Use `null` for "no data" (renders an en dash, never a fake number). */
  value: ReactNode | null;
  /** Unit shown smaller after the value ("GB", "%"). */
  unit?: string;
  /** Change vs the previous period. Direction is shown with an arrow, not only colour. */
  delta?: KpiDelta;
  /** Small line under the value ("Relays in consensus: 7 412"). */
  sub?: ReactNode;
  /** Trend values for the sparkline (oldest -> newest). */
  spark?: number[];
  sparkColor?: string;
  /** Explanation shown in a tooltip next to the label ("what is this"). */
  hint?: string;
  /** Render a skeleton instead of the value. */
  loading?: boolean;
  /** Optional leading icon. */
  icon?: ReactNode;
  className?: string;
}

const TONE = { good: 'text-ok', bad: 'text-danger', neutral: 'text-fg-muted' } as const;

/** KPI tile: label (+hint), big mono value with unit, delta chip, sub-label and optional sparkline. */
export function KpiCard({ label, value, unit, delta, sub, spark, sparkColor, hint, loading, icon, className }: KpiCardProps) {
  const { t } = useTranslation();
  const Arrow = delta?.direction === 'up' ? ArrowUp : delta?.direction === 'down' ? ArrowDown : Minus;
  return (
    <div className={cn('flex min-w-0 flex-col gap-1.5 rounded-lg border border-line bg-surface p-3.5', className)} aria-busy={loading || undefined}>
      <div className="flex items-center gap-1.5 text-sm text-fg-muted">
        {icon && <span aria-hidden className="text-fg-subtle">{icon}</span>}
        <span className="min-w-0 truncate" title={label}>
          {label}
        </span>
        {hint && (
          <Tooltip label={hint} side="top">
            <button type="button" aria-label={`${label}: ${hint}`} className="ml-auto rounded-sm p-0.5 text-fg-subtle hover:bg-hover hover:text-fg active:bg-pressed">
              <Info size={13} aria-hidden />
            </button>
          </Tooltip>
        )}
      </div>
      {loading ? (
        <div role="status" aria-label={t('charts.loading')} className="h-7 w-24 animate-[cq-pulse_1.4s_ease-in-out_infinite] rounded-md bg-surface-2" />
      ) : (
        <div className="flex flex-wrap items-baseline gap-x-1.5">
          <span className="mono text-xl font-semibold leading-tight tracking-tight">{value ?? '–'}</span>
          {value != null && unit && <span className="text-sm text-fg-muted">{unit}</span>}
          {delta && (
            <span className={cn('ml-1 inline-flex items-center gap-0.5 text-xs', TONE[delta.tone ?? 'neutral'])}>
              <Arrow size={12} aria-hidden />
              <span className="sr-only">{delta.direction === 'up' ? t('charts.deltaUp', { v: delta.value }) : delta.direction === 'down' ? t('charts.deltaDown', { v: delta.value }) : t('charts.deltaFlat')}</span>
              <span aria-hidden className="mono">{delta.value}</span>
            </span>
          )}
        </div>
      )}
      {sub && <div className="min-w-0 text-xs text-fg-subtle">{sub}</div>}
      {spark && <Sparkline values={spark} color={sparkColor} className="mt-auto pt-1" />}
    </div>
  );
}
