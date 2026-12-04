import type { ReactNode } from 'react';
import { cn } from '@/components/ui';
import { ChartCard } from '@/components/charts';
import type { ChartTable } from '@/components/charts';

/** KPI tile: label, one main number, a muted detail line, an optional sparkline and an optional separate note. */
export function KpiCard({ label, value, detail, spark, note, hint, className }: { label: string; value: ReactNode; detail?: ReactNode; spark?: ReactNode; note?: ReactNode; hint?: string; className?: string }) {
  return (
    <div className={cn('flex min-w-0 flex-col rounded-lg border border-line bg-surface px-3.5 py-2.5', className)} title={hint}>
      <div className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{label}</div>
      <div className="tnum mt-1 flex min-h-7 flex-wrap items-baseline gap-x-2 text-xl font-semibold tracking-tight">{value}</div>
      {detail && <div className="tnum mt-0.5 text-xs text-fg-muted">{detail}</div>}
      {spark && <div className="mt-1.5">{spark}</div>}
      {note && <div className="mt-2 border-t border-dashed border-line pt-1.5 text-xs text-fg-subtle">{note}</div>}
    </div>
  );
}

export function KpiSkeleton() {
  return (
    <div aria-hidden className="rounded-lg border border-line bg-surface px-3.5 py-2.5">
      <span className="cq-pulse block h-2.5 w-20 rounded-sm bg-surface-2" />
      <span className="cq-pulse mt-3 block h-5 w-24 rounded-sm bg-surface-2" />
      <span className="cq-pulse mt-3 block h-6 w-full rounded-sm bg-surface-2" />
    </div>
  );
}

/** Chart container: the library's `ChartCard` (title, "what is this", states, table alternative) with a Stats-friendly API. */
export function ChartPanel({ title, desc, actions, table, children, className, footer, empty }: { title: string; desc: string; actions?: ReactNode; table?: ChartTable | null; children: ReactNode; className?: string; footer?: ReactNode; empty?: boolean }) {
  return (
    <ChartCard title={title} description={desc} actions={actions} table={table ?? undefined} footer={footer} empty={empty} className={className}>
      {children}
    </ChartCard>
  );
}

export function ChartSkeleton({ height = 180 }: { height?: number }) {
  return <div aria-hidden className="cq-pulse w-full rounded-md bg-surface-2" style={{ height }} />;
}
