import * as D from '@radix-ui/react-dialog';
import { X } from 'lucide-react';
import { useCallback, useState } from 'react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { cn } from './cn';
import { Button } from './Button';
import { IconButton } from './IconButton';

export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  width = 'md',
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  title: string;
  description?: string;
  children: ReactNode;
  footer?: ReactNode;
  width?: 'sm' | 'md' | 'lg';
}) {
  const { t } = useTranslation();
  // Scroll region is a tab stop only while it overflows (keyboard users can scroll it).
  const [scrolls, setScrolls] = useState(false);
  const bodyRef = useCallback((el: HTMLDivElement | null) => {
    if (!el) return;
    const check = () => setScrolls(el.scrollHeight > el.clientHeight + 1);
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    for (const c of Array.from(el.children)) ro.observe(c);
  }, []);
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal>
        <D.Overlay className="cq-fade fixed inset-0 z-40 bg-overlay" />
        <D.Content
          {...(description ? {} : { 'aria-describedby': undefined })}
          onOpenAutoFocus={(e) => {
            // Do not focus the Close button: its tooltip would open and swallow the first Escape.
            const root = e.currentTarget as HTMLElement;
            const target = root.querySelector<HTMLElement>('[data-dialog-body] :is(input,select,textarea,button,[tabindex]):not([disabled]):not([tabindex="-1"])');
            e.preventDefault();
            (target ?? root).focus();
          }}
          className={cn(
            'cq-pop fixed top-1/2 left-1/2 z-50 flex max-h-[88vh] w-[calc(100vw-32px)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg bg-surface shadow-pop',
            width === 'sm' && 'max-w-[400px]',
            width === 'md' && 'max-w-[520px]',
            width === 'lg' && 'max-w-[680px]',
          )}
        >
          <header className="flex items-start justify-between gap-3 border-b border-line px-4 py-3">
            <div className="min-w-0">
              <D.Title className="text-lg font-semibold">{title}</D.Title>
              {description && <D.Description className="mt-0.5 text-sm text-fg-muted">{description}</D.Description>}
            </div>
            <D.Close asChild>
              <IconButton label={t('common.close')} icon={<X size={15} />} size="sm" />
            </D.Close>
          </header>
          <div ref={bodyRef} data-dialog-body tabIndex={scrolls ? 0 : undefined} className="min-h-0 flex-1 overflow-y-auto px-4 py-3 outline-offset-[-2px]">{children}</div>
          {footer && <footer className="flex items-center justify-end gap-2 border-t border-line px-4 py-3">{footer}</footer>}
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}

export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  body,
  confirmLabel,
  destructive,
  busy,
  onConfirm,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  title: string;
  body?: string;
  confirmLabel: string;
  destructive?: boolean;
  busy?: boolean;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={title}
      width="sm"
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>{t('common.cancel')}</Button>
          <Button variant={destructive ? 'danger' : 'primary'} loading={busy} onClick={onConfirm} autoFocus={!destructive}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      {body && <p className="text-base text-fg-muted">{body}</p>}
    </Dialog>
  );
}
