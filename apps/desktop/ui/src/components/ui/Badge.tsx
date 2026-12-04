import type { ReactNode } from 'react';
import { cn } from './cn';
import type { Tone } from '@/lib/status';
import { latencyTone } from '@/lib/format';

const toneText: Record<Tone, string> = {
  ok: 'text-ok',
  warn: 'text-warn',
  danger: 'text-danger',
  info: 'text-info',
  idle: 'text-fg-subtle',
};
const toneBg: Record<Tone, string> = {
  ok: 'bg-ok',
  warn: 'bg-warn',
  danger: 'bg-danger',
  info: 'bg-info',
  idle: 'bg-idle',
};

export function StatusDot({ tone, pulse, className }: { tone: Tone; pulse?: boolean; className?: string }) {
  return (
    <span
      aria-hidden
      className={cn('inline-block h-2 w-2 shrink-0 rounded-full', toneBg[tone], pulse && 'cq-pulse', className)}
    />
  );
}

export function Badge({ tone = 'idle', children, className, title }: { tone?: Tone; children: ReactNode; className?: string; title?: string }) {
  return (
    <span
      title={title}
      className={cn(
        'inline-flex h-[18px] items-center gap-1 rounded-sm px-1.5 text-xs font-medium',
        toneText[tone],
        {
          ok: 'bg-ok-soft',
          warn: 'bg-warn-soft',
          danger: 'bg-danger-soft',
          info: 'bg-info-soft',
          idle: 'bg-idle-soft',
        }[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}

/** Colour reflects only meaning (<150 good, <400 fair, else poor); no value = neutral dash. */
export function LatencyPill({ ms }: { ms: number | null | undefined }) {
  const tone = latencyTone(ms);
  if (tone === 'none') return <span className="mono text-fg-subtle">–</span>;
  const t: Tone = tone === 'good' ? 'ok' : tone === 'fair' ? 'warn' : 'danger';
  return (
    <span
      title={`${ms} ms`}
      className={cn(
        'mono inline-flex h-5 shrink-0 whitespace-nowrap min-w-[52px] items-center justify-center rounded-full px-2 text-sm',
        toneText[t],
        { ok: 'bg-ok-soft', warn: 'bg-warn-soft', danger: 'bg-danger-soft', info: '', idle: '' }[t],
      )}
    >
      {ms} ms
    </span>
  );
}
