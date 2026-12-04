import type { ReactNode } from 'react';
import { AlertTriangle } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { AppError } from '@/api/types';
import { Button } from './Button';

export function EmptyState({
  icon,
  title,
  body,
  action,
}: {
  icon?: ReactNode;
  title: string;
  body?: string;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center gap-2 px-6 py-12 text-center">
      {icon && <div className="text-fg-subtle">{icon}</div>}
      <h3 className="text-lg font-medium">{title}</h3>
      {body && <p className="max-w-sm text-base text-fg-muted">{body}</p>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

export function ErrorState({
  title,
  error,
  onRetry,
}: {
  title?: string;
  error?: AppError | null;
  onRetry?: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div role="alert" className="flex flex-col items-center gap-2 px-6 py-12 text-center">
      <AlertTriangle size={22} className="text-danger" aria-hidden />
      <h3 className="text-lg font-medium">{title ?? t('states.errorTitle')}</h3>
      {error && <p className="selectable max-w-md text-base text-fg-muted">{error.message}</p>}
      {error && <p className="mono text-xs text-fg-subtle">{t('states.errorCode', { code: error.code })}</p>}
      {onRetry && (
        <Button className="mt-2" onClick={onRetry}>
          {t('common.retry')}
        </Button>
      )}
    </div>
  );
}
