import { useCallback, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { Network, RefreshCw, ShieldAlert, ShieldCheck, ShieldOff } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { TFunction } from 'i18next';
import type { AppError } from '@/api/types';
import { Button, Callout, CountryBadge, EmptyState, ErrorState, LatencyPill, SearchInput, Segmented, StatusDot, cn } from '@/components/ui';
import type { Tone } from '@/lib/status';
import { useAppStore } from '@/store/appStore';
import { askConfirm } from '@/store/confirmStore';
import { toast } from '@/store/toastStore';
import { useMediaQuery } from '@/lib/useMediaQuery';
import { LaneInspector } from './LaneInspector';
import { LanesTable } from './LanesTable';
import { isSystemActive, useRefreshLanes, useRestoreNetwork, useSystemStatus } from './data';
import type { ProtectionState, SystemState, SystemStatus } from './data';
import { LANE_FILTERS, filterLanes, laneCounts, summarize } from './lanes';
import type { LaneFilter } from './lanes';

export function protectionView(p: ProtectionState, enabled: boolean, active: boolean): { tone: Tone; key: 'off' | 'armed' | 'blocking' | 'unavailable' | 'offActive' } {
  switch (p.state) {
    case 'armed': return { tone: 'ok', key: 'armed' };
    case 'blocking': return { tone: 'danger', key: 'blocking' };
    case 'unavailable': return { tone: 'danger', key: 'unavailable' };
    default: return active && !enabled ? { tone: 'warn', key: 'offActive' } : { tone: 'idle', key: 'off' };
  }
}

export function systemStateTone(s: SystemState): Tone {
  switch (s.state) {
    case 'connected': return 'ok';
    case 'degraded': return 'warn';
    case 'blocked':
    case 'failed': return 'danger';
    case 'preparing':
    case 'connecting':
    case 'disconnecting': return 'info';
    default: return 'idle';
  }
}

function Card({ label, children, hint }: { label: string; children: ReactNode; hint?: ReactNode }) {
  return (
    <div className="min-w-0 rounded-lg border border-line bg-surface px-3.5 py-2">
      <div className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{label}</div>
      <div className="mt-0.5 flex min-h-7 flex-wrap items-center gap-x-2 gap-y-1 text-xl font-semibold tracking-tight">{children}</div>
      {hint && <div className="mt-0.5 truncate text-xs text-fg-muted" title={typeof hint === 'string' ? hint : undefined}>{hint}</div>}
    </div>
  );
}

function Summary({ s, lang }: { s: SystemStatus; lang: string }) {
  const { t } = useTranslation();
  const sum = summarize(s);
  const active = isSystemActive(s.state);
  const pv = protectionView(s.protection, s.ip_protection_enabled, active);
  const Icon = pv.tone === 'ok' ? ShieldCheck : pv.tone === 'idle' ? ShieldOff : ShieldAlert;
  const tone = { ok: 'text-ok', warn: 'text-warn', danger: 'text-danger', info: 'text-info', idle: 'text-fg-muted' }[pv.tone];
  return (
    <div className="grid gap-2.5 [grid-template-columns:repeat(auto-fit,minmax(150px,1fr))]" role="group" aria-label={t('system.summary.label')}>
      <Card label={t('system.summary.alive')} hint={active ? undefined : t('system.summary.aliveIdle')}>
        <span className="tnum">{sum.alive}</span>
        <span className="tnum text-base font-normal text-fg-muted">{t('system.summary.ofTotal', { total: sum.total })}</span>
      </Card>
      <Card label={t('system.summary.countries')} hint={sum.countries.map((c) => countryNameShort(c, lang)).join(', ') || undefined}>
        {sum.countries.length === 0 ? <span className="text-fg-subtle">–</span> : (
          <>
            <span className="tnum">{sum.countries.length}</span>
            <span className="flex flex-wrap gap-1">{sum.countries.slice(0, 6).map((c) => <CountryBadge key={c} code={c} />)}</span>
          </>
        )}
      </Card>
      <Card label={t('system.summary.latency')} hint={t('system.summary.latencyHint')}>
        {sum.medianMs == null ? <span className="text-fg-subtle">–</span> : <LatencyPill ms={sum.medianMs} />}
      </Card>
      <Card label={t('system.summary.udp')} hint={t('system.summary.udpHint')}>
        <span className="tnum" data-testid="udp-blocked">{sum.udpBlocked.toLocaleString(lang === 'ru' ? 'ru-RU' : 'en-GB')}</span>
      </Card>
      <Card label={t('system.summary.protection')} hint={s.protection.state === 'blocking' ? t('system.protection.since', { time: new Date(s.protection.since_ms).toLocaleTimeString(lang === 'ru' ? 'ru-RU' : 'en-GB') }) : t('system.protection.measured')}>
        <span className={cn('flex items-center gap-1.5 text-lg', tone)} role="status" data-testid="protection-state">
          <Icon size={17} aria-hidden />
          {t(`system.protection.${pv.key}`)}
        </span>
      </Card>
    </div>
  );
}

function countryNameShort(code: string, lang: string): string {
  try {
    return new Intl.DisplayNames([lang], { type: 'region' }).of(code) ?? code;
  } catch {
    return code;
  }
}

function stateText(s: SystemState, t: TFunction): string {
  if (s.state === 'connecting' || s.state === 'degraded') return t(`system.state.${s.state}`, { up: s.lanes_up, total: s.lanes_total });
  return t(`system.state.${s.state}`);
}

export function SystemScreen() {
  const { t } = useTranslation();
  const lang = useAppStore((a) => a.lang);
  const q = useSystemStatus();
  const refresh = useRefreshLanes();
  const restore = useRestoreNetwork();
  const narrow = useMediaQuery('(max-width: 900px)');
  const [filter, setFilter] = useState<LaneFilter>('all');
  const [search, setSearch] = useState('');
  const [activeId, setActiveId] = useState<number | null>(null);
  const [pending, setPending] = useState<ReadonlySet<number>>(new Set());
  const [allPending, setAllPending] = useState(false);

  const status = q.data;
  const lanes = useMemo(() => status?.lanes ?? [], [status]);
  const shown = useMemo(() => filterLanes(lanes, filter, search), [lanes, filter, search]);
  const counts = useMemo(() => laneCounts(lanes), [lanes]);
  const active = activeId != null ? lanes.find((l) => l.id === activeId) ?? null : null;

  const onErr = useCallback((e: AppError) => toast.error(t('system.lanes.refreshFailed'), e.message), [t]);

  const refreshOne = useCallback(
    (id: number) => {
      setPending((p) => new Set(p).add(id));
      refresh.mutate([id], {
        onSuccess: () => toast.success(t('system.lanes.refreshedOne', { id })),
        onError: onErr,
        onSettled: () => setPending((p) => { const n = new Set(p); n.delete(id); return n; }),
      });
    },
    [refresh, t, onErr],
  );
  const doRefreshAll = () => {
    setAllPending(true);
    refresh.mutate(undefined, {
      onSuccess: () => toast.success(t('system.lanes.refreshedAll')),
      onError: onErr,
      onSettled: () => setAllPending(false),
    });
  };
  const refreshAll = () => {
    if (status && status.active_flows > 0) {
      askConfirm({ title: t('system.lanes.refreshAllConfirm.title'), body: t('system.lanes.refreshAllConfirm.body', { count: status.active_flows }), confirmLabel: t('system.lanes.refreshAll'), run: doRefreshAll });
    } else doRefreshAll();
  };
  const doRestore = () =>
    restore.mutate(undefined, {
      onSuccess: () => toast.success(t('system.restore.done')),
      onError: (e: AppError) => toast.error(t('system.restore.failed'), e.message),
    });

  if (q.isError && !status) return <ErrorState title={t('system.loadFailed')} error={q.error} onRetry={() => void q.refetch()} />;
  if (!status) return <div aria-busy className="p-6 text-sm text-fg-muted">{t('common.loading')}</div>;

  const on = isSystemActive(status.state);
  const blocked = status.state.state === 'blocked' || status.protection.state === 'blocking';
  const canRefresh = on && lanes.length > 0 && status.state.state !== 'disconnecting';

  const body = (() => {
    if (lanes.length === 0) {
      const off = !on;
      return (
        <EmptyState
          icon={<Network size={24} aria-hidden />}
          title={off ? t('system.lanes.emptyOff.title') : t('system.lanes.emptyStarting.title')}
          body={off ? (status.mode === 'proxy_pool' ? t('system.lanes.emptyOff.bodyPool') : t('system.lanes.emptyOff.body')) : t('system.lanes.emptyStarting.body')}
        />
      );
    }
    if (shown.length === 0) {
      return (
        <EmptyState
          title={t('system.lanes.noMatch.title')}
          body={t('system.lanes.noMatch.body')}
          action={<Button onClick={() => { setFilter('all'); setSearch(''); }}>{t('system.lanes.clearFilters')}</Button>}
        />
      );
    }
    return <LanesTable lanes={shown} activeId={activeId} onSelect={setActiveId} onClose={() => setActiveId(null)} onRefresh={refreshOne} pendingIds={pending} lang={lang} />;
  })();

  return (
    <div className="relative flex h-full min-h-0">
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto">
        <header className="flex flex-wrap items-start justify-between gap-3 px-6 pt-5 pb-3 max-sm:px-4">
          <div className="min-w-0 flex-1">
            <h2 className="text-xl font-semibold tracking-tight">{t('system.title')}</h2>
            <p className="mt-0.5 max-w-[68ch] text-sm text-fg-muted">{t('system.subtitle')}</p>
            <p className="mt-1.5 inline-flex items-center gap-1.5 text-base font-medium" role="status" data-testid="system-state">
              <StatusDot tone={systemStateTone(status.state)} />
              {stateText(status.state, t)}
            </p>
          </div>
          <Button variant="primary" className="shrink-0" disabled={!canRefresh} loading={allPending} onClick={refreshAll} title={canRefresh ? undefined : t('system.lanes.refreshAllOff')}>
            {!allPending && <RefreshCw size={13} aria-hidden />}
            {t('system.lanes.refreshAll')}
          </Button>
        </header>

        <div className="flex flex-col gap-2.5 px-6 pb-3 max-sm:px-4">
          {blocked && (
            <Callout tone="danger" role="alert" title={t('system.banner.blockedTitle')}>
              <p>{t('system.banner.blockedBody')}</p>
              <div className="mt-2">
                <Button size="sm" loading={restore.isPending} onClick={doRestore}>{t('system.restore.button')}</Button>
              </div>
            </Callout>
          )}
          {status.state.state === 'failed' && (
            <Callout tone="danger" role="alert" title={t('system.banner.failedTitle')}>
              <span className="selectable">{status.state.reason}</span>
            </Callout>
          )}
          {status.protection.state === 'unavailable' && (
            <Callout tone="danger" role="alert" title={t('system.banner.unavailableTitle')}>
              <span className="selectable">{status.protection.reason}</span> {t('system.banner.unavailableBody')}
            </Callout>
          )}
          {on && !status.ip_protection_enabled && (
            <Callout tone="warn" title={t('system.banner.offTitle')}>{t('system.banner.offBody')}</Callout>
          )}
          {status.last_error && status.state.state !== 'failed' && (
            <Callout tone="warn" title={t('system.banner.lastError')}><span className="selectable">{status.last_error}</span></Callout>
          )}
          <Summary s={status} lang={lang} />
        </div>

        {lanes.length > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-t border-line px-6 py-2 max-sm:px-4">
            <Segmented<LaneFilter>
              label={t('system.lanes.filter')}
              value={filter}
              onChange={setFilter}
              options={LANE_FILTERS.map((f) => ({ value: f, label: <>{t(`system.lanes.filters.${f}`)} <span className="tnum text-fg-subtle">{counts[f]}</span></>, ariaLabel: `${t(`system.lanes.filters.${f}`)}, ${counts[f]}` }))}
            />
            <SearchInput value={search} onChange={setSearch} placeholder={t('system.lanes.search')} clearLabel={t('common.clear')} />
            <span className="ml-auto text-xs text-fg-subtle" aria-live="polite">{t('system.lanes.shown', { shown: shown.length, total: lanes.length })}</span>
          </div>
        )}
        <div className={cn('flex min-h-[280px] flex-1 flex-col', lanes.length > 0 && 'border-t border-line')}>{body}</div>
      </div>

      {active && (
        <div className={cn(narrow && 'absolute inset-y-0 right-0 z-20 shadow-[-8px_0_24px_rgb(0_0_0/0.25)]', 'h-full')}>
          <LaneInspector lane={active} lang={lang} pending={pending.has(active.id)} onRefresh={() => refreshOne(active.id)} onClose={() => setActiveId(null)} />
        </div>
      )}
    </div>
  );
}
