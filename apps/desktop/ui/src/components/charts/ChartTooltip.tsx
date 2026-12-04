import type { ReactNode } from 'react';
import type { TooltipRow } from './types';

export interface ChartTooltipProps {
  /** Anchor in the coordinates of the (position: relative) container the tooltip is rendered in. */
  x: number;
  y: number;
  /** Container size, used to flip the tooltip to the left of the anchor / clamp it vertically. */
  width: number;
  height: number;
  title?: ReactNode;
  rows: TooltipRow[];
  footer?: ReactNode;
}

function Marker({ color, shape = 'square' }: Pick<TooltipRow, 'color' | 'shape'>) {
  // Different marker shapes double as a non-colour cue.
  if (shape === 'line') return <span aria-hidden className="mt-[5px] h-[2px] w-3 shrink-0 rounded-full" style={{ background: color }} />;
  if (shape === 'dash') return <span aria-hidden className="mt-[5px] h-[2px] w-3 shrink-0 rounded-full border-t-2 border-dashed" style={{ borderColor: color }} />;
  return <span aria-hidden className="mt-1 size-2.5 shrink-0 rounded-[2px]" style={{ background: color }} />;
}

/**
 * Pointer/keyboard tooltip shared by every chart. Purely visual (`aria-hidden`): screen readers get the same text via
 * the keyboard slider's `aria-valuetext` or the table alternative.
 */
export function ChartTooltip({ x, y, width, height, title, rows, footer }: ChartTooltipProps) {
  const flip = x > width * 0.55;
  const top = Math.max(24, Math.min(height - 24, y));
  return (
    <div
      aria-hidden
      className="cq-chart-fade pointer-events-none absolute z-20 w-max max-w-[min(260px,80%)] rounded-md border border-line-strong bg-surface-2 px-2.5 py-2 text-sm text-fg shadow-pop"
      style={{ left: x, top, transform: `translate(${flip ? 'calc(-100% - 12px)' : '12px'}, -50%)` }}
    >
      {title && <div className="mb-1 truncate text-xs font-medium text-fg-muted">{title}</div>}
      <div className="flex flex-col gap-0.5">
        {rows.map((r, i) => (
          <div key={i} className="flex items-start gap-2">
            <Marker color={r.color} shape={r.shape} />
            <span className="min-w-0 flex-1 break-words text-fg-muted">{r.label}</span>
            <span className="mono tabular-nums">{r.value}</span>
          </div>
        ))}
      </div>
      {footer && <div className="mt-1 border-t border-line pt-1 text-xs text-fg-subtle">{footer}</div>}
    </div>
  );
}
