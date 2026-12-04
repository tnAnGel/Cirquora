import { AreaChart, BarList, Bars, Donut, Heatmap, Histogram, barsTable, donutTable, heatmapTable, rankedTable, seriesTable } from '@/components/charts';
import type { TimeSeries as ChartSeries, TooltipExtraRow } from '@/components/charts';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { ExitSort, StatsReport } from '@/api/stats';
import { Segmented } from '@/components/ui';
import { ChartPanel } from './Cards';
import { TOP_SORTS, asnData, countryData, endpointData, exitFormatter, latencyBins, seriesPoints, topExitData, uniquenessData } from './chartData';
import type { TopSort } from './chartData';
import { fmtBytes, fmtDate, fmtHour, fmtDateTime, fmtInt, fmtPercent, fmtShortDate } from './format';
import { heatTotal, rebucket, stepOptions } from './model';

const sum = (xs: Array<{ value: number }>) => xs.reduce((a, x) => a + x.value, 0);

const STEP_KEY: Record<number, 'hour' | 'day' | 'week'> = { 3600: 'hour', 86400: 'day', 604800: 'week' };

/** The G1-G10 chart grid. Pure presentation of the report; every chart carries its own table alternative. */
export function Charts({ report, lang, exitSort, onExitSort }: { report: StatsReport; lang: string; exitSort: ExitSort; onExitSort: (s: ExitSort) => void }) {
  const { t } = useTranslation();
  const fmtB = (n: number) => fmtBytes(n, lang);
  const fmtN = (n: number) => fmtInt(n, lang);
  const other = t('charts.other');
  const tot = report.overview.totals;
  const topSort: TopSort = (TOP_SORTS as readonly string[]).includes(exitSort) ? (exitSort as TopSort) : 'traffic';

  // G1: area with step selector (coarser than the measured bucket only).
  const native = report.series.bucket_secs;
  const steps = useMemo(() => stepOptions(native), [native]);
  const [stepPick, setStepPick] = useState<number>(0);
  const step = steps.includes(stepPick) ? stepPick : native;
  const points = useMemo(() => rebucket(report.series.points, native, step), [report.series.points, native, step]);
  const merged = step > native;
  const lookup = useMemo(() => new Map(points.map((p) => [p.ts * 1000, p])), [points]);
  const areaSeries = useMemo<ChartSeries[]>(
    () => [
      { id: 'in', label: t('stats.in'), points: seriesPoints(points, (p) => p.bytes_in) },
      { id: 'out', label: t('stats.out'), points: seriesPoints(points, (p) => p.bytes_out) },
    ],
    [points, t],
  );
  const tooltipExtra = (tMs: number): TooltipExtraRow[] | undefined => {
    const p = lookup.get(tMs);
    if (!p) return undefined;
    const rows = [
      { label: t('stats.kpi.connections'), value: fmtN(p.connections) },
      { label: t('stats.kpi.identity'), value: fmtN(p.identity_changes) },
    ];
    if (!merged) rows.push({ label: t('stats.charts.exitsInBucket'), value: fmtN(p.distinct_exits) });
    return rows;
  };
  const stepLabel = (s: number) => t(`stats.step.${STEP_KEY[s] ?? 'day'}` as 'stats.step.day');

  // G2 / G3 donuts
  const countries = useMemo(() => countryData(report.countries, lang), [report.countries, lang]);
  const asns = useMemo(() => asnData(report.asns), [report.asns]);
  const hdr = { label: t('stats.charts.name'), value: t('stats.charts.traffic'), share: t('stats.charts.share') };

  // G4 / G5 bars
  const topExits = useMemo(() => topExitData(report.top_exits, topSort, lang), [report.top_exits, topSort, lang]);
  const fmtTop = exitFormatter(topSort, lang);
  const endpoints = useMemo(() => endpointData(report.top_endpoints), [report.top_endpoints]);

  // G6 latency
  const bins = useMemo(() => latencyBins(report.latency, (k: 'good' | 'fair' | 'poor') => t(`stats.latency.${k}` as 'stats.latency.good')), [report.latency, t]);
  const latTable = barsTable(t('stats.charts.latencyTitle'), t('stats.charts.latencyRange'), bins.map((b) => ({ id: b.id, label: b.label, fullLabel: b.fullLabel })), [{ id: 'v', label: t('stats.charts.probes'), values: bins.map((b) => b.value) }], fmtN);

  // G8 new/distinct exits per bucket
  const nativePts = report.series.points;
  const dayBars = useMemo(() => {
    const hourly = native < 86400;
    return {
      categories: nativePts.map((p) => ({ id: String(p.ts), label: hourly ? fmtHour(p.ts, lang) : fmtShortDate(p.ts, lang), fullLabel: hourly ? fmtDateTime(p.ts, lang) : fmtDate(p.ts, lang) })),
      series: [{ id: 'd', label: t('stats.charts.exitsInBucket'), values: nativePts.map((p) => p.distinct_exits) }],
    };
  }, [nativePts, native, lang, t]);

  // G10 uniqueness
  const uniq = useMemo(
    () => uniquenessData(report.uniqueness_success_rate, tot.identity_changes, tot.duplicate_unresolved, { unique: t('stats.charts.uniqUnique'), dup: t('stats.charts.uniqDup') }),
    [report.uniqueness_success_rate, tot.identity_changes, tot.duplicate_unresolved, t],
  );

  const timeHdr = t('stats.charts.time');
  return (
    <div className="grid gap-3 [grid-template-columns:repeat(2,minmax(0,1fr))] max-[900px]:[grid-template-columns:minmax(0,1fr)]">
      <ChartPanel
        className="col-span-full"
        title={t('stats.charts.trafficTitle')}
        desc={t('stats.charts.trafficDesc')}
        actions={steps.length > 1 ? <Segmented size="sm" label={t('stats.step.label')} value={String(step)} onChange={(v) => setStepPick(Number(v))} options={steps.map((s) => ({ value: String(s), label: stepLabel(s) }))} /> : undefined}
        table={seriesTable(t('stats.charts.trafficTitle'), timeHdr, areaSeries, fmtB, lang)}
        empty={tot.bytes_in + tot.bytes_out === 0}
        footer={merged ? t('stats.charts.mergedNote') : undefined}
      >
        <AreaChart series={areaSeries} title={t('stats.charts.trafficTitle')} format={fmtB} height={230} tooltipExtra={tooltipExtra} />
      </ChartPanel>

      <ChartPanel title={t('stats.charts.countriesTitle')} desc={t('stats.charts.countriesDesc')} table={donutTable(t('stats.charts.countriesTitle'), countries, 8, other, hdr, fmtB, lang)} empty={sum(countries) === 0}>
        <Donut data={countries} title={t('stats.charts.countriesTitle')} format={fmtB} maxSegments={8} centerLabel={t('stats.charts.countriesCenter', { n: fmtN(tot.countries_seen) })} />
      </ChartPanel>
      <ChartPanel title={t('stats.charts.asnTitle')} desc={t('stats.charts.asnDesc')} table={donutTable(t('stats.charts.asnTitle'), asns, 8, other, hdr, fmtB, lang)} empty={sum(asns) === 0}>
        <Donut data={asns} title={t('stats.charts.asnTitle')} format={fmtB} maxSegments={8} centerLabel={t('stats.charts.asnCenter', { n: fmtN(tot.asns_seen) })} />
      </ChartPanel>

      <ChartPanel
        title={t('stats.charts.topExitsTitle')}
        desc={t('stats.charts.topExitsDesc')}
        actions={
          <Segmented<TopSort>
            size="sm"
            label={t('stats.charts.topSortLabel')}
            value={topSort}
            onChange={onExitSort}
            options={TOP_SORTS.map((s) => ({ value: s, label: t(`stats.sort.${s}` as 'stats.sort.traffic') }))}
          />
        }
        table={rankedTable(t('stats.charts.topExitsTitle'), topExits, { label: 'IP', value: t(`stats.sort.${topSort}` as 'stats.sort.traffic'), share: t('stats.charts.share') }, fmtTop, lang)}
        footer={topSort === 'traffic' ? t('stats.attribution') : undefined}
        empty={topExits.length === 0}
      >
        <BarList data={topExits} title={t('stats.charts.topExitsTitle')} format={fmtTop} monoLabels maxRows={10} />
      </ChartPanel>
      <ChartPanel title={t('stats.charts.endpointsTitle')} desc={t('stats.charts.endpointsDesc')} table={rankedTable(t('stats.charts.endpointsTitle'), endpoints, { label: t('stats.charts.name'), value: t('stats.charts.traffic'), share: t('stats.charts.share') }, fmtB, lang)} footer={t('stats.attribution')} empty={endpoints.length === 0}>
        <BarList data={endpoints} title={t('stats.charts.endpointsTitle')} format={fmtB} maxRows={10} />
      </ChartPanel>

      <ChartPanel title={t('stats.charts.latencyTitle')} desc={t('stats.charts.latencyDesc')} table={latTable} empty={sum(bins) === 0}>
        <Histogram bins={bins} title={t('stats.charts.latencyTitle')} valueLabel={t('stats.charts.probes')} format={fmtN} />
      </ChartPanel>
      <ChartPanel
        title={t('stats.charts.uniqTitle')}
        desc={t('stats.charts.uniqDesc')}
        table={donutTable(t('stats.charts.uniqTitle'), uniq, 2, other, { label: t('stats.charts.name'), value: t('stats.kpi.identity'), share: t('stats.charts.share') }, fmtN, lang)}
      >
        {uniq.length === 0 ? (
          <p className="py-6 text-center text-sm text-fg-subtle">{t('stats.charts.uniqNone')}</p>
        ) : (
          <Donut data={uniq} title={t('stats.charts.uniqTitle')} format={fmtN} size={128} centerValue={fmtPercent(report.uniqueness_success_rate, lang, 1)} centerLabel={t('stats.charts.uniqCenter')} />
        )}
      </ChartPanel>

      <ChartPanel className="col-span-full" title={t('stats.charts.heatTitle')} desc={t('stats.charts.heatDesc')} table={heatmapTable(t('stats.charts.heatTitle'), t('stats.charts.weekday'), report.heatmap.bytes, fmtB, lang)} empty={heatTotal(report.heatmap.bytes) === 0}>
        <Heatmap values={report.heatmap.bytes} title={t('stats.charts.heatTitle')} valueLabel={t('stats.charts.traffic')} format={fmtB} />
        <span className="sr-only">{t('stats.charts.heatTotal', { total: fmtB(heatTotal(report.heatmap.bytes)) })}</span>
      </ChartPanel>

      <ChartPanel
        className="col-span-full"
        title={t('stats.charts.newTitle')}
        desc={t('stats.charts.newDesc', { step: native >= 86400 ? t('stats.step.dayLower') : t('stats.step.hourLower') })}
        table={barsTable(t('stats.charts.newTitle'), timeHdr, dayBars.categories, dayBars.series, fmtN)}
        empty={nativePts.every((p) => p.distinct_exits === 0)}
      >
        <Bars categories={dayBars.categories} series={dayBars.series} title={t('stats.charts.newTitle')} format={fmtN} height={180} />
      </ChartPanel>
    </div>
  );
}
