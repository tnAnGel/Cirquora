import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import axe from 'axe-core';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { GlobalConfirm } from '@/components/shell/GlobalConfirm';
import { useConfirmStore } from '@/store/confirmStore';
import { useSettingsStore } from '@/store/settingsStore';
import { useSystemStore } from '@/store/systemStore';
import { DEFAULT_SETTINGS } from '@/lib/settings';
import { defaultSystemSettings, disconnectedStatus } from '@/api/system';
import type { LaneStatus, SystemStatus } from '@/api/system';
import { useSystemDraft, isSystemDirty } from '@/screens/Settings/systemDraft';
import { filterLanes, laneCounts, medianLatency, summarize } from '@/screens/System/lanes';

vi.mock('@/api/client', () => ({
  api: {
    systemStatus: vi.fn(),
    systemSettingsGet: vi.fn(),
    systemSettingsSet: vi.fn(),
    systemRefreshLanes: vi.fn(),
    systemRestore: vi.fn(),
    listCountries: vi.fn(),
    getSettings: vi.fn(),
    setSettings: vi.fn(),
    engineStatus: vi.fn(),
    getShellPrefs: vi.fn(),
    setShellPrefs: vi.fn(),
    shellInfo: vi.fn(),
  },
}));
import { api } from '@/api/client';
import { SystemScreen } from '@/screens/System/SystemScreen';
import { SettingsScreen } from '@/screens/Settings/SettingsScreen';

const m = vi.mocked(api);

function lane(id: number, over: Partial<LaneStatus> = {}): LaneStatus {
  return {
    id,
    state: 'healthy',
    exit: { ip: `10.0.0.${id}`, country: 'DE' },
    latency_ms: 100 * id,
    active_flows: id,
    bytes_in: 1000,
    bytes_out: 500,
    last_error: null,
    ip_changed_at: null,
    last_ok: 1,
    duplicate_exit: false,
    ...over,
  };
}
const lanes: LaneStatus[] = [
  lane(1),
  lane(2, { exit: { ip: '10.0.0.1', country: 'DE' }, duplicate_exit: true }),
  lane(3, { state: 'failed', exit: null, latency_ms: null, last_error: 'circuit build failed' }),
  lane(4, { state: 'bootstrapping', exit: null, latency_ms: null }),
  lane(5, { exit: { ip: '10.0.0.5', country: 'NL' } }),
];
function connected(over: Partial<SystemStatus> = {}): SystemStatus {
  return {
    ...disconnectedStatus(defaultSystemSettings()),
    mode: 'whole_system',
    state: { state: 'degraded', lanes_up: 3, lanes_total: 5 },
    protection: { state: 'armed' },
    lanes_total: 5,
    lanes_alive: 3,
    lanes,
    exit_countries: ['DE', 'NL'],
    median_latency_ms: 200,
    blocked_udp_packets: 7,
    ...over,
  };
}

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

beforeEach(async () => {
  await i18n.changeLanguage('en');
  vi.clearAllMocks();
  useSystemStore.getState().reset();
  useSystemDraft.getState().set(null);
  useSettingsStore.getState().set(null);
  useConfirmStore.setState({ req: null });
  for (const [k, v] of [['clientHeight', 600], ['clientWidth', 1400], ['offsetHeight', 600], ['offsetWidth', 1400]] as const) {
    Object.defineProperty(HTMLElement.prototype, k, { configurable: true, get: () => v });
  }
  m.systemStatus.mockResolvedValue(connected());
  m.systemSettingsGet.mockResolvedValue(defaultSystemSettings());
  m.systemSettingsSet.mockImplementation(async (s) => s);
  m.systemRefreshLanes.mockResolvedValue(connected());
  m.systemRestore.mockResolvedValue(disconnectedStatus(defaultSystemSettings()));
  m.listCountries.mockResolvedValue([{ code: 'NL', name: 'Netherlands', available: true }]);
  m.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, limits: { ...DEFAULT_SETTINGS.limits } });
  m.setSettings.mockImplementation(async (s) => s);
  m.engineStatus.mockResolvedValue({ state: 'ready' });
  m.getShellPrefs.mockResolvedValue({ close_to_tray: false });
  m.shellInfo.mockResolvedValue({ backend: 'embedded', version: 't', note: null, tray_available: true });
});
afterEach(() => {
  for (const k of ['clientHeight', 'clientWidth', 'offsetHeight', 'offsetWidth']) delete (HTMLElement.prototype as unknown as Record<string, unknown>)[k];
});

describe('lanes logic', () => {
  it('buckets, filters and searches lanes', () => {
    expect(laneCounts(lanes)).toEqual({ all: 5, alive: 3, starting: 1, failed: 1, stopped: 0 });
    expect(filterLanes(lanes, 'failed', '').map((l) => l.id)).toEqual([3]);
    expect(filterLanes(lanes, 'all', 'nl').map((l) => l.id)).toEqual([5]);
    expect(filterLanes(lanes, 'all', '10.0.0.1').map((l) => l.id)).toEqual([1, 2]);
  });
  it('median ignores lanes without a measured latency or not serving', () => {
    expect(medianLatency(lanes)).toBe(200);
    expect(medianLatency([lane(1, { latency_ms: 100 }), lane(2, { latency_ms: 300 })])).toBe(200);
    expect(medianLatency([])).toBeNull();
  });
  it('summary prefers the measured values from the core', () => {
    const s = summarize(connected({ median_latency_ms: 123, exit_countries: ['NL', 'DE'] }));
    expect(s).toMatchObject({ alive: 3, total: 5, medianMs: 123, udpBlocked: 7, countries: ['DE', 'NL'] });
  });
});

describe('Lanes screen', () => {
  it('renders the summary, the protection state and one row per lane with the duplicate mark', async () => {
    wrap(<SystemScreen />);
    const grid = await screen.findByRole('grid', { name: 'Tor lanes' });
    await waitFor(() => expect(within(grid).getAllByRole('row').length).toBe(6)); // header + 5
    expect(screen.getByTestId('protection-state')).toHaveTextContent('Armed');
    expect(screen.getByTestId('udp-blocked')).toHaveTextContent('7');
    expect(screen.getByTestId('system-state')).toHaveTextContent('Partly connected: 3 of 5 lanes up');
    expect(within(grid).getAllByText('Duplicate')).toHaveLength(1);
    expect(within(grid).getByText('circuit build failed')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: /Failed/ })).toBeInTheDocument();
  });

  it('filters by state and offers a way back when nothing matches', async () => {
    const user = userEvent.setup();
    wrap(<SystemScreen />);
    const grid = await screen.findByRole('grid', { name: 'Tor lanes' });
    await user.click(screen.getByRole('radio', { name: /Failed/ }));
    await waitFor(() => expect(within(grid).getAllByRole('row').length).toBe(2));
    await user.type(screen.getByRole('searchbox', { name: 'Search lane, IP or country' }), 'zzz');
    expect(await screen.findByText('No lanes match')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect((await screen.findAllByRole('row')).length).toBe(6);
  });

  it('"New IP" asks for exactly that lane', async () => {
    const user = userEvent.setup();
    wrap(<SystemScreen />);
    await user.click(await screen.findByRole('button', { name: 'New IP for lane 5' }));
    await waitFor(() => expect(m.systemRefreshLanes).toHaveBeenCalledWith([5]));
  });

  it('Refresh all confirms while flows are active, then refreshes every lane', async () => {
    const user = userEvent.setup();
    m.systemStatus.mockResolvedValue(connected({ active_flows: 4 }));
    wrap(<SystemScreen />);
    await screen.findByRole('grid', { name: 'Tor lanes' });
    await user.click(screen.getByRole('button', { name: 'Refresh all' }));
    expect(await screen.findByText('Replace every lane identity?')).toBeInTheDocument();
    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Refresh all' }));
    await waitFor(() => expect(m.systemRefreshLanes).toHaveBeenCalledWith(undefined));
  });

  it('opens the inspector with the full error text and closes it on Escape', async () => {
    const user = userEvent.setup();
    wrap(<SystemScreen />);
    const grid = await screen.findByRole('grid', { name: 'Tor lanes' });
    await user.click(within(grid).getByText('circuit build failed'));
    const panel = await screen.findByRole('complementary');
    expect(within(panel).getByText('Lane 3')).toBeInTheDocument();
    grid.focus();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('complementary')).not.toBeInTheDocument());
  });

  it('is honest when disconnected: no lanes, refresh disabled, protection off', async () => {
    m.systemStatus.mockResolvedValue(disconnectedStatus(defaultSystemSettings()));
    wrap(<SystemScreen />);
    expect(await screen.findByText(/Lanes belong to whole-system mode/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Refresh all' })).toBeDisabled();
    expect(screen.getByTestId('protection-state')).toHaveTextContent('Off');
    expect(screen.queryByRole('grid')).not.toBeInTheDocument();
  });

  it('shows the block banner with Restore network when protection is blocking', async () => {
    const user = userEvent.setup();
    m.systemStatus.mockResolvedValue(connected({ state: { state: 'blocked' }, protection: { state: 'blocking', since_ms: 1 }, lanes_alive: 0 }));
    wrap(<SystemScreen />);
    expect(await screen.findByText('The network is blocked while Tor is unavailable')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Restore network' }));
    await waitFor(() => expect(m.systemRestore).toHaveBeenCalled());
  });

  it('warns when protection is off while connected', async () => {
    m.systemStatus.mockResolvedValue(connected({ ip_protection_enabled: false, protection: { state: 'off' } }));
    wrap(<SystemScreen />);
    expect(await screen.findByText('IP protection is off')).toBeInTheDocument();
    expect(screen.getByTestId('protection-state')).toHaveTextContent('Off, not protecting');
  });

  it('says so when the status cannot be loaded', async () => {
    m.systemStatus.mockRejectedValue({ code: 'ipc', message: 'daemon unreachable' });
    wrap(<SystemScreen />);
    expect(await screen.findByText('Could not load the system status')).toBeInTheDocument();
    expect(screen.getByText('daemon unreachable')).toBeInTheDocument();
  });
});

async function openSystemSettings() {
  const user = userEvent.setup();
  wrap(<SettingsScreen />);
  await user.click(await screen.findByRole('tab', { name: 'Whole-system mode' }));
  await screen.findByText('Number of lanes');
  return user;
}

describe('Settings: whole-system mode', () => {
  it('has the contract defaults: 12 lanes, protection ON, sticky, UDP blocked, IPv6 blocked', async () => {
    await openSystemSettings();
    expect((screen.getByLabelText('Lanes (number)') as HTMLInputElement).value).toBe('12');
    expect(screen.getByRole('radio', { name: /On \(recommended\)/ })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('radio', { name: 'Sticky' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('radio', { name: 'Block' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('switch', { name: 'Local network exemption' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByText('Blocked')).toBeInTheDocument();
    expect(screen.getByText('All changes saved')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    expect(screen.getByText('What is and is not protected')).toBeInTheDocument();
  });

  it('validates lanes 8..22 live and blocks saving outside the range', async () => {
    const user = await openSystemSettings();
    const input = screen.getByLabelText('Lanes (number)');
    const save = screen.getByRole('button', { name: 'Save changes' });
    for (const bad of ['7', '23', '30', '0']) {
      await user.clear(input);
      await user.type(input, bad);
      expect(screen.getByText('Lanes must be a whole number from 8 to 22.')).toBeInTheDocument();
      expect(save).toBeDisabled();
      expect(screen.getByText('Fix the highlighted fields to save.')).toBeInTheDocument();
    }
    await user.clear(input);
    expect(save).toBeDisabled(); // empty is not a number
    for (const ok of ['8', '22']) {
      await user.clear(input);
      await user.type(input, ok);
      expect(screen.queryByText('Lanes must be a whole number from 8 to 22.')).not.toBeInTheDocument();
      expect(save).toBeEnabled();
    }
  });

  it('saves a valid change and sends the whole SystemSettings object', async () => {
    const user = await openSystemSettings();
    await user.click(screen.getByRole('radio', { name: 'Round robin' }));
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(m.systemSettingsSet).toHaveBeenCalledTimes(1));
    expect(m.systemSettingsSet.mock.calls[0]![0]).toMatchObject({ lanes: 12, ip_protection: true, dispatch: 'round_robin', udp: 'block', ipv6: 'block' });
    expect(m.setSettings).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.getByText('All changes saved')).toBeInTheDocument());
  });

  it('turning protection off needs confirmation and can be cancelled', async () => {
    const user = await openSystemSettings();
    await user.click(screen.getByRole('radio', { name: 'Off' }));
    expect(await screen.findByText('Turn off IP protection?')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.getByRole('radio', { name: /On \(recommended\)/ })).toHaveAttribute('aria-checked', 'true');
    await user.click(screen.getByRole('radio', { name: 'Off' }));
    await user.click(await screen.findByRole('button', { name: 'Turn off protection' }));
    await waitFor(() => expect(screen.getByRole('radio', { name: 'Off' })).toHaveAttribute('aria-checked', 'true'));
    expect(screen.getByText(/your traffic goes out directly/)).toBeInTheDocument();
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
  });

  it('automatic rotation is off by default and enforces the 60 s floor', async () => {
    const user = await openSystemSettings();
    expect(screen.getByRole('switch', { name: 'Automatic lane rotation' })).toHaveAttribute('aria-checked', 'false');
    await user.click(screen.getByRole('switch', { name: 'Automatic lane rotation' }));
    const secs = screen.getByLabelText('Rotation interval in seconds');
    expect((secs as HTMLInputElement).value).toBe('300');
    await user.clear(secs);
    await user.type(secs, '59');
    expect(screen.getByText('Rotation must be at least 60 seconds.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    await user.clear(secs);
    await user.type(secs, '60');
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeEnabled();
  });

  it('Discard restores the saved values', async () => {
    const user = await openSystemSettings();
    await user.click(screen.getByRole('switch', { name: 'Connect automatically' }));
    expect(screen.getByRole('button', { name: 'Discard changes' })).toBeEnabled();
    await user.click(screen.getByRole('button', { name: 'Discard changes' }));
    expect(screen.getByRole('switch', { name: 'Connect automatically' })).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
  });

  it('Restore network asks first, then calls the helper', async () => {
    const user = await openSystemSettings();
    await user.click(screen.getByRole('button', { name: 'Restore network' }));
    expect(await screen.findByText('Restore the normal network?')).toBeInTheDocument();
    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Restore network' }));
    await waitFor(() => expect(m.systemRestore).toHaveBeenCalled());
  });

  it('exit countries: adds from the known list and removes again', async () => {
    const user = await openSystemSettings();
    await user.click(screen.getByRole('combobox', { name: 'Exit countries' }));
    await user.click(await screen.findByRole('option', { name: /Netherlands/ }));
    expect(screen.getByRole('button', { name: 'Remove NL' })).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Remove NL' }));
    expect(screen.getByText('Any country')).toBeInTheDocument();
  });
});

describe('isSystemDirty', () => {
  it('compares by value, ignoring country order; NaN lanes are dirty', () => {
    const a = { ...defaultSystemSettings(), exit_countries: ['NL', 'DE'] };
    expect(isSystemDirty(a, { ...a, exit_countries: ['DE', 'NL'] })).toBe(false);
    expect(isSystemDirty({ ...a, lanes: 13 }, a)).toBe(true);
    expect(isSystemDirty({ ...a, lanes: NaN }, a)).toBe(true);
    expect(isSystemDirty(null, a)).toBe(false);
  });
  it('the contract default has protection on and 12 lanes', () => {
    expect(defaultSystemSettings()).toMatchObject({ ip_protection: true, lanes: 12, udp: 'block', ipv6: 'block' });
  });
});

describe('accessibility (axe, no layout)', () => {
  const run = async (el: Element) => {
    const res = await axe.run(el as HTMLElement, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } } });
    return res.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(' | ')}`);
  };
  for (const lang of ['en', 'ru'] as const) {
    it(`lanes screen with an open inspector has no violations (${lang})`, async () => {
      await i18n.changeLanguage(lang);
      const user = userEvent.setup();
      const { container } = wrap(<SystemScreen />);
      const grid = await screen.findByRole('grid');
      await user.click(within(grid).getByText('circuit build failed'));
      await screen.findByRole('complementary');
      expect(await run(container)).toEqual([]);
    });
    it(`whole-system settings have no violations (${lang})`, async () => {
      await i18n.changeLanguage(lang);
      const user = userEvent.setup();
      const { container } = wrap(<SettingsScreen />);
      await user.click(await screen.findByRole('tab', { name: lang === 'en' ? 'Whole-system mode' : /Вся система/ }));
      await screen.findByRole('slider');
      expect(await run(container)).toEqual([]);
    });
  }
});
