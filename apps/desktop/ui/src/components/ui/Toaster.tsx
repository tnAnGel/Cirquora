import { AlertCircle, Check, Info, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useToastStore } from '@/store/toastStore';
import { cn } from './cn';

export function Toaster() {
  const toasts = useToastStore((s) => s.toasts);
  const dismiss = useToastStore((s) => s.dismiss);
  const { t: tr } = useTranslation();
  return (
    <div className="pointer-events-none fixed right-3 bottom-10 z-[60] flex w-[320px] flex-col gap-2">
      {toasts.map((t) => (
        <div
          key={t.id}
          role={t.kind === 'error' ? 'alert' : 'status'}
          className="cq-pop pointer-events-auto flex items-start gap-2 rounded-lg bg-surface-2 p-2.5 text-base shadow-pop"
        >
          <span aria-hidden className={cn('mt-0.5', t.kind === 'error' ? 'text-danger' : t.kind === 'success' ? 'text-ok' : 'text-info')}>
            {t.kind === 'error' ? <AlertCircle size={15} /> : t.kind === 'success' ? <Check size={15} /> : <Info size={15} />}
          </span>
          <div className="min-w-0 flex-1">
            <div className="font-medium">{t.title}</div>
            {t.detail && <div className="selectable mt-0.5 text-sm break-words text-fg-muted">{t.detail}</div>}
          </div>
          <button type="button" aria-label={tr('common.close')} onClick={() => dismiss(t.id)} className="-m-1 flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-fg-subtle hover:bg-hover hover:text-fg active:bg-pressed">
            <X size={13} aria-hidden />
          </button>
        </div>
      ))}
    </div>
  );
}
