import { cn } from './cn';

/** Thin progress bar. Without `value` it is indeterminate (a slow pulse, still instead of motion for reduced-motion users). */
export function Progress({ value, label, className }: { value?: number | null; label: string; className?: string }) {
  const known = typeof value === 'number' && Number.isFinite(value);
  const pct = known ? Math.max(0, Math.min(100, Math.round(value as number))) : undefined;
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct}
      className={cn('h-1.5 w-full overflow-hidden rounded-full bg-surface-2', className)}
    >
      <div
        className={cn('h-full rounded-full bg-accent transition-[width]', !known && 'cq-pulse w-1/3')}
        style={known ? { width: `${pct}%` } : undefined}
      />
    </div>
  );
}
