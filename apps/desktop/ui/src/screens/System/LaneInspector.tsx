import { RefreshCw } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge, Button, CountryBadge, InspectorPanel, KV, LatencyPill, StatusDot } from '@/components/ui';
import { countryName, formatBytes } from '@/lib/format';
import { stateTone } from '@/lib/status';
import type { LaneStatus } from './data';

/** Same look as the shared InspectorSection, but an h3 so the heading order under the screen's h2 stays valid. */
function InspectorSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="border-b border-line px-3 py-2.5 last:border-b-0">
      <h3 className="mb-1.5 text-xs font-medium tracking-wide text-fg-subtle uppercase">{title}</h3>
      {children}
    </section>
  );
}

function fullTime(sec: number | null, lang: string, none: string): string {
  if (sec == null) return none;
  return new Date(sec * 1000).toLocaleString(lang === 'ru' ? 'ru-RU' : 'en-GB', { dateStyle: 'medium', timeStyle: 'medium' });
}

export function LaneInspector({ lane: l, lang, pending, onRefresh, onClose }: { lane: LaneStatus; lang: string; pending: boolean; onRefresh: () => void; onClose: () => void }) {
  const { t } = useTranslation();
  const none = t('common.unknown');
  return (
    <InspectorPanel
      title={t('system.lanes.inspector.title', { id: l.id })}
      subtitle={
        <span className="inline-flex items-center gap-1.5">
          <StatusDot tone={stateTone(l.state)} />
          {t(`health.${l.state}`)}
        </span>
      }
      onClose={onClose}
      footer={
        <Button variant="primary" loading={pending} onClick={onRefresh}>
          {!pending && <RefreshCw size={13} aria-hidden />}
          {t('system.lanes.newIp')}
        </Button>
      }
    >
      <InspectorSection title={t('system.lanes.inspector.exit')}>
        <dl>
          <KV k={t('system.lanes.col.exit')} mono>{l.exit?.ip ?? none}</KV>
          <KV k={t('system.lanes.col.country')}>
            {l.exit?.country ? <span className="inline-flex items-center gap-1.5"><CountryBadge code={l.exit.country} />{countryName(l.exit.country, lang)}</span> : none}
          </KV>
          {l.exit?.asn_org && <KV k={t('system.lanes.inspector.network')}>{l.exit.asn_org}</KV>}
          <KV k={t('system.lanes.inspector.unique')}>
            {l.duplicate_exit ? <Badge tone="warn" title={t('system.lanes.dupHint')}>{t('system.lanes.dup')}</Badge> : l.exit?.ip ? t('system.lanes.inspector.uniqueYes') : none}
          </KV>
        </dl>
        {l.duplicate_exit && <p className="mt-1 text-xs text-fg-muted">{t('system.lanes.dupHint')}</p>}
      </InspectorSection>
      <InspectorSection title={t('system.lanes.inspector.activity')}>
        <dl>
          <KV k={t('system.lanes.col.latency')}><LatencyPill ms={l.latency_ms} /></KV>
          <KV k={t('system.lanes.col.flows')} mono>{l.active_flows}</KV>
          <KV k={t('system.lanes.inspector.down')} mono>{formatBytes(l.bytes_in)}</KV>
          <KV k={t('system.lanes.inspector.up')} mono>{formatBytes(l.bytes_out)}</KV>
        </dl>
      </InspectorSection>
      <InspectorSection title={t('system.lanes.inspector.history')}>
        <dl>
          <KV k={t('system.lanes.col.ok')}>{fullTime(l.last_ok, lang, none)}</KV>
          <KV k={t('system.lanes.col.changed')}>{fullTime(l.ip_changed_at, lang, none)}</KV>
        </dl>
      </InspectorSection>
      <InspectorSection title={t('system.lanes.col.error')}>
        {l.last_error ? <p className="selectable text-sm break-words text-danger">{l.last_error}</p> : <p className="text-sm text-fg-subtle">{t('system.lanes.inspector.noError')}</p>}
      </InspectorSection>
    </InspectorPanel>
  );
}
