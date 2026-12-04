import { ArrowDown, ArrowUp } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { StatusDot } from '@/components/ui';
import { formatRate } from '@/lib/format';
import { useEngineView, useLiveCounts } from '@/lib/useLiveStatus';
import { useGeoipView } from '@/lib/geoip';

const Sep = () => <span aria-hidden className="h-3 w-px bg-line-strong" />;

export function StatusBar() {
  const { t } = useTranslation();
  const engine = useEngineView();
  const c = useLiveCounts();
  const geo = useGeoipView().notice;
  return (
    <footer
      aria-label={t('statusbar.label')}
      className="flex h-7 shrink-0 items-center gap-3 border-t border-line bg-sidebar px-3 text-sm text-fg-muted"
    >
      <span className="flex items-center gap-1.5" role="status">
        <StatusDot tone={engine.tone} pulse={engine.state === 'bootstrapping'} />
        <span className="sr-only">{t('engine.label')}: </span>
        <span className="text-fg">{engine.label}</span>
      </span>
      {c.known && (
        <>
          <Sep />
          <span className="tnum">{t('statusbar.proxies', { running: c.running, total: c.total })}</span>
          {c.problem > 0 && <span role="status" className="tnum text-danger">{t('statusbar.problems', { count: c.problem })}</span>}
          <Sep />
          <span className="tnum">
            {c.conns} {t('statusbar.connections')}
          </span>
        </>
      )}
      {geo && (
        <>
          <Sep />
          <span className="flex items-center gap-1.5" role="status" title={geo.detail} data-testid="geoip-notice">
            <StatusDot tone={geo.tone} pulse={geo.tone === 'info'} />
            <span className={geo.tone === 'warn' ? 'text-warn' : undefined}>{geo.label}</span>
          </span>
        </>
      )}
      <span className="flex-1" />
      {c.known && (
        <span className="mono flex items-center gap-3 text-xs">
          <span className="flex items-center gap-1" title={t('statusbar.down')}>
            <ArrowDown size={11} aria-hidden /> <span className="sr-only">{t('statusbar.down')}: </span>{formatRate(c.rateIn)}
          </span>
          <span className="flex items-center gap-1" title={t('statusbar.up')}>
            <ArrowUp size={11} aria-hidden /> <span className="sr-only">{t('statusbar.up')}: </span>{formatRate(c.rateOut)}
          </span>
        </span>
      )}
    </footer>
  );
}
