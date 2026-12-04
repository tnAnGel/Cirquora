import { Loader2, Power, ShieldAlert, ShieldCheck, ShieldOff, TriangleAlert } from 'lucide-react';
import { cn } from '@/components/ui';
import type { Phase } from './model';

const STYLE: Record<Phase, string> = {
  disconnected: 'border-line-strong bg-surface-2 text-fg-muted',
  preparing: 'border-info bg-info-soft text-info',
  connecting: 'border-info bg-info-soft text-info',
  connected: 'border-ok bg-ok-soft text-ok',
  degraded: 'border-warn bg-warn-soft text-warn',
  blocked: 'border-danger bg-danger-soft text-danger',
  disconnecting: 'border-info bg-info-soft text-info',
  failed: 'border-danger bg-danger-soft text-danger',
};

/** A calm 56px badge. The only motion is a spinner while something is in progress (still under prefers-reduced-motion). No glow. */
export function StateIndicator({ phase }: { phase: Phase }) {
  const busy = phase === 'preparing' || phase === 'connecting' || phase === 'disconnecting';
  const Icon = phase === 'connected' ? ShieldCheck : phase === 'degraded' ? TriangleAlert : phase === 'blocked' ? ShieldAlert : phase === 'failed' ? ShieldOff : Power;
  return (
    <div data-testid="state-indicator" data-phase={phase} aria-hidden className={cn('relative flex h-14 w-14 shrink-0 items-center justify-center rounded-full border-2 transition-colors', STYLE[phase])}>
      {busy ? <Loader2 size={24} className="cq-spin" /> : <Icon size={24} />}
    </div>
  );
}
