import { useTranslation } from 'react-i18next';
import { useGeoip } from '@/api/hooks';
import type { GeoipStatus } from '@/api/types';
import type { Tone } from './status';

export interface GeoipView {
  status: GeoipStatus | undefined;
  /** A download is running right now. */
  busy: boolean;
  /** Something worth showing outside Settings (first-run download, waiting for Tor, failure). */
  notice: { tone: Tone; label: string; detail?: string } | null;
  /** One-line summary for Settings. */
  summary: string;
  tone: Tone;
}

/** Pure mapping, exported for tests. */
export function geoipNotice(s: GeoipStatus | undefined, t: (k: string) => string): GeoipView['notice'] {
  if (!s) return null;
  if (s.state === 'downloading') return { tone: 'info', label: t('geoip.downloading') };
  if (s.state === 'updating') return { tone: 'info', label: t('geoip.updating') };
  if (s.state === 'missing' && s.waiting_for_tor) return { tone: 'idle', label: t('geoip.waitingTor') };
  if (s.state === 'error') return { tone: 'warn', label: t('geoip.unavailable'), detail: s.error ?? undefined };
  return null;
}

export function useGeoipView(): GeoipView {
  const { t } = useTranslation();
  const status = useGeoip().data;
  const busy = status?.state === 'downloading' || status?.state === 'updating';
  const tone: Tone = !status ? 'idle' : status.state === 'ready' ? 'ok' : status.state === 'error' ? 'warn' : busy ? 'info' : 'idle';
  const summary = !status
    ? t('common.loading')
    : status.state === 'ready'
      ? t('geoip.stateReady', { version: status.version ?? '' })
      : t(`geoip.state.${status.state}`);
  return { status, busy, notice: geoipNotice(status, t as (k: string) => string), summary, tone };
}
