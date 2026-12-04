import { useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Wifi } from 'lucide-react';
import { Segmented, TooltipProvider } from '@/components/ui';
import {
  AreaChart, BarList, Bars, ChartCard, Donut, Heatmap, Histogram, KpiCard, LineChart, Sparkline, barsTable, donutTable, formatBytesL, formatDurationL, formatNumber, heatmapTable, rankedTable, seriesTable,
} from './index';
import type { Datum, TimeSeries } from './index';

/** Dev-only gallery (`/?charts=1`): every chart in every state; the theme/language switches are real. */
const COUNTRIES = ['DE', 'NL', 'US', 'FR', 'SE', 'CH', 'RO', 'CA', 'FI', 'AT', 'NO', 'PL'];
const rnd = (seed: number) => () => ((seed = (seed * 1664525 + 1013904223) % 4294967296) / 4294967296);

function mkSeries(n: number, step: number, seed: number): TimeSeries[] {
  const r = rnd(seed);
  const t0 = Date.now() - n * step;
  const mk = (id: string, label: string, k: number): TimeSeries => ({
    id,
    label,
    points: Array.from({ length: n }, (_, i) => ({ t: t0 + i * step, v: Math.max(0, (Math.sin(i / 17) + 1.4) * 4e6 * k + r() * 2e6 * k + (i % 97 === 0 ? 3e7 * k : 0)) })),
  });
  return [mk('in', 'Download', 1), mk('out', 'Upload', 0.3)];
}

function Cell({ title, children, wide }: { title: string; children: ReactNode; wide?: boolean }) {
  return (
    <div className={wide ? 'col-span-full' : ''}>
      <div className="mb-1 text-xs uppercase tracking-wide text-fg-subtle">{title}</div>
      {children}
    </div>
  );
}

export default function ChartsGallery() {
  const { t, i18n } = useTranslation();
  const [theme, setTheme] = useState(() => document.documentElement.dataset.theme ?? 'dark');
  const [wide, setWide] = useState('full');
  const bytes = (n: number) => formatBytesL(n);
  const countries: Datum[] = useMemo(() => COUNTRIES.map((c, i) => ({ id: c, label: new Intl.DisplayNames([i18n.language], { type: 'region' }).of(c) ?? c, value: 9e9 / (i + 1) ** 1.4 })), [i18n.language]);
  const long: Datum[] = [
    { id: 'a', label: 'Deutsche Telekom Global Carrier Services Aktiengesellschaft', sub: 'AS3320', value: 4.2e9 },
    { id: 'b', label: '185.220.101.42', sub: 'Hetzner Online GmbH', value: 2e9 },
    { id: 'c', label: 'Short', value: 1e9, badge: <Wifi size={12} aria-hidden /> },
  ];
  const many = useMemo(() => mkSeries(2000, 60_000, 7), []);
  const few = useMemo(() => mkSeries(40, 3_600_000, 3), []);
  const daily = useMemo(() => mkSeries(30, 86_400_000, 5), []);
  const one: TimeSeries[] = [{ id: 'in', label: 'Download', points: [{ t: Date.now(), v: 5e6 }] }];
  const nasty: TimeSeries[] = [{ id: 'x', label: 'Weird', points: [{ t: Date.now() - 1000, v: NaN }, { t: Date.now(), v: Infinity }, { t: NaN, v: 3 }, { t: Date.now() - 3000, v: -50 }] }];
  const heat = useMemo(() => {
    const r = rnd(11);
    return Array.from({ length: 7 }, (_, d) => Array.from({ length: 24 }, (_, h) => Math.round(r() * 40 * (h > 7 && h < 23 ? 1 : 0.15) * (d > 4 ? 0.6 : 1))));
  }, []);
  const lat = [
    { id: 'g', label: '0–350 ms', fullLabel: 'Good: 0–350 ms', value: 412, tone: 'good' as const },
    { id: 'f', label: '351–800 ms', fullLabel: 'Acceptable: 351–800 ms', value: 96, tone: 'fair' as const },
    { id: 'p', label: '> 800 ms', fullLabel: 'Poor: over 800 ms', value: 14, tone: 'poor' as const },
  ];
  const cats = Array.from({ length: 30 }, (_, i) => ({ id: String(i), label: String(i + 1) }));
  const newIps = [{ id: 'new', label: 'New IPs', values: cats.map((_, i) => (i * 7) % 13) }];
  const stack = [{ id: 'a', label: 'Direct', values: cats.map((_, i) => (i * 5) % 11) }, { id: 'b', label: 'Via Tor', values: cats.map((_, i) => (i * 3) % 7) }];
  return (
    <TooltipProvider>
      <div className="h-full overflow-y-auto bg-app p-4 text-fg" data-testid="charts-gallery">
        <div className="mx-auto flex flex-col gap-4" style={{ maxWidth: wide === 'full' ? 1400 : Number(wide) }}>
          <header className="flex flex-wrap items-center justify-between gap-3">
            <h1 className="text-xl font-semibold">Charts gallery (dev)</h1>
            <div className="flex flex-wrap gap-2">
              <Segmented
                value={wide}
                onChange={setWide}
                options={[{ value: '320', label: '320' }, { value: '720', label: '720' }, { value: 'full', label: '1400' }]}
                label="Width"
              />
              <Segmented value={theme} onChange={(v) => { document.documentElement.dataset.theme = v; setTheme(v); }} options={[{ value: 'dark', label: 'Dark' }, { value: 'light', label: 'Light' }]} label="Theme" />
              <Segmented value={i18n.language.slice(0, 2)} onChange={(v) => void i18n.changeLanguage(v)} options={[{ value: 'en', label: 'EN' }, { value: 'ru', label: 'RU' }]} label="Language" />
            </div>
          </header>

          <div className="grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))] gap-3">
            <KpiCard label="Total traffic" value="12.4" unit="GB" delta={{ value: '+8%', direction: 'up', tone: 'neutral' }} spark={few[0]!.points.map((p) => p.v)} hint="Bytes through the app in the selected range" />
            <KpiCard label="Unique exit IPs" value="1 284" delta={{ value: '-3%', direction: 'down', tone: 'bad' }} sub="Relays in consensus: 7 412" spark={[1, 3, 2, 5, 4, 8, 7]} sparkColor="var(--chart-2)" />
            <KpiCard label="Probe success" value="99.2" unit="%" delta={{ value: '0%', direction: 'flat' }} spark={[]} />
            <KpiCard label="Uptime" value={formatDurationL(93784)} sub="since 3 Dec" />
            <KpiCard label="Countries (no data)" value={null} />
            <KpiCard label="Loading" value="" loading />
            <KpiCard label="A really long KPI label that must truncate nicely" value="1" />
          </div>

          <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,420px),1fr))] gap-4">
            <ChartCard title="Traffic over time" description="Download and upload bytes per step." table={seriesTable('Traffic over time', t('charts.time'), few, bytes)} className="col-span-full">
              <AreaChart title="Traffic" series={few} format={bytes} tooltipExtra={() => [{ label: 'Connections', value: formatNumber(42) }, { label: 'Identity changes', value: '1' }]} />
            </ChartCard>
            <ChartCard title="2000 points (LTTB)" description="Decimated to 500 points; hover to check responsiveness.">
              <LineChart title="Many points" series={many} format={bytes} />
            </ChartCard>
            <ChartCard title="Days range" description="30 daily points.">
              <AreaChart title="Daily" series={daily} format={bytes} />
            </ChartCard>
            <ChartCard title="One point"><AreaChart title="One" series={one} format={bytes} /></ChartCard>
            <ChartCard title="Empty"><AreaChart title="Empty" series={[]} /></ChartCard>
            <ChartCard title="NaN / Infinity / negative"><AreaChart title="Nasty" series={nasty} /></ChartCard>
            <ChartCard title="Loading" loading><div /></ChartCard>
            <ChartCard title="Error" error={{ message: 'Daemon is not reachable', code: 'engine' }} onRetry={() => {}}><div /></ChartCard>
            <ChartCard title="Empty state" empty><div /></ChartCard>
          </div>

          <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,420px),1fr))] gap-4">
            <ChartCard title="Traffic by country" description="Top 8 exit countries and Other." table={donutTable('Traffic by country', countries, 8, t('charts.other'), { label: 'Country', value: 'Traffic', share: t('charts.share') }, bytes)}>
              <Donut title="Traffic by country" data={countries} maxSegments={8} format={bytes} centerLabel="Total traffic" />
            </ChartCard>
            <ChartCard title="Donut: long labels / one segment / empty">
              <div className="flex flex-col gap-6">
                <Donut title="Long" data={long} format={bytes} />
                <Donut title="One" data={[{ id: 'x', label: 'Only one', value: 5 }]} />
                <Donut title="Empty" data={[]} />
                <Donut title="Bad" data={[{ id: 'a', label: 'NaN', value: NaN }, { id: 'b', label: 'Neg', value: -4 }]} />
                <Donut title="Uniqueness" data={[{ id: 'u', label: 'Unique', value: 91, color: 'var(--chart-1)' }, { id: 'd', label: 'Duplicates', value: 9, color: 'var(--chart-other)' }]} size={96} legend={false} centerValue="91%" centerLabel="unique" />
              </div>
            </ChartCard>
            <ChartCard title="Top exit IPs" description="By traffic." table={rankedTable('Top exit IPs', long, { label: 'IP', value: 'Traffic', share: t('charts.share') }, bytes)}>
              <BarList title="Top exit IPs" data={long} format={bytes} monoLabels onSelect={() => {}} />
            </ChartCard>
            <ChartCard title="BarList: 12 rows ranked colours / empty">
              <BarList title="Countries" data={countries} format={bytes} rankColors maxRows={10} selectedId="NL" onSelect={() => {}} />
              <BarList title="Empty" data={[]} />
            </ChartCard>
            <ChartCard title="Latency distribution" description="Probes by latency tier." table={barsTable('Latency', 'Range', lat.map((b) => ({ id: b.id, label: b.label, fullLabel: b.fullLabel })), [{ id: 'v', label: 'Probes', values: lat.map((b) => b.value) }])}>
              <Histogram title="Latency" bins={lat} valueLabel="Probes" />
            </ChartCard>
            <ChartCard title="Histogram empty"><Histogram title="Latency" bins={lat.map((b) => ({ ...b, value: 0 }))} valueLabel="Probes" /></ChartCard>
            <ChartCard title="New unique IPs per day" table={barsTable('New IPs', t('charts.day'), cats, newIps)}>
              <Bars title="New IPs" categories={cats} series={newIps} />
            </ChartCard>
            <ChartCard title="Stacked bars">
              <Bars title="Stacked" categories={cats.slice(0, 7)} series={stack} stacked />
            </ChartCard>
            <ChartCard title="Heatmap: activity by weekday and hour" table={heatmapTable('Activity', t('charts.day'), heat)} className="col-span-full">
              <Heatmap title="Activity" values={heat} valueLabel="Connections" />
            </ChartCard>
            <ChartCard title="Heatmap empty"><Heatmap title="Empty" values={[]} valueLabel="Connections" /></ChartCard>
            <ChartCard title="Sparklines">
              <div className="flex flex-col gap-3">
                <Cell title="normal"><Sparkline values={[1, 3, 2, 5, 4, 8, 7, 9]} /></Cell>
                <Cell title="flat"><Sparkline values={[4, 4, 4, 4]} /></Cell>
                <Cell title="one / none / nan"><Sparkline values={[3]} /><Sparkline values={[]} /><Sparkline values={[NaN, Infinity, 2]} /></Cell>
              </div>
            </ChartCard>
          </div>
          <p className="text-xs text-fg-subtle">Palette:</p>
          <div className="flex gap-2">
            {Array.from({ length: 8 }, (_, i) => (
              <span key={i} className="size-6 rounded-md" style={{ background: `var(--chart-${i + 1})` }} />
            ))}
          </div>
        </div>
      </div>
    </TooltipProvider>
  );
}
