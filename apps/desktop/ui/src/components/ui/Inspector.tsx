import { X } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { IconButton } from './IconButton';

export function InspectorPanel({
  title,
  subtitle,
  onClose,
  children,
  footer,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <aside aria-label={t('inspector.title')} className="flex h-full w-[320px] shrink-0 flex-col border-l border-line bg-surface">
      <header className="flex items-start justify-between gap-2 border-b border-line px-3 py-2.5">
        <div className="min-w-0">
          <div className="truncate text-lg font-semibold">{title}</div>
          {subtitle && <div className="mt-0.5 text-sm text-fg-muted">{subtitle}</div>}
        </div>
        <IconButton label={t('inspector.close')} shortcut="Esc" icon={<X size={15} />} size="sm" onClick={onClose} />
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto">{children}</div>
      {footer && <footer className="flex flex-wrap gap-1.5 border-t border-line p-2.5">{footer}</footer>}
    </aside>
  );
}

export function InspectorSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="border-b border-line px-3 py-2.5 last:border-b-0">
      <h4 className="mb-1.5 text-xs font-medium tracking-wide text-fg-subtle uppercase">{title}</h4>
      {children}
    </section>
  );
}

export function KV({ k, children, mono }: { k: string; children: ReactNode; mono?: boolean }) {
  return (
    <div className="flex min-h-6 items-baseline justify-between gap-3 py-0.5">
      <dt className="shrink-0 text-sm text-fg-muted">{k}</dt>
      <dd className={`min-w-0 text-right text-base break-words ${mono ? 'mono selectable' : ''}`}>{children}</dd>
    </div>
  );
}
