import { useId, useState } from 'react';
import { ChevronRight, RefreshCw } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Badge, Button, CountryBadge, LatencyPill, StatusDot, cn } from '@/components/ui';
import { stateTone } from '@/lib/status';
import type { LaneStatus } from './sys';

/** Collapsible compact lane table. The full screen (`system`) has the details. */
export function LanesBlock({
  lanes,
  alive,
  total,
  onNewIp,
  pendingId,
  onOpenFull,
  defaultOpen = false,
}: {
  lanes: LaneStatus[];
  alive: number;
  total: number;
  onNewIp: (id: number) => void;
  pendingId: number | null;
  onOpenFull: () => void;
  defaultOpen?: boolean;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [open, setOpen] = useState(defaultOpen);
  return (
    <section className="rounded-lg border border-line bg-surface">
      <div className="flex items-center gap-2 px-3.5 py-2.5">
        <h2 className="min-w-0 flex-1 text-base font-semibold">
          <button
            type="button"
            aria-expanded={open}
            aria-controls={`${id}-body`}
            onClick={() => setOpen((o) => !o)}
            className="-mx-1 flex max-w-full items-center gap-1.5 rounded-sm px-1 text-left"
          >
            <ChevronRight size={14} aria-hidden className={cn('shrink-0 transition-transform', open && 'rotate-90')} />
            <span>{t('home.lanesBlock.title')}</span>
            <span className="tnum text-sm font-normal text-fg-muted">{lanes.length > 0 ? t('home.lanesBlock.summary', { alive, total }) : ''}</span>
          </button>
        </h2>
        <Button size="sm" variant="ghost" onClick={onOpenFull}>
          {t('home.lanesBlock.openFull')}
        </Button>
      </div>
      <div id={`${id}-body`} hidden={!open}>
        {lanes.length === 0 ? (
          <p className="border-t border-line px-3.5 py-3 text-sm text-fg-muted">{t('home.lanesBlock.empty')}</p>
        ) : (
          <div className="overflow-x-auto border-t border-line" role="region" aria-label={t('home.lanesBlock.title')} tabIndex={0}>
            <table className="w-full min-w-[560px] text-sm">
              <thead>
                <tr className="text-left text-xs text-fg-subtle uppercase">
                  <th scope="col" className="px-3.5 py-1.5 font-medium">#</th>
                  <th scope="col" className="px-2 py-1.5 font-medium">{t('home.lanesBlock.exitIp')}</th>
                  <th scope="col" className="px-2 py-1.5 font-medium">{t('home.lanesBlock.country')}</th>
                  <th scope="col" className="px-2 py-1.5 font-medium">{t('home.latency')}</th>
                  <th scope="col" className="px-2 py-1.5 font-medium">{t('home.lanesBlock.state')}</th>
                  <th scope="col" className="px-2 py-1.5 text-right font-medium">{t('home.lanesBlock.flows')}</th>
                  <th scope="col" className="px-3.5 py-1.5 text-right font-medium">
                    <span className="sr-only">{t('home.lanesBlock.newIp')}</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {lanes.map((l) => (
                  <tr key={l.id} className="border-t border-line">
                    <td className="mono px-3.5 py-1.5 text-fg-muted">{l.id}</td>
                    <td className="px-2 py-1.5">
                      <span className="mono">{l.exit?.ip ?? '–'}</span>
                      {l.duplicate_exit && (
                        <Badge tone="warn" className="ml-1.5" title={t('home.lanesBlock.duplicateHint')}>
                          {t('home.lanesBlock.duplicate')}
                        </Badge>
                      )}
                    </td>
                    <td className="px-2 py-1.5">{l.exit?.country ? <CountryBadge code={l.exit.country} /> : <span className="text-fg-subtle">–</span>}</td>
                    <td className="px-2 py-1.5"><LatencyPill ms={l.latency_ms} /></td>
                    <td className="px-2 py-1.5">
                      <span className="inline-flex items-center gap-1.5">
                        <StatusDot tone={stateTone(l.state)} />
                        {t(`health.${l.state}`)}
                      </span>
                    </td>
                    <td className="tnum px-2 py-1.5 text-right">{l.active_flows}</td>
                    <td className="px-3.5 py-1 text-right">
                      <Button size="sm" variant="ghost" loading={pendingId === l.id} onClick={() => onNewIp(l.id)} aria-label={t('home.lanesBlock.newIpFor', { id: l.id })}>
                        <RefreshCw size={12} aria-hidden /> {t('home.lanesBlock.newIp')}
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </section>
  );
}
