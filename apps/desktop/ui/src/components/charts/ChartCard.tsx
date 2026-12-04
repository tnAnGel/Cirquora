import { useId, useState } from 'react';
import type { ReactNode } from 'react';
import { AlertTriangle, BarChart3, Table2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { cn } from '@/components/ui/cn';
import { Button } from '@/components/ui/Button';
import type { ChartTable } from './types';

export interface ChartCardProps {
  title: string;
  /** "What is this": one plain sentence under the title. */
  description?: ReactNode;
  /** Right-aligned slot in the header (range selector, step selector, export...). */
  actions?: ReactNode;
  /** Slot under the header, above the chart (toggles like "traffic / uses / time"). */
  controls?: ReactNode;
  /** Slot under the chart (footnotes, attribution caveat). */
  footer?: ReactNode;
  /** Show the collecting skeleton. */
  loading?: boolean;
  /** Show an error with optional retry; takes precedence over `empty` and children. */
  error?: { message: string; code?: string } | string | null;
  onRetry?: () => void;
  /** Nothing measured: shows the empty state instead of children. */
  empty?: boolean;
  emptyTitle?: string;
  emptyBody?: string;
  /** Text alternative. When set a "View as table" toggle appears and swaps the chart for an accessible `<table>`. */
  table?: ChartTable;
  /** Plot area (a chart component). */
  children?: ReactNode;
  /** Minimum body height so cards don't jump between states (px). */
  minBodyHeight?: number;
  className?: string;
}

/** Card frame for a chart: header with description and actions, loading / empty / error states and a "View as table" toggle. */
export function ChartCard({ title, description, actions, controls, footer, loading, error, onRetry, empty, emptyTitle, emptyBody, table, children, minBodyHeight, className }: ChartCardProps) {
  const { t } = useTranslation();
  const id = useId();
  const [asTable, setAsTable] = useState(false);
  const err = typeof error === 'string' ? { message: error } : error;

  let body: ReactNode;
  if (err) {
    body = (
      <div role="alert" className="flex flex-col items-center gap-2 px-4 py-8 text-center">
        <AlertTriangle size={20} className="text-danger" aria-hidden />
        <p className="text-base font-medium">{t('charts.errorTitle')}</p>
        <p className="selectable max-w-md text-sm text-fg-muted">{err.message}</p>
        {err.code && <p className="mono text-xs text-fg-subtle">{t('states.errorCode', { code: err.code })}</p>}
        {onRetry && (
          <Button size="sm" onClick={onRetry}>
            {t('common.retry')}
          </Button>
        )}
      </div>
    );
  } else if (loading) {
    body = (
      <div role="status" aria-label={t('charts.loading')} className="flex flex-col gap-2 py-3">
        {[70, 45, 85, 55].map((w, i) => (
          <div key={i} className="h-3 animate-[cq-pulse_1.4s_ease-in-out_infinite] rounded-full bg-surface-2" style={{ width: `${w}%`, animationDelay: `${i * 120}ms` }} />
        ))}
        <span className="mt-1 text-xs text-fg-subtle">{t('charts.loading')}</span>
      </div>
    );
  } else if (empty) {
    body = (
      <div className="flex flex-col items-center gap-1 px-4 py-8 text-center">
        <BarChart3 size={20} className="text-fg-subtle" aria-hidden />
        <p className="text-base font-medium">{emptyTitle ?? t('charts.noData')}</p>
        <p className="max-w-sm text-sm text-fg-muted">{emptyBody ?? t('charts.noDataBody')}</p>
      </div>
    );
  } else if (asTable && table) {
    body = <DataTable table={table} />;
  } else {
    body = children;
  }
  const showToggle = !!table && !err && !loading && !empty;

  return (
    <section aria-labelledby={`${id}-t`} className={cn('flex min-w-0 flex-col gap-3 rounded-lg border border-line bg-surface p-4', className)}>
      <header className="flex flex-wrap items-start gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1 basis-48">
          <h3 id={`${id}-t`} className="text-base font-medium leading-snug">
            {title}
          </h3>
          {description && <p className="mt-0.5 text-sm text-fg-muted">{description}</p>}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {actions}
          {showToggle && (
            <Button variant="ghost" size="sm" aria-pressed={asTable} onClick={() => setAsTable((v) => !v)}>
              {asTable ? <BarChart3 size={14} aria-hidden /> : <Table2 size={14} aria-hidden />}
              {asTable ? t('charts.viewChart') : t('charts.viewTable')}
            </Button>
          )}
        </div>
      </header>
      {controls}
      <div className="min-w-0" style={minBodyHeight ? { minHeight: minBodyHeight } : undefined}>
        {body}
      </div>
      {footer && <div className="text-xs text-fg-subtle">{footer}</div>}
    </section>
  );
}

/** Accessible `<table>` rendering of a `ChartTable` (scrollable region is focusable so keyboard users can scroll it). */
export function DataTable({ table, className }: { table: ChartTable; className?: string }) {
  const cap = useId();
  return (
    <div role="region" aria-labelledby={cap} tabIndex={0} className={cn('max-h-[320px] overflow-auto rounded-md border border-line', className)}>
      <table className="w-full border-collapse text-sm">
        <caption id={cap} className="sr-only">
          {table.caption}
        </caption>
        <thead className="sticky top-0 bg-surface-2 text-left text-fg-muted">
          <tr>
            {table.columns.map((c, i) => (
              <th key={i} scope="col" className={cn('whitespace-nowrap px-3 py-1.5 font-medium', i > 0 && 'text-right')}>
                {c}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {table.rows.map((r, ri) => (
            <tr key={ri} className="border-t border-line">
              {r.map((cell, ci) =>
                ci === 0 ? (
                  <th key={ci} scope="row" className="whitespace-nowrap px-3 py-1.5 text-left font-normal">
                    {cell}
                  </th>
                ) : (
                  <td key={ci} className="mono whitespace-nowrap px-3 py-1.5 text-right">
                    {cell}
                  </td>
                ),
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
