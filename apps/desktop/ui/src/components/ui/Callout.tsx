import type { ReactNode } from 'react';
import { AlertTriangle, Info, ShieldAlert } from 'lucide-react';
import { cn } from './cn';

const tones = {
  info: { box: 'bg-info-soft', icon: 'text-info', Icon: Info },
  warn: { box: 'bg-warn-soft', icon: 'text-warn', Icon: AlertTriangle },
  danger: { box: 'bg-danger-soft', icon: 'text-danger', Icon: ShieldAlert },
} as const;

/** Inline notice: tinted band, one icon, optional title. Meaning only, no decoration. */
export function Callout({ tone = 'info', title, children, role, className }: { tone?: keyof typeof tones; title?: string; children?: ReactNode; role?: 'alert' | 'status'; className?: string }) {
  const { box, icon, Icon } = tones[tone];
  return (
    <div role={role} className={cn('flex gap-2.5 rounded-md px-3 py-2.5 text-sm', box, className)}>
      <Icon size={15} className={cn('mt-0.5 shrink-0', icon)} aria-hidden />
      <div className="min-w-0">
        {title && <div className="font-medium">{title}</div>}
        {children && <div className={cn('text-fg-muted', title && 'mt-0.5')}>{children}</div>}
      </div>
    </div>
  );
}
