import { beforeEach, describe, expect, it } from 'vitest';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import axe from 'axe-core';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import {
  AreaChart, BarList, Bars, ChartCard, Donut, Heatmap, Histogram, KpiCard, LineChart, Sparkline, barsTable, donutTable, formatBytesL, formatDurationL, formatNumber, formatPercent, formatTimeTick,
  groupTopN, heatmapTable, lttb, monotonePath, nearestIndex, niceTicks, rankedTable, seriesTable, timeTicks, weekdayNames,
} from '@/components/charts';

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

const wrap = (ui: ReactNode) => render(<TooltipProvider>{ui}</TooltipProvider>);

describe('formatters', () => {
  it('formats bytes by language with localised units', () => {
    expect(formatBytesL(0, 'en')).toBe('0 B');
    expect(formatBytesL(1536, 'en')).toBe('1.5 KB');
    expect(formatBytesL(1536, 'ru')).toBe('1,5 КБ');
    expect(formatBytesL(5 * 1024 ** 3, 'en')).toBe('5 GB');
    expect(formatBytesL(-1, 'en')).toBe('–');
    expect(formatBytesL(NaN, 'en')).toBe('–');
    expect(formatBytesL(Infinity, 'en')).toBe('–');
  });
  it('formats numbers, percents and durations', () => {
    expect(formatNumber(1234567, 'en')).toBe('1,234,567');
    expect(formatNumber(NaN, 'en')).toBe('–');
    expect(formatPercent(0.256, 'en')).toBe('26%');
    expect(formatPercent(0.0042, 'en')).toBe('0.4%');
    expect(formatDurationL(93784, 'en')).toBe('1d 2h');
    expect(formatDurationL(93784, 'ru')).toBe('1д 2ч');
    expect(formatDurationL(45, 'en')).toBe('45s');
    expect(formatDurationL(-5, 'en')).toBe('–');
  });
  it('picks time axis precision by span', () => {
    const t = Date.UTC(2026, 11, 3, 14, 30);
    expect(formatTimeTick(t, 3_600_000, 'en')).toMatch(/\d\d:\d\d/);
    expect(formatTimeTick(t, 10 * 86_400_000, 'en')).toMatch(/Dec/);
    expect(formatTimeTick(t, 365 * 86_400_000, 'en')).toMatch(/Dec/);
    expect(weekdayNames('en', 1)[0]).toMatch(/Mon/);
    expect(weekdayNames('en', 0)[0]).toMatch(/Sun/);
    expect(weekdayNames('ru', 1)).toHaveLength(7);
  });
});

describe('scale helpers', () => {
  it('niceTicks gives 1/2/5 steps and survives degenerate input', () => {
    const t = niceTicks(0, 97, 5);
    expect(t.ticks).toEqual([0, 20, 40, 60, 80, 100]);
    expect(niceTicks(0, 0).max).toBe(1);
    expect(niceTicks(NaN, Infinity).ticks.length).toBeGreaterThan(1);
    expect(niceTicks(5, 5).min).toBeLessThan(5);
  });
  it('timeTicks are ascending and bounded', () => {
    const t0 = Date.UTC(2026, 11, 1);
    const ticks = timeTicks(t0, t0 + 7 * 86_400_000, 6);
    expect(ticks.length).toBeGreaterThan(1);
    expect(ticks.length).toBeLessThanOrEqual(8);
    expect([...ticks].sort((a, b) => a - b)).toEqual(ticks);
    expect(timeTicks(NaN, 1, 5)).toEqual([]);
  });
  it('monotone path never overshoots', () => {
    const d = monotonePath([[0, 10], [1, 10], [2, 0], [3, 0]]);
    const ys = [...d.matchAll(/,(-?\d+(?:\.\d+)?)/g)].map((m) => Number(m[1]));
    expect(Math.min(...ys)).toBeGreaterThanOrEqual(0);
    expect(Math.max(...ys)).toBeLessThanOrEqual(10.01);
    expect(monotonePath([])).toBe('');
  });
  it('nearestIndex', () => {
    expect(nearestIndex([], 3)).toBe(-1);
    expect(nearestIndex([1, 5, 9], 6)).toBe(1);
    expect(nearestIndex([1, 5, 9], 100)).toBe(2);
  });
});

describe('groupTopN', () => {
  const data = Array.from({ length: 12 }, (_, i) => ({ id: `c${i}`, label: `C${i}`, value: 100 - i * 5 }));
  it('keeps top N and folds the rest into Other with shares summing to 1', () => {
    const g = groupTopN(data, 8, 'Other');
    expect(g).toHaveLength(9);
    expect(g[8]).toMatchObject({ label: 'Other', id: '__other' });
    expect(g[8]!.value).toBe(data.slice(8).reduce((s, d) => s + d.value, 0));
    expect(g.reduce((s, d) => s + d.share, 0)).toBeCloseTo(1, 6);
    expect(g[0]!.value).toBeGreaterThanOrEqual(g[1]!.value);
  });
  it('does not add Other when everything fits and drops junk values', () => {
    const g = groupTopN([{ id: 'a', label: 'A', value: 3 }, { id: 'b', label: 'B', value: NaN }, { id: 'c', label: 'C', value: -2 }, { id: 'd', label: 'D', value: Infinity }], 8, 'Other');
    expect(g.map((d) => d.id)).toEqual(['a']);
    expect(g[0]!.share).toBe(1);
    expect(groupTopN([], 3, 'Other')).toEqual([]);
  });
});

describe('lttb decimation', () => {
  const pts = Array.from({ length: 2000 }, (_, i) => ({ t: i, v: i === 1000 ? 500 : Math.sin(i / 20) }));
  it('reduces to the threshold, keeps endpoints, peaks and order', () => {
    const out = lttb(pts, 500);
    expect(out).toHaveLength(500);
    expect(out[0]).toBe(pts[0]);
    expect(out[out.length - 1]).toBe(pts[1999]);
    expect(out.some((p) => p.v === 500)).toBe(true);
    for (let i = 1; i < out.length; i++) expect(out[i]!.t).toBeGreaterThan(out[i - 1]!.t);
  });
  it('is the identity for small inputs', () => {
    const small = pts.slice(0, 10);
    expect(lttb(small, 500)).toBe(small);
  });
});

describe('palette tokens', () => {
  const css = readFileSync(resolve(process.cwd(), 'src/components/charts/chart-tokens.css'), 'utf8');
  const tokens = readFileSync(resolve(process.cwd(), 'src/theme/tokens.css'), 'utf8');
  const block = (src: string, sel: string) => {
    const s = src.indexOf('{', src.indexOf(sel));
    const body = src.slice(s, src.indexOf('\n}', s));
    return Object.fromEntries([...body.matchAll(/--([\w-]+):\s*(#[0-9a-fA-F]{6})/g)].map((m) => [m[1]!, m[2]!]));
  };
  const lum = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
  };
  const ratio = (a: string, b: string) => {
    const [x, y] = [lum(a), lum(b)];
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
  };
  const dark = { ...block(css, ":root,\n:root[data-theme='dark']") };
  const light = { ...block(css, ":root[data-theme='light']") };
  const surf = { dark: block(tokens, ":root,\n:root[data-theme='dark']"), light: block(tokens, ":root[data-theme='light']") };
  for (const [name, pal] of [['dark', dark], ['light', light]] as const) {
    it(`${name}: every series colour has >= 3:1 against surface and surface-2 (WCAG 1.4.11)`, () => {
      for (const k of ['chart-1', 'chart-2', 'chart-3', 'chart-4', 'chart-5', 'chart-6', 'chart-7', 'chart-8', 'chart-other', 'chart-axis']) {
        expect(pal[k], k).toBeDefined();
        for (const s of ['c-surface', 'c-surface-2']) expect(ratio(pal[k]!, surf[name][s]!), `${k} on ${s}`).toBeGreaterThanOrEqual(k === 'chart-axis' ? 4.5 : 3);
      }
    });
  }
  it('all eight categorical colours are distinct', () => {
    expect(new Set(Object.entries(dark).filter(([k]) => /^chart-[1-8]$/.test(k)).map(([, v]) => v)).size).toBe(8);
    expect(new Set(Object.entries(light).filter(([k]) => /^chart-[1-8]$/.test(k)).map(([, v]) => v)).size).toBe(8);
  });
});

describe('never throws on hostile data', () => {
  const bad = [{ t: NaN, v: 1 }, { t: 1, v: NaN }, { t: 2, v: Infinity }, { t: 3, v: -Infinity }, { t: 4, v: -5 }];
  it('renders every chart with empty / NaN / Infinity / negative data', () => {
    expect(() =>
      wrap(
        <>
          <AreaChart title="a" series={[]} />
          <AreaChart title="a2" series={[{ id: 'x', label: 'X', points: bad }]} />
          <AreaChart title="a3" series={[{ id: 'x', label: 'X', points: [{ t: 5, v: 1 }] }]} />
          <LineChart title="l" series={[{ id: 'x', label: 'X', points: [] }]} />
          <Donut title="d" data={[]} />
          <Donut title="d2" data={[{ id: 'a', label: 'A', value: NaN }, { id: 'b', label: 'B', value: -1 }]} />
          <Donut title="d3" data={[{ id: 'a', label: 'A', value: 1 }]} />
          <BarList title="b" data={[{ id: 'a', label: 'A', value: Infinity }, { id: 'b', label: 'B', value: NaN }]} />
          <Bars title="bars" categories={[]} series={[]} />
          <Bars title="bars2" categories={[{ id: 'a', label: 'A' }]} series={[{ id: 's', label: 'S', values: [NaN] }, { id: 't', label: 'T', values: [] }]} stacked />
          <Histogram title="h" bins={[{ id: 'a', label: 'A', value: -1, tone: 'good' }]} valueLabel="n" />
          <Heatmap title="hm" values={[]} valueLabel="n" />
          <Heatmap title="hm2" values={[[NaN, Infinity, -3]]} valueLabel="n" />
          <Sparkline values={[]} />
          <Sparkline values={[NaN, Infinity, 1]} />
          <KpiCard label="k" value={null} />
        </>,
      ),
    ).not.toThrow();
    expect(document.body.innerHTML).not.toMatch(/NaN|Infinity/);
  });
  it('renders 2000 points quickly (decimated)', () => {
    const pts = Array.from({ length: 2000 }, (_, i) => ({ t: i * 1000, v: Math.random() * 100 }));
    const t0 = performance.now();
    const { container } = wrap(<AreaChart title="big" series={[{ id: 'a', label: 'A', points: pts }, { id: 'b', label: 'B', points: pts }]} />);
    expect(performance.now() - t0).toBeLessThan(1500);
    expect(container.querySelector('[role=slider]')).toHaveAttribute('aria-valuemax', '500');
  });
});

describe('accessibility', () => {
  const series = [
    { id: 'in', label: 'Download', points: Array.from({ length: 12 }, (_, i) => ({ t: Date.UTC(2026, 11, 3, i), v: i * 100 })) },
    { id: 'out', label: 'Upload', points: Array.from({ length: 12 }, (_, i) => ({ t: Date.UTC(2026, 11, 3, i), v: i * 30 })) },
  ];
  const countries = [{ id: 'DE', label: 'Germany', value: 600 }, { id: 'NL', label: 'Netherlands', value: 300 }, { id: 'US', label: 'United States', value: 100 }];
  const heat = Array.from({ length: 7 }, (_, d) => Array.from({ length: 24 }, (_, h) => d * h));
  const cats = [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }];

  async function violations(el: Element) {
    const res = await axe.run(el as HTMLElement, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } } });
    return res.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`);
  }

  for (const lang of ['en', 'ru']) {
    it(`every chart inside ChartCard has no axe violations (${lang})`, async () => {
      await i18n.changeLanguage(lang);
      const { container } = wrap(
        <main>
          <KpiCard label="Traffic" value="1.2" unit="GB" delta={{ value: '+3%', direction: 'up' }} spark={[1, 2, 3]} hint="what is this" />
          <ChartCard title="Traffic" description="d" table={seriesTable('Traffic', 'Time', series)}>
            <AreaChart title="Traffic" series={series} />
          </ChartCard>
          <ChartCard title="Countries" table={donutTable('Countries', countries, 8, 'Other', { label: 'Country', value: 'Bytes', share: 'Share' })}>
            <Donut title="Countries" data={countries} onSelect={() => {}} />
          </ChartCard>
          <ChartCard title="Top" table={rankedTable('Top', countries, { label: 'IP', value: 'Bytes', share: 'Share' })}>
            <BarList title="Top" data={countries} onSelect={() => {}} />
          </ChartCard>
          <ChartCard title="Bars" table={barsTable('Bars', 'Day', cats, [{ id: 's', label: 'S', values: [1, 2] }])}>
            <Bars title="Bars" categories={cats} series={[{ id: 's', label: 'S', values: [1, 2] }]} />
          </ChartCard>
          <ChartCard title="Latency">
            <Histogram title="Latency" valueLabel="n" bins={[{ id: 'g', label: '0–350', value: 5, tone: 'good' }, { id: 'f', label: '351–800', value: 2, tone: 'fair' }, { id: 'p', label: '>800', value: 1, tone: 'poor' }]} />
          </ChartCard>
          <ChartCard title="Heat" table={heatmapTable('Heat', 'Day', heat)}>
            <Heatmap title="Heat" values={heat} valueLabel="Connections" />
          </ChartCard>
          <ChartCard title="Empty" empty><div /></ChartCard>
          <ChartCard title="Err" error="boom" onRetry={() => {}}><div /></ChartCard>
          <ChartCard title="Loading" loading><div /></ChartCard>
        </main>,
      );
      expect(await violations(container)).toEqual([]);
    });
  }

  it('"View as table" swaps the chart for an accessible table built from the same data', async () => {
    const user = userEvent.setup();
    wrap(
      <ChartCard title="Countries" table={donutTable('Countries', countries, 8, 'Other', { label: 'Country', value: 'Bytes', share: 'Share' })}>
        <Donut title="Countries" data={countries} />
      </ChartCard>,
    );
    expect(screen.queryByRole('table')).toBeNull();
    const toggle = screen.getByRole('button', { name: 'View as table' });
    expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await user.click(toggle);
    const table = screen.getByRole('table', { name: 'Countries' });
    expect(within(table).getAllByRole('columnheader').map((h) => h.textContent)).toEqual(['Country', 'Bytes', 'Share']);
    const rows = within(table).getAllByRole('row');
    expect(rows).toHaveLength(4);
    expect(within(rows[1]!).getByRole('rowheader')).toHaveTextContent('Germany');
    expect(within(rows[1]!).getByText('60%')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'View as chart' }));
    expect(screen.queryByRole('table')).toBeNull();
  });

  it('charts expose role=img with a summary and no table toggle in empty/error/loading states', () => {
    wrap(
      <>
        <Donut title="Countries" data={countries} />
        <ChartCard title="E" empty table={{ caption: 'c', columns: ['a'], rows: [] }}><div /></ChartCard>
      </>,
    );
    expect(screen.getByRole('img', { name: /Countries: 3 segments.*Germany.*60%/ })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'View as table' })).toBeNull();
    expect(screen.getByText('No data yet')).toBeInTheDocument();
  });

  it('heatmap table has 7 weekday rows x 24 hour columns', () => {
    const t = heatmapTable('Heat', 'Day', heat, undefined, 'en');
    expect(t.rows).toHaveLength(7);
    expect(t.columns).toHaveLength(25);
    expect(t.rows[0]![0]).toMatch(/Mon/);
  });

  it('time-series keyboard navigation announces points and moves with arrow keys', async () => {
    const user = userEvent.setup();
    wrap(<AreaChart title="Traffic" series={series} format={(n) => `${n} B`} />);
    const slider = screen.getByRole('slider', { name: 'Traffic' });
    await user.tab();
    expect(slider).toHaveFocus();
    expect(slider).toHaveAttribute('aria-valuenow', '12');
    expect(slider.getAttribute('aria-valuetext')).toMatch(/Point 12 of 12.*Download 1100 B.*Upload 330 B/);
    await user.keyboard('{ArrowLeft}');
    expect(slider).toHaveAttribute('aria-valuenow', '11');
    await user.keyboard('{Home}');
    expect(slider).toHaveAttribute('aria-valuenow', '1');
    await user.keyboard('{ArrowLeft}');
    expect(slider).toHaveAttribute('aria-valuenow', '1');
    await user.keyboard('{End}');
    expect(slider).toHaveAttribute('aria-valuenow', '12');
  });

  it('heatmap keyboard navigation moves by cell and by weekday', async () => {
    const user = userEvent.setup();
    wrap(<Heatmap title="Heat" values={heat} valueLabel="Connections" />);
    const slider = screen.getByRole('slider', { name: 'Heat' });
    await user.tab();
    expect(slider).toHaveAttribute('aria-valuenow', '1');
    await user.keyboard('{ArrowRight}{ArrowDown}');
    expect(slider).toHaveAttribute('aria-valuenow', '26');
    expect(slider.getAttribute('aria-valuetext')).toMatch(/Tue 01:00: 1/);
  });

  it('BarList rows are buttons that report the clicked datum', async () => {
    const user = userEvent.setup();
    const picked: string[] = [];
    wrap(<BarList title="Top" data={countries} onSelect={(d) => picked.push(d.id)} monoLabels />);
    await user.click(screen.getByRole('button', { name: /Netherlands/ }));
    expect(picked).toEqual(['NL']);
    expect(screen.getAllByRole('listitem')).toHaveLength(3);
  });

  it('KpiCard shows an en dash instead of a fake number when there is no data', () => {
    wrap(<KpiCard label="Countries" value={null} unit="x" />);
    expect(screen.getByText('–')).toBeInTheDocument();
    expect(screen.queryByText('x')).toBeNull();
  });
});
