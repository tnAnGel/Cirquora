import { useMemo } from 'react';
import type { ReactNode } from 'react';
import { Copy, Pencil, Play, RefreshCw, RotateCw, Square, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Badge, Button, CountryBadge, IconButton, InspectorPanel, InspectorSection, KV, LatencyPill, StatusDot } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { useActivityStore } from '@/store/activityStore';
import { useAppStore } from '@/store/appStore';
import { toast } from '@/store/toastStore';
import { countryName, formatAgo, formatBytes, formatClock, formatEndpoint, formatUptime } from '@/lib/format';
import { canStart, canStop, isServing, stateTone } from '@/lib/status';
import { modeOf } from '@/lib/rotation';
import { effectiveAutoRecover } from '@/lib/geo';
import { useRetryLeft } from '@/components/shared/RetryHint';
import type { GeoPolicy, GroupConfig } from '@/api/types';
import type { TableActions } from './ProxyTable';
import { ExitUniqueMark } from './ProxyRowView';

const levelTone = { debug: 'idle', info: 'info', warn: 'warn', error: 'danger' } as const;

async function copy(text: string, ok: string, fail: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast.success(ok);
  } catch {
    toast.error(fail);
  }
}

export function ProxyInspector({
  id,
  groups,
  actions,
  onClose,
}: {
  id: string;
  groups: GroupConfig[];
  actions: TableActions;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const config = useProxyStore((s) => s.configs[id]);
  const status = useProxyStore((s) => s.statuses[id]);
  const events = useActivityStore((s) => s.events);
  const retryAt = useProxyStore((s) => (s.statuses[id]?.state === 'failed' ? (s.statuses[id]?.next_retry_at ?? null) : null));
  const retryLeft = useRetryLeft(retryAt);
  const mine = useMemo(() => events.filter((e) => e.proxy === id).slice(0, 6), [events, id]);

  if (!config || !status) return null;
  const group = groups.find((g) => g.id === config.group);
  const endpoint = formatEndpoint(config.listen_ip, config.listen_port);
  const policy: GeoPolicy | null = config.overrides.geo ?? group?.defaults.geo ?? null;
  const inherited = !config.overrides.geo && !!group?.defaults.geo;
  const tone = stateTone(status.state);
  const country = status.exit?.country;
  const rotation = config.rotation ?? group?.defaults.rotation ?? null;
  const autoRecover = effectiveAutoRecover(config, group);
  const rotationText =
    modeOf(rotation) === 'sticky'
      ? t('rotation.stickyShort')
      : modeOf(rotation) === 'interval'
        ? t('rotation.everyShort', { secs: rotation!.interval_secs })
        : t('rotation.onDemand');

  return (
    <InspectorPanel
      title={config.name}
      subtitle={
        <span className="flex items-center gap-1.5">
          <StatusDot tone={tone} />
          {t(`health.${status.state}`)}
        </span>
      }
      onClose={onClose}
      footer={
        <>
          {canStart(status.state) ? (
            <Button size="sm" variant="primary" onClick={() => actions.start([id])}>
              <Play size={12} aria-hidden /> {t('proxies.start')}
            </Button>
          ) : (
            <Button size="sm" disabled={!canStop(status.state)} onClick={() => actions.stop([id])}>
              <Square size={11} aria-hidden /> {t('proxies.stop')}
            </Button>
          )}
          <Button size="sm" onClick={() => actions.restart([id])}>
            <RotateCw size={12} aria-hidden /> {t('proxies.restart')}
          </Button>
          <Button size="sm" disabled={!isServing(status.state)} onClick={() => actions.rotate([id])}>
            <RefreshCw size={12} aria-hidden /> {t('proxies.rotate.action')}
          </Button>
          <Button size="sm" onClick={() => actions.edit(id)}>
            <Pencil size={12} aria-hidden /> {t('common.edit')}
          </Button>
          <Button size="sm" variant="ghost" className="ml-auto text-danger hover:text-danger" onClick={() => actions.remove([id], config.name)}>
            <Trash2 size={12} aria-hidden /> {t('common.delete')}
          </Button>
        </>
      }
    >
      <InspectorSection title={t('inspector.connection')}>
        <div className="mb-2 flex items-center gap-1 rounded-md border border-line bg-surface-2 py-1 pr-1 pl-2.5">
          <span className="mono selectable min-w-0 flex-1 truncate text-base">{endpoint}</span>
          <IconButton size="sm" label={t('common.copy')} icon={<Copy size={13} />} onClick={() => void copy(endpoint, t('proxies.endpointCopied'), t('common.copyFailed'))} />
        </div>
        <dl>
          <KV k={t('inspector.latency')}><LatencyPill ms={status.latency_ms} /></KV>
          <KV k={t('inspector.uptime')} mono>{formatUptime(status.uptime_secs)}</KV>
          <KV k={t('inspector.connections')} mono>{status.active_connections}</KV>
          <KV k={t('inspector.traffic')} mono>{formatBytes(status.bytes_in)} / {formatBytes(status.bytes_out)}</KV>
          <KV k={t('inspector.lastCheck')}>{status.last_check ? (formatAgo(status.last_check) === 'now' ? t('inspector.now') : t('inspector.ago', { value: formatAgo(status.last_check) })) : t('inspector.notMeasured')}</KV>
        </dl>
        {status.last_error && (
          <div role="alert" className="mt-2 rounded-md bg-danger-soft px-2.5 py-1.5 text-sm text-danger">
            <div className="font-medium">{t('inspector.lastError')}</div>
            <div className="selectable mt-0.5 break-words">{status.last_error}</div>
          </div>
        )}
      </InspectorSection>

      <InspectorSection title={t('inspector.geo')}>
        <dl>
          <KV k={t('inspector.exitCountry')}>
            {country ? (
              <span className="inline-flex items-center gap-1.5">
                <CountryBadge code={country} />
                {countryName(country, lang)}
              </span>
            ) : (
              <span className="text-fg-subtle">{t('inspector.notMeasured')}</span>
            )}
          </KV>
          {status.exit?.city && <KV k={t('inspector.exitCity')}>{status.exit.city}</KV>}
          <KV k={t('inspector.exitIp')} mono>
            {status.exit?.ip ?? <span className="text-fg-subtle">–</span>}
          </KV>
          {status.exit?.asn != null && (
            <KV k={t('inspector.exitAsn')}>
              <span className="mono">AS{status.exit.asn}</span>
              {status.exit.asn_org && <span className="ml-1.5 text-fg-muted">{status.exit.asn_org}</span>}
            </KV>
          )}
          <KV k={t('inspector.exitUnique')}>
            {status.exit_unique === false ? (
              <span className="flex items-center gap-1.5 text-warn"><ExitUniqueMark unique={false} />{t('inspector.exitDup')}</span>
            ) : status.exit_unique === true ? (
              <span className="flex items-center gap-1.5"><ExitUniqueMark unique />{t('inspector.exitUniqueYes')}</span>
            ) : (
              <span className="text-fg-subtle">{t('inspector.notMeasured')}</span>
            )}
          </KV>
          <KV k={t('inspector.ipChanged')}>
            {status.ip_changed_at ? (formatAgo(status.ip_changed_at) === 'now' ? t('inspector.now') : t('inspector.ago', { value: formatAgo(status.ip_changed_at) })) : <span className="text-fg-subtle">–</span>}
          </KV>
          <KV k={t('inspector.policy')}>
            {policy && (policy.allow.length || policy.exclude.length) ? (
              <span className="flex flex-col items-end gap-0.5">
                {policy.allow.length > 0 && <span>{t('inspector.policyAllow')}: <span className="mono">{policy.allow.join(' ')}</span></span>}
                {policy.exclude.length > 0 && <span>{t('inspector.policyExclude')}: <span className="mono">{policy.exclude.join(' ')}</span></span>}
                <span className="flex gap-1">
                  {policy.strict && <Badge tone="info">{t('inspector.policyStrict')}</Badge>}
                  {inherited && <Badge>{t('inspector.policyInherited')}</Badge>}
                </span>
              </span>
            ) : (
              <span className="text-fg-muted">{t('inspector.policyAny')}</span>
            )}
          </KV>
        </dl>
      </InspectorSection>

      <InspectorSection title={t('inspector.parameters')}>
        <dl>
          <KV k={t('inspector.protocol')}>{t(`proxies.protocol.${config.protocol}`)}</KV>
          <KV k={t('inspector.group')}>{group?.name ?? <span className="text-fg-subtle">–</span>}</KV>
          <KV k={t('inspector.bind')}>
            {config.allow_external ? <Badge tone="warn">{t('inspector.external')}</Badge> : t('inspector.loopback')}
          </KV>
          <KV k={t('inspector.autoStart')}>{config.auto_start ? t('common.on') : t('common.off')}</KV>
          <KV k={t('inspector.autoRecover')}>
            {autoRecover ? t('common.on') : t('common.off')}
            {status.state === 'failed' && autoRecover && retryLeft !== null && <span className="ml-1.5 text-fg-muted">· {t('proxies.nextRetry', { secs: retryLeft })}</span>}
          </KV>
          <KV k={t('inspector.uniqueExit')}>{config.unique_exit ? t('common.on') : t('common.off')}</KV>
          <KV k={t('inspector.rotation')}>{rotationText}</KV>
        </dl>
      </InspectorSection>

      <InspectorSection title={t('inspector.events')}>
        {mine.length === 0 ? (
          <p className="text-sm text-fg-subtle">{t('inspector.eventsEmpty')}</p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {mine.map((e, i) => (
              <li key={`${e.ts_ms}-${i}`} className="flex gap-2 text-sm">
                <StatusDot tone={levelTone[e.level]} className="mt-1.5" />
                <span className="mono shrink-0 text-xs leading-5 text-fg-subtle">{formatClock(e.ts_ms)}</span>
                <span className="selectable min-w-0 break-words">{e.message}</span>
              </li>
            ))}
          </ul>
        )}
      </InspectorSection>
    </InspectorPanel>
  );
}

export function MultiInspector({ count, onClose, children }: { count: number; onClose: () => void; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <InspectorPanel title={t('inspector.multi', { count })} onClose={onClose}>
      <div className="p-3 text-base text-fg-muted">{t('inspector.multiHint')}</div>
      {children}
    </InspectorPanel>
  );
}
