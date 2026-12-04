import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { retrySecondsLeft } from '@/lib/geo';

/** Seconds until the next automatic restart attempt, ticking once a second; null when none is planned. */
export function useRetryLeft(at: number | null | undefined): number | null {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (at == null) return;
    setNow(Date.now());
    const h = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(h);
  }, [at]);
  return retrySecondsLeft(at, now);
}

/** "next attempt in N s" hint for a failed endpoint whose auto-recover is on. */
export function RetryHint({ at, className }: { at: number | null | undefined; className?: string }) {
  const { t } = useTranslation();
  const left = useRetryLeft(at);
  if (left === null) return null;
  return <span className={className}>{t('proxies.nextRetry', { secs: left })}</span>;
}
