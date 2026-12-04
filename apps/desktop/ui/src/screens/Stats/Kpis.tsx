import { Sparkline } from '@/components/charts';
import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import type { StatsReport } from '@/api/stats';
import { KpiCard } from './Cards';
import { fmtBytes, fmtDuration, fmtInt, fmtPercent } from './format';
import { decimate, networkLine, probeSuccess } from './model';

/** G9 + section 3.1: the KPI row. Every number is measured; absent data shows an en dash, never a made-up value. */
export function Kpis({ report, lang }: { report: StatsReport; lang: string }) {
  const { t } = useTranslation();
  const o = report.overview;
  const tot = o.totals;
  const pts = useMemo(() => decimate(report.series.points, 48), [report.series.points]);
  const sp = (pick: (p: (typeof pts)[number]) => number, format: (n: number) => string, color?: string) => (
    <Sparkline values={pts.map(pick)} format={format} color={color} height={24} />
  );
  const net = networkLine(o.network);
  const succ = probeSuccess(report);
  return (
    <div role="group" aria-label={t('stats.kpi.label')} className="grid gap-2.5 [grid-template-columns:repeat(auto-fill,minmax(184px,1fr))]">
      <KpiCard
        label={t('stats.kpi.traffic')}
        value={fmtBytes(tot.bytes_in + tot.bytes_out, lang)}
        detail={<><span aria-hidden>↓</span><span className="sr-only">{t('stats.in')}</span> {fmtBytes(tot.bytes_in, lang)} · <span aria-hidden>↑</span><span className="sr-only">{t('stats.out')}</span> {fmtBytes(tot.bytes_out, lang)}</>}
        spark={sp((p) => p.bytes_in + p.bytes_out, (n) => fmtBytes(n, lang))}
        hint={t('stats.kpi.trafficHint')}
      />
      <KpiCard
        label={t('stats.kpi.exitIps')}
        value={fmtInt(tot.exit_ips_seen, lang)}
        detail={t('stats.kpi.exitIpsHint')}
        spark={sp((p) => p.distinct_exits, (n) => fmtInt(n, lang), 'var(--chart-2)')}
        note={
          <span data-testid="network-note">
            {net ? t('stats.kpi.network', { relays: fmtInt(net.relays, lang), exits: fmtInt(net.exits, lang) }) : t('stats.kpi.networkNone')}
          </span>
        }
        className="sm:col-span-1"
      />
      <KpiCard label={t('stats.kpi.countries')} value={fmtInt(tot.countries_seen, lang)} detail={o.network.exit_countries_known != null ? t('stats.kpi.countriesNet', { n: fmtInt(o.network.exit_countries_known, lang) }) : undefined} />
      <KpiCard label={t('stats.kpi.asns')} value={fmtInt(tot.asns_seen, lang)} detail={t('stats.kpi.asnsHint')} />
      <KpiCard label={t('stats.kpi.connections')} value={fmtInt(tot.connections, lang)} detail={t('stats.kpi.sessions', { n: fmtInt(tot.sessions, lang) })} spark={sp((p) => p.connections, (n) => fmtInt(n, lang), 'var(--chart-3)')} />
      <KpiCard label={t('stats.kpi.identity')} value={fmtInt(tot.identity_changes, lang)} detail={t('stats.kpi.identityHint')} spark={sp((p) => p.identity_changes, (n) => fmtInt(n, lang), 'var(--chart-4)')} />
      <KpiCard label={t('stats.kpi.uptime')} value={fmtDuration(tot.engine_uptime_secs, lang)} detail={t('stats.kpi.uptimeHint')} />
      <KpiCard
        label={t('stats.kpi.probes')}
        value={succ == null ? t('common.unknown') : fmtPercent(succ, lang)}
        detail={succ == null ? t('stats.kpi.probesNone') : t('stats.kpi.probesCount', { ok: fmtInt(tot.probes_ok, lang), total: fmtInt(tot.probes_ok + tot.probes_failed, lang) })}
      />
      <KpiCard label={t('stats.kpi.live')} value={fmtInt(o.live_exit_ips, lang)} detail={t('stats.kpi.liveHint')} />
    </div>
  );
}
