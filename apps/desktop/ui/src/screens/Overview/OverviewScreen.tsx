import { useMemo } from 'react';
import type { ReactNode } from 'react';
import { ArrowDown, ArrowUp, Play, RefreshCw, Shuffle, Square } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useEngine, useEngineActions, useGroups, useOverview } from '@/api/hooks';
import { useProxyStore } from '@/store/proxyStore';
import { useTrafficStore } from '@/store/trafficStore';
import { useActivityStore } from '@/store/activityStore';
import { useUiStore } from '@/store/uiStore';
import { toast } from '@/store/toastStore';
import { Button, ErrorState, StatusDot, Tooltip, cn } from '@/components/ui';
import { useProxyActions } from '@/lib/useProxyActions';
import { useGeoipView } from '@/lib/geoip';
import { redact } from '@/lib/activity';
import { poolStats } from './poolStats';
import { formatClock, formatRate } from '@/lib/format';
import { isServing } from '@/lib/status';
import { useEngineView, useLiveCounts } from '@/lib/useLiveStatus';
import { Sparkline } from './Sparkline';
import type { LogLevel } from '@/api/types';

function Stat({ label, children, sub, title }: { label: string; children: ReactNode; sub?: ReactNode; title?: string }) {
  return (
    <div className="min-w-0 border-r border-b border-line px-4 py-3" title={title}>
      <div className="text-xs font-medium tracking-wide text-fg-subtle uppercase">{label}</div>
      <div className="mt-1 text-[22px] leading-7 font-semibold tracking-tight">{children}</div>
      {sub && <div className="mt-0.5 text-sm text-fg-muted">{sub}</div>}
    </div>
  );
}

const levelTone = { debug: 'idle', info: 'info', warn: 'warn', error: 'danger' } as const;
const important = (l: LogLevel, c: string) => l === 'warn' || l === 'error' || c === 'engine';

export function OverviewScreen() {
  const { t } = useTranslation();
  const engineQ = useEngine();
  const overviewQ = useOverview();
  const engine = useEngineView();
  const c = useLiveCounts();
  const { start, stop, refresh } = useEngineActions();
  const samples = useTrafficStore((s) => s.samples);
  const events = useActivityStore((s) => s.events);
  const groupsQ = useGroups();
  const geoip = useGeoipView();
  const actions = useProxyActions();
  const order = useProxyStore((s) => s.order);
  const configs = useProxyStore((s) => s.configs);
  const statuses = useProxyStore((s) => s.statuses);
  const setScreen = useUiStore((s) => s.setScreen);
  const setFilters = useUiStore((s) => s.setFilters);

  const groupRows = useMemo(() => {
    const m = new Map<string | null, { running: number; total: number }>();
    for (const id of order) {
      const g = configs[id]?.group ?? null;
      const e = m.get(g) ?? { running: 0, total: 0 };
      e.total++;
      if (statuses[id] && isServing(statuses[id].state)) e.running++;
      m.set(g, e);
    }
    const rows = (groupsQ.data ?? []).map((g) => ({ id: g.id as string | null, name: g.name, ...(m.get(g.id) ?? { running: 0, total: 0 }) }));
    const none = m.get(null);
    if (none) rows.push({ id: null, name: t('overview.ungrouped'), ...none });
    return rows;
  }, [order, configs, statuses, groupsQ.data, t]);

  const stats = useMemo(() => poolStats(order, statuses), [order, statuses]);
  const recent = useMemo(() => events.filter((e) => important(e.level, e.component)).slice(0, 8), [events]);

  if (engineQ.isError && overviewQ.isError) {
    return <ErrorState title={t('overview.loadFailed')} error={engineQ.error} onRetry={() => { void engineQ.refetch(); void overviewQ.refetch(); }} />;
  }

  const engineStopped = engine.state === 'stopped' || engine.state === 'failed';
  const latest = samples[samples.length - 1];
  const peak = samples.reduce((m, x) => Math.max(m, x.inBps, x.outBps), 0);
  const span = samples.length > 1 ? Math.round((samples[samples.length - 1]!.t - samples[0]!.t) / 1000) : 0;

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto flex max-w-[1100px] flex-col gap-5 p-5">
        {/* state strip: one bordered band, hairline separators, not a card grid */}
        <section aria-label={t('overview.title')} className="overflow-hidden rounded-lg border border-line bg-surface">
          <div className="-mr-px -mb-px grid grid-cols-[repeat(auto-fit,minmax(150px,1fr))]">
          <Stat
            label={t('overview.engine')}
            sub={engine.error ? <span className="text-danger">{engine.error}</span> : undefined}
          >
            <span className="flex items-center gap-2 text-[17px]">
              <StatusDot tone={engine.tone} pulse={engine.state === 'bootstrapping'} className="h-2.5 w-2.5" />
              {engine.label}
            </span>
          </Stat>
          <Stat label={t('overview.running')} sub={t('overview.ofTotal', { total: c.total })}>
            <span className="tnum">{c.running}</span>
          </Stat>
          <Stat label={t('overview.problems')} sub={c.problem === 0 ? t('overview.noProblems') : undefined}>
            <span className={`tnum ${c.problem > 0 ? 'text-danger' : ''}`}>{c.problem}</span>
          </Stat>
          <Stat
            label={t('overview.unique')}
            title={t('overview.duplicatesHint')}
            sub={stats.serving === 0 ? undefined : stats.duplicates === 0 && stats.unknown === 0 ? t('overview.allUnique') : t('overview.uniqueOf', { unique: stats.unique, serving: stats.serving })}
          >
            <span className={cn('tnum', stats.duplicates > 0 && 'text-warn')}>
              {stats.serving === 0 ? '–' : stats.duplicates > 0 ? t('overview.duplicates', { count: stats.duplicates }) : stats.unique}
            </span>
          </Stat>
          <Stat label={t('overview.connections')}>
            <span className="tnum">{c.conns}</span>
          </Stat>
          <Stat label={t('overview.rate')}>
            <span className="mono flex flex-col text-[13px] leading-5 font-medium">
              <span className="flex items-center gap-1.5"><ArrowDown size={12} className="text-accent-text" aria-label={t('overview.down')} />{formatRate(c.rateIn)}</span>
              <span className="flex items-center gap-1.5 text-fg-muted"><ArrowUp size={12} aria-label={t('overview.up')} />{formatRate(c.rateOut)}</span>
            </span>
          </Stat>
          </div>
        </section>

        <div className="flex flex-wrap items-center gap-2" role="group" aria-label={t('overview.quick')}>
          {engineStopped ? (
            <Button variant="primary" loading={start.isPending} onClick={() => start.mutate(undefined, { onError: (e) => toast.error(t('engine.startFailed'), e.message) })}>
              <Play size={13} aria-hidden /> {t('engine.start')}
            </Button>
          ) : (
            <Button loading={stop.isPending} onClick={() => stop.mutate(undefined, { onError: (e) => toast.error(t('engine.stopFailed'), e.message) })} disabled={engine.state === 'stopping'}>
              <Square size={12} aria-hidden /> {t('engine.stop')}
            </Button>
          )}
          <Button
            loading={refresh.isPending}
            disabled={!engine.ready}
            onClick={() => refresh.mutate(undefined, { onSuccess: () => toast.success(t('engine.refreshed')), onError: (e) => toast.error(t('engine.refresh'), e.message) })}
          >
            <RefreshCw size={13} aria-hidden /> {t('engine.refresh')}
          </Button>
          <span className="mx-1 h-5 w-px bg-line max-sm:hidden" aria-hidden />
          <Tooltip label={c.total === 0 ? t('overview.noEndpointsHint') : t('overview.startAll')}>
            <span>
              <Button disabled={stats.startable === 0} onClick={() => void actions.startAll()}>
                <Play size={13} aria-hidden /> {t('overview.startAll')}
                {stats.startable > 0 && <span className="tnum text-fg-subtle">{stats.startable}</span>}
              </Button>
            </span>
          </Tooltip>
          <Button disabled={stats.stoppable === 0} onClick={() => actions.stopAll()}>
            <Square size={12} aria-hidden /> {t('overview.stopAll')}
            {stats.stoppable > 0 && <span className="tnum text-fg-subtle">{stats.stoppable}</span>}
          </Button>
          <Button disabled={stats.serving === 0} onClick={() => void actions.rotate('all')}>
            <Shuffle size={13} aria-hidden /> {t('overview.newIpAll')}
          </Button>
          <button
            type="button"
            onClick={() => setScreen('settings')}
            title={t('overview.geoipHint')}
            className="ml-auto inline-flex h-8 items-center gap-1.5 rounded-md px-2 text-sm text-fg-muted transition-colors hover:bg-hover hover:text-fg active:bg-pressed"
          >
            <StatusDot tone={geoip.tone} pulse={geoip.busy} />
            <span className="font-medium">{t('overview.geoip')}</span>
            <span className="max-w-[220px] truncate">{geoip.summary}</span>
          </button>
          {engineStopped && <span className="w-full text-sm text-fg-muted">{t('engine.stoppedHint')}</span>}
        </div>

        <div className="grid gap-5 lg:grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)]">
          <div className="flex min-w-0 flex-col gap-5">
            <section>
              <div className="mb-1.5 flex items-baseline justify-between">
                <h2 className="text-base font-semibold">{t('overview.trafficTitle')}</h2>
                <span className="text-xs text-fg-subtle">{span > 0 ? t('overview.trafficHint', { seconds: span }) : ''}</span>
              </div>
              <div className="rounded-lg border border-line bg-surface p-3">
                {samples.length < 2 ? (
                  <div className="flex h-24 items-center justify-center text-sm text-fg-subtle">{t('overview.trafficCollecting')}</div>
                ) : (
                  <Sparkline samples={samples} label={t('overview.trafficTitle')} />
                )}
                {latest && (
                  <div className="mono mt-1 flex gap-4 text-xs text-fg-muted">
                    <span className="flex items-center gap-1 text-accent-text"><ArrowDown size={11} aria-hidden />{formatRate(latest.inBps)}</span>
                    <span className="flex items-center gap-1"><ArrowUp size={11} aria-hidden />{formatRate(latest.outBps)}</span>
                    <span className="ml-auto text-fg-subtle">{t('overview.peak')} {formatRate(peak)}</span>
                  </div>
                )}
              </div>
            </section>

            <section>
              <div className="mb-1.5 flex items-baseline justify-between">
                <h2 className="text-base font-semibold">{t('overview.events')}</h2>
                <button type="button" onClick={() => setScreen('activity')} className="rounded-md px-1.5 py-0.5 text-sm text-accent-text transition-colors hover:bg-hover active:bg-pressed">{t('overview.viewAll')}</button>
              </div>
              <div className="rounded-lg border border-line bg-surface">
                {recent.length === 0 ? (
                  <p className="px-3 py-6 text-center text-sm text-fg-subtle">{t('overview.eventsEmpty')}</p>
                ) : (
                  <ul className="divide-y divide-line">
                    {recent.map((e, i) => (
                      <li key={`${e.ts_ms}-${i}`} className="flex items-start gap-2.5 px-3 py-2 text-base">
                        <StatusDot tone={levelTone[e.level]} className="mt-1.5" />
                        <span className="mono w-[58px] shrink-0 text-xs leading-5 text-fg-subtle">{formatClock(e.ts_ms)}</span>
                        <span className="w-16 shrink-0 truncate text-xs leading-5 text-fg-subtle uppercase" title={e.component}>{e.component}</span>
                        <span className="selectable min-w-0 flex-1 break-words">{redact(e.message)}</span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </section>
          </div>

          <section className="min-w-0">
            <h2 className="mb-1.5 text-base font-semibold">{t('overview.groups')}</h2>
            <div className="rounded-lg border border-line bg-surface">
              {groupRows.length === 0 ? (
                <p className="px-3 py-6 text-center text-sm text-fg-subtle">{t('overview.groupsEmpty')}</p>
              ) : (
                <ul className="divide-y divide-line">
                  {groupRows.map((g) => (
                    <li key={g.id ?? '__none'}>
                      <button
                        type="button"
                        onClick={() => {
                          setFilters({ group: g.id ?? '__none', status: 'all', search: '', country: '' });
                          setScreen('proxies');
                        }}
                        title={g.name}
                        className="flex w-full items-center gap-2.5 px-3 py-2 text-left text-base transition-colors hover:bg-hover active:bg-pressed"
                      >
                        <StatusDot tone={g.total === 0 || g.running === 0 ? 'idle' : g.running === g.total ? 'ok' : 'warn'} />
                        <span className="min-w-0 flex-1 truncate">{g.name}</span>
                        <span className="tnum shrink-0 text-sm whitespace-nowrap text-fg-muted">{t('overview.groupRunning', { running: g.running, total: g.total })}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}
