import { useState } from 'react';
import { Layers, Play, RefreshCw, RotateCcw, SlidersHorizontal, Square } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button, Callout, Progress } from '@/components/ui';
import { deriveModel } from './model';
import type { PoolSummary } from './model';
import { ModeSelector } from './ModeSelector';
import { StateIndicator } from './StateIndicator';
import { StatCards } from './StatCards';
import type { StatData } from './StatCards';
import { ProtectionPanel } from './ProtectionPanel';
import { LanesBlock } from './LanesBlock';
import type { ConnectMode, SystemStatus } from './sys';

export interface HomeViewProps {
  status: SystemStatus | undefined;
  /** Mode to preselect while nothing is running (from settings). */
  initialMode: ConnectMode;
  /** Protection value when no status is available yet. */
  protectionFallback: boolean;
  /** Proxy-pool numbers (from the live proxy store) used when the pool mode is shown. */
  pool: StatData;
  /** Proxy-pool phase facts (live proxy store). Without it the pool mode falls back to the system status. */
  poolSummary?: PoolSummary;
  pending: { connect: boolean; disconnect: boolean; protection: boolean; refresh: boolean; restore: boolean };
  newIpPending: number | null;
  onConnect: (mode: ConnectMode) => void;
  onDisconnect: (mode: ConnectMode) => void;
  onProtection: (on: boolean) => void;
  onRefresh: (mode: ConnectMode) => void;
  onNewIp: (laneId: number) => void;
  onRestore: () => void;
  onOpenSettings: () => void;
  onOpenSystem: () => void;
  onOpenProxies: () => void;
}

export function HomeView(p: HomeViewProps) {
  const { t } = useTranslation();
  const { status } = p;
  const [picked, setPicked] = useState<ConnectMode | null>(null);
  const selected = picked ?? p.initialMode;
  const m = deriveModel(status, selected, p.poolSummary);
  const whole = m.mode === 'whole_system';
  const noProxies = !whole && !!p.poolSummary && p.poolSummary.total === 0;
  const enabled = status ? status.ip_protection_enabled : p.protectionFallback;
  // Rules from an earlier run (crash/restart) still block the network and no session exists: say so, offer Retry/Restore.
  const leftover = (m.phase === 'disconnected' || m.phase === 'failed') && status?.protection.state === 'blocking';
  const protectionBlocks = !!status && enabled && (status.protection.state === 'blocking' || m.phase === 'blocked');

  // status text (the only aria-live region; counters live in the progress bar so they do not chatter)
  const detailKey =
    m.phase === 'disconnected' || m.phase === 'connected' || m.phase === 'connecting' || (m.phase === 'degraded' && !whole)
      ? `home.status.${m.phase}.${whole ? 'whole' : 'pool'}`
      : m.phase === 'blocked'
        ? `home.status.blocked.${enabled ? 'protected' : 'open'}`
        : `home.status.${m.phase}.detail`;
  const detail = t(detailKey as 'home.status.failed.detail', { up: m.up, total: m.total, reason: m.reason ?? '' });

  const btn = (() => {
    switch (m.phase) {
      case 'disconnected':
        return { label: t('home.button.connect'), icon: <Play size={15} aria-hidden />, variant: 'primary' as const, disabled: false, loading: p.pending.connect };
      case 'failed':
        return { label: t('home.button.retry'), icon: <RotateCcw size={15} aria-hidden />, variant: 'primary' as const, disabled: false, loading: p.pending.connect };
      case 'preparing':
        return { label: t('home.button.preparing'), icon: null, variant: 'secondary' as const, disabled: true, loading: true };
      case 'disconnecting':
        return { label: t('home.button.disconnecting'), icon: null, variant: 'secondary' as const, disabled: true, loading: true };
      case 'connecting':
        return { label: t('home.button.cancel'), icon: <Square size={13} aria-hidden />, variant: 'secondary' as const, disabled: false, loading: p.pending.disconnect };
      default:
        return { label: t('home.button.disconnect'), icon: <Square size={13} aria-hidden />, variant: 'secondary' as const, disabled: false, loading: p.pending.disconnect };
    }
  })();
  const onPrimary = () => (m.action === 'connect' ? p.onConnect(m.mode) : p.onDisconnect(m.mode));

  const showProgress = m.phase === 'connecting' || m.phase === 'degraded';
  const progressPct = m.total > 0 ? (m.up / m.total) * 100 : null;

  const stats: StatData = !whole
    ? p.pool
    : {
        alive: status?.lanes_alive ?? 0,
        total: status?.lanes_total ?? 0,
        countries: status?.exit_countries ?? [],
        latencyMs: status?.median_latency_ms ?? null,
        idle: !status || !m.active,
      };

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto flex max-w-[820px] flex-col gap-4 p-5 max-sm:p-4">
        {/* banners first: they explain why the network may be unavailable */}
        {leftover && (
          <Callout tone="danger" role="alert" title={t('home.banner.leftoverTitle')}>
            <p>{t('home.banner.leftoverBody')}</p>
            <div className="mt-2 flex flex-wrap gap-2">
              <Button size="sm" loading={p.pending.connect} onClick={() => p.onConnect(m.mode)}>
                <RefreshCw size={12} aria-hidden /> {t('home.banner.retry')}
              </Button>
              <Button size="sm" variant="danger" loading={p.pending.restore} onClick={p.onRestore}>
                {t('home.banner.restore')}
              </Button>
            </div>
          </Callout>
        )}
        {m.phase === 'blocked' && protectionBlocks && (
          <Callout tone="danger" role="alert" title={t('home.banner.blockedTitle')}>
            <p>{t('home.banner.blockedBody')}</p>
            <div className="mt-2 flex flex-wrap gap-2">
              <Button size="sm" loading={p.pending.refresh} onClick={() => p.onRefresh(m.mode)}>
                <RefreshCw size={12} aria-hidden /> {t('home.banner.retry')}
              </Button>
              <Button size="sm" variant="danger" loading={p.pending.restore} onClick={p.onRestore}>
                {t('home.banner.restore')}
              </Button>
            </div>
          </Callout>
        )}
        {m.phase === 'blocked' && !protectionBlocks && (
          <Callout tone="warn" role="alert" title={t('home.banner.openTitle')}>
            <p>{t('home.banner.openBody')}</p>
            <div className="mt-2">
              <Button size="sm" loading={p.pending.refresh} onClick={() => p.onRefresh(m.mode)}>
                <RefreshCw size={12} aria-hidden /> {t('home.banner.retry')}
              </Button>
            </div>
          </Callout>
        )}
        {m.phase === 'degraded' && (
          <Callout tone="warn" role="status" title={t(whole ? 'home.banner.degradedTitle' : 'home.banner.degradedPoolTitle', { up: m.up, total: m.total })}>
            {t(whole ? 'home.banner.degradedBody' : 'home.banner.degradedPoolBody')}
          </Callout>
        )}
        {noProxies && (
          <Callout tone="info" role="status" title={t('home.banner.noProxiesTitle')}>
            <p>{t('home.banner.noProxiesBody')}</p>
            <div className="mt-2">
              <Button size="sm" onClick={p.onOpenProxies}>
                <Layers size={12} aria-hidden /> {t('home.banner.noProxiesAction')}
              </Button>
            </div>
          </Callout>
        )}
        {m.phase === 'failed' && (
          <Callout tone="danger" role="alert" title={t('home.banner.failedTitle')}>
            <p>{m.reason || status?.last_error || t('home.banner.failedUnknown')}</p>
            {whole && (
              <div className="mt-2">
                <Button size="sm" loading={p.pending.restore} onClick={p.onRestore}>
                  {t('home.banner.restore')}
                </Button>
              </div>
            )}
          </Callout>
        )}
        {status?.protection.state === 'unavailable' && (
          <Callout tone="danger" role="alert" title={t('home.banner.protectionUnavailable')}>
            {status.protection.reason}
          </Callout>
        )}

        <ModeSelector value={m.mode} onChange={setPicked} locked={m.modeLocked} />

        {/* status + the one primary action */}
        <section aria-label={t('home.connection')} className="flex flex-col items-center gap-3 rounded-lg border border-line bg-surface px-4 py-6 text-center">
          <StateIndicator phase={m.phase} />
          <div role="status" aria-live="polite" data-testid="home-status" className="max-w-[520px]">
            <div className="text-xl font-semibold tracking-tight">{t(`home.status.${m.phase}.title`)}</div>
            <p className="mt-1 text-base text-fg-muted">{detail}</p>
          </div>
          {showProgress && (
            <div className="w-full max-w-[360px]">
              <Progress value={progressPct} label={t(whole ? 'home.lanesProgress' : 'home.proxiesProgress', { up: m.up, total: m.total })} />
              <div className="tnum mt-1 text-sm text-fg-muted" aria-hidden>
                {m.up} / {m.total}
              </div>
            </div>
          )}
          <Button
            variant={btn.variant}
            disabled={btn.disabled}
            loading={btn.loading}
            onClick={onPrimary}
            className="mt-1 h-10 min-w-[200px] px-6 text-lg max-sm:w-full"
            data-testid="primary-action"
          >
            {!btn.loading && btn.icon}
            {btn.label}
          </Button>
          <div className="flex flex-wrap items-center justify-center gap-2">
            <Button onClick={p.onOpenSettings}>
              <SlidersHorizontal size={13} aria-hidden /> {t('home.options')}
            </Button>
            <Button loading={p.pending.refresh} disabled={!m.active || m.phase === 'preparing' || m.phase === 'disconnecting'} onClick={() => p.onRefresh(m.mode)}>
              <RefreshCw size={13} aria-hidden /> {t('home.refresh')}
            </Button>
          </div>
          {!whole && !m.active && !noProxies && <p className="text-sm text-fg-subtle">{t('home.refreshPoolHint')}</p>}
        </section>

        <StatCards data={stats} pool={!whole} />

        <ProtectionPanel enabled={enabled} onChange={p.onProtection} busy={p.pending.protection} active={m.active} poolMode={!whole} />

        {whole && (
          <LanesBlock
            lanes={status?.lanes ?? []}
            alive={status?.lanes_alive ?? 0}
            total={status?.lanes_total ?? 0}
            onNewIp={p.onNewIp}
            pendingId={p.newIpPending}
            onOpenFull={p.onOpenSystem}
          />
        )}
      </div>
    </div>
  );
}
