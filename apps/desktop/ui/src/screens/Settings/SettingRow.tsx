import type { ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';
import { cn } from '@/components/ui';

/** One setting: icon, title + description on the left, control on the right (see the Settings reference). */
export function SettingRow({
  icon: Icon,
  title,
  description,
  controlId,
  children,
  stacked,
  error,
}: {
  icon?: LucideIcon;
  title: string;
  description?: ReactNode;
  controlId?: string;
  children?: ReactNode;
  /** Put the control under the text (wide controls such as grids). */
  stacked?: boolean;
  error?: string | null;
}) {
  return (
    <div className={cn('flex gap-4 border-b border-line py-3.5 last:border-b-0', stacked ? 'flex-col' : 'items-center max-sm:flex-col max-sm:items-stretch')}>
      <div className="flex min-w-0 flex-1 items-start gap-3.5">
        {Icon && <Icon size={18} strokeWidth={1.75} aria-hidden className="mt-0.5 shrink-0 text-accent-text" />}
        <div className="min-w-0">
          {controlId ? (
            <label htmlFor={controlId} className="block text-base font-medium">{title}</label>
          ) : (
            <div className="text-base font-medium">{title}</div>
          )}
          {description && <div className="mt-0.5 text-sm text-fg-muted">{description}</div>}
          {error && <p role="alert" className="mt-1 text-xs text-danger">{error}</p>}
        </div>
      </div>
      {children && <div className={cn('shrink-0', stacked && 'w-full')}>{children}</div>}
    </div>
  );
}
