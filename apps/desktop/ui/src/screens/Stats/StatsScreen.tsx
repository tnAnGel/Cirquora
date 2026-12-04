import { useCallback, useState } from 'react';
import { BarChart3, ServerCrash, ShieldOff } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { STATS_RANGES, useSaveStatsSettings, useStatsOverview, useStatsReport, useStatsSettings, useStatsSync } from '@/api/stats';
import type { ExitSort, StatsRange } from '@/api/stats';
import { backendKind } from '@/api/transport';
import { Badge, Button, Callout, EmptyState, ErrorState, Segmented, cn } from '@/components/ui';
import { useAppStore } from '@/store/appStore';
import { toast } from '@/store/toastStore';
import { ChartSkeleton, KpiSkeleton } from './Cards';
import { Charts } from './Charts';
import { ExitTable } from './ExitTable';
import { Kpis } from './Kpis';
import { StatsSettingsBlock } from './StatsSettingsBlock';
import { fmtDateTime } from './format';
import { readRange, reportState, writeRange } from './model';

function Skeleton() {
  const { t } = useTranslation();
  return (
    <div aria-busy="true" aria-label={t('common.loading')} className="flex flex-col gap-3">
      <div className="grid gap-2.5 [grid-template-columns:repeat(auto-fill,minmax(184px,1fr))]">{Array.from({ length: 9 }, (_, i) => <KpiSkeleton key={i} />)}</div>
      <div className="grid gap-3 [grid-template-columns:repeat(2,minmax(0,1fr))] max-[900px]:[grid-template-columns:minmax(0,1fr)]">
        <div className="col-span-full rounded-lg border border-line bg-surface p-4"><ChartSkeleton height={230} /></div>
        {Array.from({ length: 4 }, (_, i) => <div key={i} className="rounded-lg border border-line bg-surface p-4"><ChartSkeleton /></div>)}
      </div>
    </div>
  );
}

/** «Статистика»: measured usage of Tor through Cirquora. */
export function StatsScreen() {
  const { t } = useTranslation();
  const lang = useAppStore((s) => s.lang);
  const [range, setRangeState] = useState<StatsRange>(readRange);
  const [exitSort, setExitSort] = useState<ExitSort>('traffic');
  const setRange = useCallback((r: StatsRange) => {
    setRangeState(r);
    writeRange(r);
  }, []);
  useStatsSync();
  const q = useStatsReport(range, exitSort);
  const allTime = useStatsOverview();
  const { settings } = useStatsSettings();
  const save = useSaveStatsSettings();
  const report = q.data;
  const state = reportState(report, q.isLoading, q.isError && !report);
  const demo = backendKind() === 'dev';
  const noBackend = q.error?.code === 'no_backend';
  const turnOn = () =>
    save.mutate({ ...settings, enabled: true }, { onSuccess: () => toast.success(t('stats.settings.enabledToast')), onError: (e) => toast.error(t('stats.settings.saveFailed'), e.message) });

  const since = report?.overview.since ?? null;
  const rangeOptions = STATS_RANGES.map((r) => ({ value: r, label: t(`stats.range.${r}` as 'stats.range.day') }));

  let body;
  if (state === 'loading') body = <Skeleton />;
  else if (state === 'error') {
    body = noBackend ? (
      <EmptyState icon={<ServerCrash size={24} aria-hidden />} title={t('app.noBackend')} body={t('app.noBackendHint')} />
    ) : (
      <ErrorState title={t('stats.loadFailed')} error={q.error} onRetry={() => void q.refetch()} />
    );
  } else if (state === 'disabled') {
    body = (
      <EmptyState
        icon={<ShieldOff size={24} aria-hidden />}
        title={t('stats.disabled.title')}
        body={t('stats.disabled.body')}
        action={<Button variant="primary" loading={save.isPending} onClick={turnOn}>{t('stats.disabled.turnOn')}</Button>}
      />
    );
  } else if (state === 'empty') {
    body = (
      <EmptyState
        icon={<BarChart3 size={24} aria-hidden />}
        title={t('stats.empty.title')}
        body={since ? t('stats.empty.bodySince', { date: fmtDateTime(since, lang) }) : t('stats.empty.body')}
      />
    );
  } else if (report) {
    body = (
      <div className={cn('flex flex-col gap-3 transition-opacity', q.isPlaceholderData && 'opacity-60')} aria-busy={q.isPlaceholderData || undefined}>
        {!report.overview.collecting && (
          <Callout tone="warn" role="status" title={t('stats.banner.offTitle')}>{t('stats.banner.offBody')}</Callout>
        )}
        {q.isError && (
          <Callout tone="danger" role="alert" title={t('stats.banner.staleTitle')}>
            <span className="selectable">{q.error?.message}</span>
          </Callout>
        )}
        <Kpis report={report} lang={lang} />
        <Charts report={report} lang={lang} exitSort={exitSort} onExitSort={setExitSort} />
        <ExitTable lang={lang} total={allTime.data?.totals.exit_ips_seen ?? report.overview.totals.exit_ips_seen} />
        <p className="px-1 text-xs text-fg-subtle">{t('stats.attributionNote')}</p>
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto flex max-w-[1320px] flex-col gap-3 px-6 pt-5 pb-8 max-sm:px-4">
        <header className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <h2 className="flex flex-wrap items-center gap-2 text-xl font-semibold tracking-tight">
              {t('stats.title')}
              {demo && <Badge tone="warn" title={t('stats.demoHint')}>{t('stats.demo')}</Badge>}
            </h2>
            <p className="mt-0.5 text-sm text-fg-muted">
              {t('stats.subtitle')}
              {since && state !== 'error' && <span className="text-fg-subtle"> {t('stats.since', { date: fmtDateTime(since, lang) })}</span>}
            </p>
          </div>
          <Segmented<StatsRange> label={t('stats.range.label')} value={range} onChange={setRange} options={rangeOptions} />
        </header>
        {body}
        <StatsSettingsBlock className="mt-2" />
      </div>
    </div>
  );
}
