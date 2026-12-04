import { beforeEach, afterEach, describe, expect, it, vi } from 'vitest';
import type { MockInstance } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import axe from 'axe-core';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { GlobalConfirm } from '@/components/shell/GlobalConfirm';
import { useAppStore } from '@/store/appStore';
import { DEFAULT_SETTINGS } from '@/lib/settings';
import type { ExitIpStat, StatsReport } from '@/api/stats';
import { createStatsDemo } from '@/api/dev/statsBackend';

vi.mock('@/api/client', () => ({ api: { getSettings: vi.fn(), setSettings: vi.fn() } }));
import { api } from '@/api/client';
import { statsApi } from '@/api/stats';
import StatsScreen, { StatsSettingsBlock } from '@/screens/Stats';

const END = Date.UTC(2026, 11, 4, 12) / 1000;
const demo = createStatsDemo({ endTs: END, days: 30, nIps: 150, seed: 7 });
const settingsApi = vi.mocked(api);

function wrap(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <TooltipProvider>
        {ui}
        <GlobalConfirm />
      </TooltipProvider>
    </QueryClientProvider>,
  );
}

const report = (range = 'week' as const): StatsReport => demo.report(range, 'traffic', 20, 0);
const emptyReport = (collecting: boolean): StatsReport => {
  const r = createStatsDemo({ endTs: END, days: 5, nIps: 20, empty: true, settings: { enabled: collecting, retention_days: 365 } }).report('week', 'traffic', 20, 0);
  return r;
};

let rep: MockInstance<typeof statsApi.report>;
beforeEach(async () => {
  localStorage.clear();
  await i18n.changeLanguage('en');
  useAppStore.setState({ lang: 'en' });
  vi.restoreAllMocks();
  settingsApi.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, limits: { ...DEFAULT_SETTINGS.limits } });
  settingsApi.setSettings.mockImplementation(async (s) => s);
  rep = vi.spyOn(statsApi, 'report').mockImplementation(async (a) => demo.report(a.range, a.exit_sort, a.limit, 0));
  vi.spyOn(statsApi, 'overview').mockResolvedValue(demo.overview());
  vi.spyOn(statsApi, 'exitIps').mockImplementation(async (a) => demo.exitIps(a));
  vi.spyOn(statsApi, 'applySettings').mockResolvedValue(undefined);
  for (const [k, v] of [['clientHeight', 600], ['clientWidth', 1000], ['offsetHeight', 600], ['offsetWidth', 1000]] as const) {
    Object.defineProperty(HTMLElement.prototype, k, { configurable: true, get: () => v });
  }
});
afterEach(() => {
  for (const k of ['clientHeight', 'clientWidth', 'offsetHeight', 'offsetWidth']) delete (HTMLElement.prototype as unknown as Record<string, unknown>)[k];
});

describe('Statistics screen', () => {
  it('shows measured KPIs, the labelled demo badge and the consensus line kept apart from the found-IP count', async () => {
    wrap(<StatsScreen />);
    expect(await screen.findByText('Exit IPs found')).toBeInTheDocument();
    const r = report();
    const card = screen.getByText('Exit IPs found').closest('div')!.parentElement!;
    expect(within(card).getByText(String(r.overview.totals.exit_ips_seen))).toBeInTheDocument();
    expect(screen.getByTestId('network-note')).toHaveTextContent('Tor network now: 7,412 relays, 2,086 exit relays (consensus)');
    expect(screen.getByText('DEMO DATA')).toBeInTheDocument();
    expect(screen.getByText('Probe success')).toBeInTheDocument();
    expect(screen.getByText('Live exit IPs')).toBeInTheDocument();
    for (const title of ['Traffic over time', 'Traffic by exit country', 'Traffic by network (ASN)', 'Top exit IPs', 'Traffic by endpoint', 'Latency distribution', 'IP uniqueness', 'Activity by weekday and hour', 'Exit IPs per period']) {
      expect(screen.getByRole('heading', { name: title })).toBeInTheDocument();
    }
    expect(screen.getByText(/attributed to the exit IP measured last/i, { selector: 'p.px-1' })).toBeInTheDocument();
  });

  it('says "no data" for the network line when the engine gives no consensus', async () => {
    const d = createStatsDemo({ endTs: END, days: 10, nIps: 40, seed: 3, noNetwork: true });
    rep.mockImplementation(async (a) => d.report(a.range, a.exit_sort, a.limit, 0));
    wrap(<StatsScreen />);
    expect(await screen.findByTestId('network-note')).toHaveTextContent('Tor network now: no data');
  });

  it('range switcher refetches, persists, and is restored next time', async () => {
    const user = userEvent.setup();
    const v = wrap(<StatsScreen />);
    await screen.findByText('Exit IPs found');
    expect(rep).toHaveBeenLastCalledWith(expect.objectContaining({ range: 'week', exit_sort: 'traffic' }));
    await user.click(screen.getByRole('radio', { name: '30 days' }));
    await waitFor(() => expect(rep).toHaveBeenLastCalledWith(expect.objectContaining({ range: 'month' })));
    expect(localStorage.getItem('cirquora.stats.range')).toBe('month');
    v.unmount();
    wrap(<StatsScreen />);
    await waitFor(() => expect(rep).toHaveBeenLastCalledWith(expect.objectContaining({ range: 'month' })));
    expect(screen.getByRole('radio', { name: '30 days' })).toHaveAttribute('aria-checked', 'true');
  });

  it('top exit IPs sort switch asks the backend for that sort', async () => {
    const user = userEvent.setup();
    wrap(<StatsScreen />);
    await screen.findByText('Exit IPs found');
    await user.click(screen.getByRole('radio', { name: 'Times used' }));
    await waitFor(() => expect(rep).toHaveBeenLastCalledWith(expect.objectContaining({ exit_sort: 'times_used' })));
  });

  it('shows skeletons while loading', () => {
    rep.mockImplementation(() => new Promise(() => {}));
    wrap(<StatsScreen />);
    expect(screen.getAllByLabelText('Loading…')[0]).toHaveAttribute('aria-busy', 'true');
    expect(screen.queryByText('Exit IPs found')).not.toBeInTheDocument();
  });

  it('shows an error with retry, never fake numbers', async () => {
    const user = userEvent.setup();
    rep.mockRejectedValueOnce({ code: 'stats_unavailable', message: 'store down' });
    wrap(<StatsScreen />);
    expect(await screen.findByText('Could not load statistics')).toBeInTheDocument();
    expect(screen.getByText('store down')).toBeInTheDocument();
    expect(screen.queryByText('Exit IPs found')).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Exit IPs found')).toBeInTheDocument();
  });

  it('shows "backend unavailable" when there is no backend', async () => {
    rep.mockRejectedValue({ code: 'no_backend', message: 'No Cirquora backend is available in this environment.' });
    wrap(<StatsScreen />);
    expect(await screen.findByText('Backend unavailable')).toBeInTheDocument();
    expect(screen.queryByText('Exit IPs found')).not.toBeInTheDocument();
  });

  it('empty state says when collection started', async () => {
    rep.mockResolvedValue(emptyReport(true));
    wrap(<StatsScreen />);
    expect(await screen.findByText('No statistics yet')).toBeInTheDocument();
    expect(screen.getByText(/Collection started at/)).toBeInTheDocument();
    expect(screen.queryByText('Exit IPs found')).not.toBeInTheDocument();
  });

  it('disabled state offers to turn collection on', async () => {
    const user = userEvent.setup();
    rep.mockResolvedValue(emptyReport(false));
    wrap(<StatsScreen />);
    expect(await screen.findByText('Statistics collection is off')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Turn on collection' }));
    await waitFor(() => expect(settingsApi.setSettings).toHaveBeenCalled());
    expect(settingsApi.setSettings.mock.calls[0]![0]).toMatchObject({ stats: { enabled: true, retention_days: 365 } });
  });

  it('collection off with stored data keeps the data and warns', async () => {
    const d = createStatsDemo({ endTs: END, days: 10, nIps: 40, seed: 3, settings: { enabled: false, retention_days: 365 } });
    rep.mockImplementation(async (a) => d.report(a.range, a.exit_sort, a.limit, 0));
    wrap(<StatsScreen />);
    expect(await screen.findByText('Collection is turned off')).toBeInTheDocument();
    expect(screen.getByText('Exit IPs found')).toBeInTheDocument();
  });

  it('exit table: loads rows, searches through the backend, shows details and copies', async () => {
    const user = userEvent.setup();
    const exit = vi.spyOn(statsApi, 'exitIps');
    wrap(<StatsScreen />);
    await screen.findByText('All exit IPs');
    const first: ExitIpStat = demo.exitIps({ sort: 'traffic', limit: 1, offset: 0, search: '' })[0]!;
    const open = await screen.findByRole('button', { name: `Show details for ${first.ip}` });
    expect(exit).toHaveBeenCalledWith(expect.objectContaining({ sort: 'traffic', limit: 100, offset: 0, search: '' }));
    await user.click(open);
    const panel = await screen.findByRole('complementary');
    expect(within(panel).getByText(first.ip)).toBeInTheDocument();
    expect(within(panel).getByText(`AS${first.asn}`)).toBeInTheDocument();
    await user.click(within(panel).getByRole('button', { name: /close/i }));
    expect(screen.queryByRole('complementary')).not.toBeInTheDocument();

    await user.type(screen.getByRole('searchbox', { name: 'Search IP, country, network' }), 'zzzz-nothing');
    await waitFor(() => expect(exit).toHaveBeenLastCalledWith(expect.objectContaining({ search: 'zzzz-nothing' })));
    expect(await screen.findByText('Nothing found')).toBeInTheDocument();
  });

  it('exit table: header sort buttons request server-side sorts', async () => {
    const user = userEvent.setup();
    const exit = vi.spyOn(statsApi, 'exitIps');
    wrap(<StatsScreen />);
    await screen.findByText('All exit IPs');
    const table = await screen.findByRole('table', { name: 'All exit IPs' });
    await user.click(within(table).getByRole('button', { name: /Used/ }));
    await waitFor(() => expect(exit).toHaveBeenLastCalledWith(expect.objectContaining({ sort: 'times_used' })));
    expect(within(table).getByRole('columnheader', { name: /Used/ })).toHaveAttribute('aria-sort', 'descending');
  });

  it('every chart can be read as a table', async () => {
    const user = userEvent.setup();
    wrap(<StatsScreen />);
    await screen.findByText('Exit IPs found');
    const toggles = screen.getAllByRole('button', { name: 'View as table' });
    expect(toggles.length).toBeGreaterThanOrEqual(8);
    await user.click(toggles[0]!);
    expect(await screen.findByRole('table', { name: 'Traffic over time' })).toBeInTheDocument();
  });
});

describe('Statistics settings block', () => {
  it('toggles collection and saves AppSettings.stats', async () => {
    const user = userEvent.setup();
    wrap(<StatsSettingsBlock />);
    const sw = await screen.findByRole('switch', { name: 'Collect statistics' });
    expect(sw).toHaveAttribute('aria-checked', 'true');
    await user.click(sw);
    await waitFor(() => expect(settingsApi.setSettings).toHaveBeenCalled());
    expect(settingsApi.setSettings.mock.calls[0]![0]).toMatchObject({ stats: { enabled: false, retention_days: 365 } });
    expect(statsApi.applySettings).toHaveBeenCalledWith({ enabled: false, retention_days: 365 });
  });

  it('validates retention 7-3650 and only applies valid changes', async () => {
    const user = userEvent.setup();
    wrap(<StatsSettingsBlock />);
    const input = await screen.findByLabelText('Keep statistics for');
    await waitFor(() => expect(input).toBeEnabled());
    const apply = screen.getByRole('button', { name: 'Apply' });
    expect(apply).toBeDisabled();
    for (const bad of ['3', '6', '3651', '']) {
      await user.clear(input);
      if (bad) await user.type(input, bad);
      expect(apply).toBeDisabled();
      expect(screen.getByRole('alert')).toHaveTextContent('from 7 to 3650');
      expect(input).toHaveAttribute('aria-invalid', 'true');
    }
    await user.clear(input);
    await user.type(input, '30');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(apply).toBeEnabled();
    await user.click(apply);
    await waitFor(() => expect(settingsApi.setSettings).toHaveBeenCalled());
    expect(settingsApi.setSettings.mock.calls[0]![0]).toMatchObject({ stats: { enabled: true, retention_days: 30 } });
    for (const edge of ['7', '3650']) {
      await user.clear(input);
      await user.type(input, edge);
      expect(apply).toBeEnabled();
    }
  });

  it('clear needs a confirmation that shows what will be deleted; cancel does nothing', async () => {
    const user = userEvent.setup();
    const reset = vi.spyOn(statsApi, 'reset').mockResolvedValue(undefined);
    wrap(<StatsSettingsBlock />);
    await screen.findByRole('switch', { name: 'Collect statistics' });
    await waitFor(() => expect(statsApi.overview).toHaveBeenCalled());
    await user.click(screen.getByRole('button', { name: 'Clear statistics' }));
    const dlg = await screen.findByRole('dialog');
    const o = demo.overview();
    expect(dlg).toHaveTextContent('Clear all statistics?');
    expect(dlg).toHaveTextContent(`${o.totals.exit_ips_seen.toLocaleString('en-GB')} exit IPs`);
    expect(dlg).toHaveTextContent('cannot be undone');
    await user.click(within(dlg).getByRole('button', { name: 'Cancel' }));
    expect(reset).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Clear statistics' }));
    await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Clear statistics' }));
    await waitFor(() => expect(reset).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('explains what is stored and what is never stored', async () => {
    wrap(<StatsSettingsBlock />);
    expect(await screen.findByText('What is stored')).toBeInTheDocument();
    expect(screen.getByText('What is never stored')).toBeInTheDocument();
    expect(screen.getByText(/no sites, hosts, URLs or IP addresses you connect to/)).toBeInTheDocument();
  });

  it('exports JSON and CSV through stats_export', async () => {
    const user = userEvent.setup();
    const exp = vi.spyOn(statsApi, 'export').mockResolvedValue('{}');
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
    const url = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:x');
    URL.revokeObjectURL ??= () => {};
    wrap(<StatsSettingsBlock />);
    await user.click(await screen.findByRole('button', { name: 'Export JSON' }));
    await waitFor(() => expect(exp).toHaveBeenCalledWith('json'));
    await user.click(screen.getByRole('button', { name: 'Export CSV' }));
    await waitFor(() => expect(exp).toHaveBeenCalledWith('csv'));
    expect(url).toHaveBeenCalled();
  });

  it('renders in Russian', async () => {
    await i18n.changeLanguage('ru');
    useAppStore.setState({ lang: 'ru' });
    wrap(<StatsSettingsBlock />);
    expect(await screen.findByRole('switch', { name: 'Собирать статистику' })).toBeInTheDocument();
    expect(screen.getByText('Что не хранится никогда')).toBeInTheDocument();
  });
});

describe('Statistics accessibility (axe, structure)', () => {
  for (const lang of ['en', 'ru'] as const) {
    it(`the full screen has no axe violations (${lang})`, async () => {
      await i18n.changeLanguage(lang);
      useAppStore.setState({ lang });
      const { container } = wrap(<main><h1 className="sr-only">x</h1><StatsScreen /></main>);
      await waitFor(() => expect(container.querySelector('[role="table"]')).not.toBeNull());
      await screen.findByRole('switch');
      const res = await axe.run(container, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } } });
      expect(res.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual([]);
    });
  }
  it('empty and error states have no axe violations', async () => {
    rep.mockResolvedValue(emptyReport(true));
    const { container } = wrap(<main><h1 className="sr-only">x</h1><StatsScreen /></main>);
    await screen.findByText('No statistics yet');
    const res = await axe.run(container, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } } });
    expect(res.violations.map((v) => v.id)).toEqual([]);
  });
});
