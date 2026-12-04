import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { GlobalConfirm } from '@/components/shell/GlobalConfirm';
import { useProxyStore } from '@/store/proxyStore';
import { useSettingsStore } from '@/store/settingsStore';
import { useActivityStore } from '@/store/activityStore';
import { useConfirmStore } from '@/store/confirmStore';
import { DEFAULT_SETTINGS } from '@/lib/settings';
import type { ActivityEvent, Country, GroupConfig } from '@/api/types';
import { cfg, st } from './fixtures';

vi.mock('@/api/client', () => ({
  api: {
    engineStatus: vi.fn(),
    getSettings: vi.fn(),
    setSettings: vi.fn(),
    listCountries: vi.fn(),
    listGroups: vi.fn(),
    upsertGroup: vi.fn(),
    deleteGroup: vi.fn(),
    listGeoProfiles: vi.fn(),
    activityQuery: vi.fn(),
    exportDiagnostics: vi.fn(),
    exportProfile: vi.fn(),
    importProfile: vi.fn(),
    updateProxy: vi.fn(),
    getShellPrefs: vi.fn(),
    setShellPrefs: vi.fn(),
    shellInfo: vi.fn(),
    stopBackgroundService: vi.fn(),
  },
}));
import { api } from '@/api/client';
import { SettingsScreen } from '@/screens/Settings/SettingsScreen';
import { GroupsScreen } from '@/screens/Groups/GroupsScreen';
import { LocationsScreen } from '@/screens/Locations/LocationsScreen';
import { ActivityScreen } from '@/screens/Activity/ActivityScreen';

const m = vi.mocked(api);
const countries: Country[] = [
  { code: 'NL', name: 'Netherlands', available: true },
  { code: 'IS', name: 'Iceland', available: false },
];
const groups: GroupConfig[] = [{ id: 'g1', name: 'Dev', defaults: {} }];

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
  useSettingsStore.getState().set(null);
  useProxyStore.getState().reset();
  useActivityStore.setState({ events: [] });
  useConfirmStore.setState({ req: null });
  m.engineStatus.mockResolvedValue({ state: 'ready' });
  m.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, limits: { ...DEFAULT_SETTINGS.limits } });
  m.setSettings.mockImplementation(async (s) => s);
  m.listCountries.mockResolvedValue(countries);
  m.listGroups.mockResolvedValue(groups);
  m.listGeoProfiles.mockResolvedValue([]);
  m.activityQuery.mockResolvedValue([]);
  m.getShellPrefs.mockResolvedValue({ close_to_tray: false });
  m.setShellPrefs.mockImplementation(async (p) => p);
  m.shellInfo.mockResolvedValue({ backend: 'embedded', version: 't', note: null, tray_available: true });
});

describe('Settings', () => {
  it('starts clean; a change enables Save and shows unsaved state; Discard restores it', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    const save = await screen.findByRole('button', { name: 'Save changes' });
    expect(save).toBeDisabled();
    expect(screen.getByText('All changes saved')).toBeInTheDocument();
    const notify = screen.getByRole('switch', { name: 'Notifications' });
    expect(notify).toHaveAttribute('aria-checked', 'true');
    await user.click(notify);
    expect(notify).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    expect(save).toBeEnabled();
    await user.click(screen.getByRole('button', { name: 'Discard changes' }));
    expect(screen.getByRole('switch', { name: 'Notifications' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
  });

  it('unique exit default is a saved setting (on by default)', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Network' }));
    const sw = screen.getByRole('switch', { name: 'Unique exit IPs by default' });
    expect(sw).toHaveAttribute('aria-checked', 'true');
    await user.click(sw);
    await user.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(m.setSettings).toHaveBeenCalledTimes(1));
    expect(m.setSettings.mock.calls[0]![0]).toMatchObject({ unique_exit_default: false });
  });

  it('Close to tray is a live shell pref (not part of the draft) wired to set_shell_prefs', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    const sw = await screen.findByRole('switch', { name: 'Close to tray' });
    expect(sw).toHaveAttribute('aria-checked', 'false');
    await user.click(sw);
    await waitFor(() => expect(m.setShellPrefs).toHaveBeenCalledWith({ close_to_tray: true }));
    await waitFor(() => expect(screen.getByRole('switch', { name: 'Close to tray' })).toHaveAttribute('aria-checked', 'true'));
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Stop background service' })).not.toBeInTheDocument();
  });

  it('offers Stop background service only when connected to the daemon', async () => {
    const user = userEvent.setup();
    m.shellInfo.mockResolvedValue({ backend: 'remote', version: 't', note: null, tray_available: true });
    m.stopBackgroundService.mockResolvedValue(undefined);
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('button', { name: 'Stop background service' }));
    await waitFor(() => expect(m.stopBackgroundService).toHaveBeenCalledTimes(1));
  });

  it('saves the whole draft once and returns to the clean state', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('switch', { name: 'Start minimized' }));
    await user.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(m.setSettings).toHaveBeenCalledTimes(1));
    expect(m.setSettings.mock.calls[0]![0]).toMatchObject({ start_minimized: true, telemetry: false, engine: 'arti' });
    expect(await screen.findByText('All changes saved')).toBeInTheDocument();
  });

  it('keeps the draft and shows the core error when saving fails', async () => {
    const user = userEvent.setup();
    m.setSettings.mockRejectedValue({ code: 'engine', message: 'The C Tor backend is not available in this build.' });
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Tor Engine' }));
    await user.click(screen.getByRole('radio', { name: 'Tor (C)' }));
    await user.click(screen.getByRole('button', { name: 'Save changes' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('not available in this build');
    expect(screen.getByText(/Requires the official tor program/)).toBeInTheDocument();
    expect(screen.getByText(/Bridges, pluggable transports and onion services are not wired/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeEnabled();
  });

  it('blocks saving an invalid value and explains the range', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Health Monitoring' }));
    const input = screen.getByRole('textbox', { name: 'Health check interval' });
    await user.clear(input);
    await user.type(input, '2');
    expect(screen.getByText('Enter a whole number from 5 to 3600.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    expect(screen.getByText('Fix the highlighted fields to save.')).toBeInTheDocument();
  });

  it('shows telemetry as permanently off and not interactive', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Privacy & Security' }));
    const sw = screen.getByRole('switch', { name: 'Telemetry' });
    expect(sw).toBeDisabled();
    expect(sw).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByText('Permanently off')).toBeInTheDocument();
    expect(screen.getByText('This is not a VPN and does not protect the whole computer')).toBeInTheDocument();
  });

  it('warns about the API token and loopback when the API is enabled', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Integrations' }));
    expect(screen.queryByText(/any local program that has the token/i)).not.toBeInTheDocument();
    await user.click(screen.getByRole('switch', { name: 'Local HTTP API' }));
    expect(screen.getByText(/any local program that has the token/i)).toBeInTheDocument();
    expect(screen.getByText(/listens on 127.0.0.1 only/)).toBeInTheDocument();
  });

  it('Reset to defaults edits the draft only; Discard undoes it', async () => {
    const user = userEvent.setup();
    m.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, notifications: false, limits: { ...DEFAULT_SETTINGS.limits } });
    wrap(<SettingsScreen />);
    expect(await screen.findByRole('switch', { name: 'Notifications' })).toHaveAttribute('aria-checked', 'false');
    await user.click(screen.getByRole('button', { name: 'Reset to defaults' }));
    // Reset asks for confirmation first; nothing changes until it is confirmed.
    const dlg = await screen.findByRole('dialog', { name: 'Reset all settings to defaults?' });
    await user.click(within(dlg).getByRole('button', { name: 'Reset to defaults' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(screen.getByRole('switch', { name: 'Notifications' })).toHaveAttribute('aria-checked', 'true');
    expect(m.setSettings).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Discard changes' }));
    expect(screen.getByRole('switch', { name: 'Notifications' })).toHaveAttribute('aria-checked', 'false');
  });

  it('category tabs are a keyboard-operable vertical tablist with roving focus', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    const list = await screen.findByRole('tablist', { name: 'Settings categories' });
    const tabs = within(list).getAllByRole('tab');
    expect(tabs).toHaveLength(10);
    expect(tabs[0]).toHaveAttribute('aria-selected', 'true');
    expect(tabs[1]).toHaveAttribute('tabindex', '-1');
    tabs[0]!.focus();
    await user.keyboard('{ArrowDown}');
    expect(tabs[1]).toHaveAttribute('aria-selected', 'true');
    expect(tabs[1]).toHaveFocus();
    expect(screen.getByRole('tabpanel')).toHaveAttribute('aria-labelledby', tabs[1]!.id);
    await user.keyboard('{End}');
    expect(tabs[9]).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByText('not an official Tor Project product', { exact: false })).toBeInTheDocument();
  });
});

describe('Groups', () => {
  beforeEach(() => {
    useProxyStore.getState().hydrate([
      { config: cfg('1', { name: 'Alpha', group: 'g1', overrides: { geo: { allow: ['NL'], exclude: [], strict: false } } }), status: st('1') },
      { config: cfg('2', { name: 'Beta', group: 'g1' }), status: st('2', { state: 'failed', exit: null }) },
      { config: cfg('3', { name: 'Loose' }), status: st('3', { state: 'stopped', exit: null }) },
    ]);
  });

  it('lists groups with counts, members and the per-endpoint override indicator', async () => {
    wrap(<GroupsScreen />);
    expect(await screen.findByRole('heading', { name: 'Dev' })).toBeInTheDocument();
    expect(screen.getByText('2 endpoints · 1 running · 1 with problems')).toBeInTheDocument();
    expect(screen.getByText('Alpha')).toBeInTheDocument();
    expect(screen.getAllByText('Override')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Stop: Alpha' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start: Beta' })).toBeInTheDocument();
  });

  it('saves a rotation default and a unique-exit suggestion for the group', async () => {
    const user = userEvent.setup();
    m.upsertGroup.mockImplementation(async (g) => g);
    wrap(<GroupsScreen />);
    await screen.findByRole('heading', { name: 'Dev' });
    await user.click(screen.getByRole('radio', { name: 'Every N seconds' }));
    const secs = screen.getByLabelText('Seconds between new IPs');
    await user.clear(secs);
    await user.type(secs, '90');
    await user.click(screen.getByRole('switch', { name: 'Unique exit IP' }));
    await user.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(m.upsertGroup).toHaveBeenCalledTimes(1));
    expect(m.upsertGroup.mock.calls[0]![0].defaults).toMatchObject({
      rotation: { interval_secs: 90, sticky: false },
      unique_exit: false,
    });
  });

  it('rejects a duplicate group name and creates a unique one', async () => {
    const user = userEvent.setup();
    m.upsertGroup.mockImplementation(async (g) => g);
    wrap(<GroupsScreen />);
    await user.click(await screen.findByRole('button', { name: 'New group' }));
    const name = screen.getByLabelText('Group name');
    await user.type(name, 'dev');
    await user.click(screen.getByRole('button', { name: 'Create' }));
    expect(await screen.findByText('A group with this name already exists.')).toBeInTheDocument();
    expect(m.upsertGroup).not.toHaveBeenCalled();
    await user.clear(name);
    await user.type(name, 'Privacy');
    await user.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(m.upsertGroup).toHaveBeenCalledTimes(1));
    expect(m.upsertGroup.mock.calls[0]![0]).toMatchObject({ name: 'Privacy', defaults: {} });
  });

  it('asks for confirmation before deleting and tells that members are ungrouped', async () => {
    const user = userEvent.setup();
    m.deleteGroup.mockResolvedValue(undefined);
    wrap(<GroupsScreen />);
    await user.click(await screen.findByRole('button', { name: 'Delete…' }));
    const dlg = await screen.findByRole('dialog');
    expect(within(dlg).getByText('Delete group “Dev”?')).toBeInTheDocument();
    expect(within(dlg).getByText(/will be ungrouped/)).toBeInTheDocument();
    expect(m.deleteGroup).not.toHaveBeenCalled();
    await user.click(within(dlg).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(m.deleteGroup).toHaveBeenCalledTimes(1));
    expect(m.deleteGroup.mock.calls[0]![0]).toBe('g1');
  });

  it('moves an endpoint out of the group via its row menu', async () => {
    const user = userEvent.setup();
    m.updateProxy.mockResolvedValue({} as never);
    wrap(<GroupsScreen />);
    await user.click(await screen.findByRole('button', { name: 'More actions: Beta' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Remove from group' }));
    await waitFor(() => expect(m.updateProxy).toHaveBeenCalledTimes(1));
    expect(m.updateProxy.mock.calls[0]![0]).toMatchObject({ id: '2', group: null });
  });
});

describe('Locations', () => {
  beforeEach(() => {
    useProxyStore.getState().hydrate([
      { config: cfg('1'), status: st('1', { exit: { ip: '1.1.1.1', country: 'NL' } }) },
      { config: cfg('2'), status: st('2', { exit: { ip: '1.1.1.2', country: 'NL' } }) },
    ]);
  });

  it('shows availability and how many endpoints exit in each country', async () => {
    wrap(<LocationsScreen />);
    const nl = (await screen.findByText('Netherlands')).closest('[role="row"]') as HTMLElement;
    expect(within(nl).getByText('Available')).toBeInTheDocument();
    expect(within(nl).getByRole('button', { name: /2: show endpoints exiting in Netherlands/ })).toBeInTheDocument();
    const is = screen.getByText('Iceland').closest('[role="row"]') as HTMLElement;
    expect(within(is).getByText('None reported')).toBeInTheDocument();
  });

  it('filters by search and by availability', async () => {
    const user = userEvent.setup();
    wrap(<LocationsScreen />);
    await screen.findByText('Netherlands');
    await user.type(screen.getByRole('searchbox'), 'ice');
    expect(screen.queryByText('Netherlands')).not.toBeInTheDocument();
    expect(screen.getByText('Iceland')).toBeInTheDocument();
    await user.type(screen.getByRole('searchbox'), 'zzz');
    expect(screen.getByText('No countries match')).toBeInTheDocument();
  });

  it('is honest when the engine cannot report exits: no invented list', async () => {
    m.listCountries.mockRejectedValue({ code: 'engine', message: 'Tor client is not ready' });
    wrap(<LocationsScreen />);
    expect(await screen.findByText('Exit availability is unknown')).toBeInTheDocument();
    expect(screen.getByText('No country list yet')).toBeInTheDocument();
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
  });

  it('is honest when the engine reports no exits at all', async () => {
    m.listCountries.mockResolvedValue(countries.map((c) => ({ ...c, available: false })));
    wrap(<LocationsScreen />);
    expect(await screen.findByText('The engine reports no available exit relays')).toBeInTheDocument();
  });

  it('applies a saved profile to a group and warns when strict cannot be satisfied', async () => {
    const user = userEvent.setup();
    m.listGeoProfiles.mockResolvedValue([{ id: 'p1', name: 'Iceland only', policy: { allow: ['IS'], exclude: [], strict: true } }]);
    m.upsertGroup.mockImplementation(async (g) => g);
    wrap(<LocationsScreen />);
    await user.click(await screen.findByRole('button', { name: 'Apply…' }));
    const dlg = await screen.findByRole('dialog');
    expect(within(dlg).getByText(/None of the allowed countries has exit relays/)).toBeInTheDocument();
    await user.click(within(dlg).getByRole('button', { name: 'Apply' }));
    await waitFor(() => expect(m.upsertGroup).toHaveBeenCalledTimes(1));
    expect(m.upsertGroup.mock.calls[0]![0].defaults.geo).toEqual({ allow: ['IS'], exclude: [], strict: true });
  });

  it('validates a new profile before saving', async () => {
    const user = userEvent.setup();
    wrap(<LocationsScreen />);
    await user.click(await screen.findByRole('button', { name: 'New geo profile' }));
    await user.click(screen.getByRole('button', { name: 'Create' }));
    expect(await screen.findByText('Enter a name.')).toBeInTheDocument();
    expect(screen.getByText('Allow or exclude at least one country.')).toBeInTheDocument();
  });
});

describe('Activity', () => {
  const events: ActivityEvent[] = Array.from({ length: 40 }, (_, i) => ({
    ts_ms: 1_700_000_000_000 + i * 1000,
    level: i % 10 === 0 ? 'error' : 'info',
    component: i % 2 ? 'health' : 'engine',
    proxy: null,
    message: i === 3 ? 'listener password=hunter2 rejected' : `event number ${i}`,
  }));

  beforeEach(() => {
    // jsdom has no layout: give the scroller a height so the virtualiser renders rows.
    for (const [k, v] of [['clientHeight', 600], ['clientWidth', 800], ['offsetHeight', 600], ['offsetWidth', 800]] as const) {
      Object.defineProperty(HTMLElement.prototype, k, { configurable: true, get: () => v });
    }
  });

  it('shows the honest empty state with no events', async () => {
    wrap(<ActivityScreen />);
    expect(await screen.findByText('No events yet')).toBeInTheDocument();
  });

  it('renders a virtualised, labelled log and masks credentials', async () => {
    m.activityQuery.mockResolvedValue([...events].reverse());
    wrap(<ActivityScreen />);
    const log = await screen.findByRole('listbox', { name: 'Event log' });
    await waitFor(() => expect(within(log).getAllByRole('option').length).toBeGreaterThan(0));
    expect(within(log).getAllByRole('option').length).toBeLessThan(events.length + 1);
    expect(screen.getByText('40 events')).toBeInTheDocument();
    expect(document.body.textContent).not.toContain('hunter2');
  });

  it('filters by level through the backend query and re-counts', async () => {
    const user = userEvent.setup();
    m.activityQuery.mockImplementation(async (q) => (q.level === 'error' ? events.filter((e) => e.level === 'error').reverse() : [...events].reverse()));
    wrap(<ActivityScreen />);
    await screen.findByText('40 events');
    await user.click(screen.getByRole('combobox', { name: 'Level filter' }));
    await user.click(await screen.findByRole('option', { name: 'Errors only' }));
    expect(await screen.findByText('4 events')).toBeInTheDocument();
    expect(m.activityQuery).toHaveBeenLastCalledWith(expect.objectContaining({ level: 'error', limit: 2000 }));
  });

  it('selecting an event shows its details with a copy action; Escape clears', async () => {
    const user = userEvent.setup();
    m.activityQuery.mockResolvedValue([...events].reverse());
    wrap(<ActivityScreen />);
    const log = await screen.findByRole('listbox', { name: 'Event log' });
    log.focus();
    await user.keyboard('{ArrowDown}');
    const detail = await screen.findByRole('complementary', { name: 'Event details' });
    expect(within(detail).getByRole('button', { name: 'Copy event' })).toBeInTheDocument();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('complementary', { name: 'Event details' })).not.toBeInTheDocument());
  });

  it('pause toggles the auto-scroll state and is exposed as a pressed button', async () => {
    const user = userEvent.setup();
    m.activityQuery.mockResolvedValue([...events].reverse());
    wrap(<ActivityScreen />);
    await screen.findByRole('listbox', { name: 'Event log' });
    const pause = screen.getByRole('button', { name: /Pause/ });
    expect(pause).toHaveAttribute('aria-pressed', 'false');
    await user.click(pause);
    expect(screen.getByRole('button', { name: /Resume/ })).toHaveAttribute('aria-pressed', 'true');
  });

  it('exports diagnostics into a reviewable dialog', async () => {
    const user = userEvent.setup();
    m.exportDiagnostics.mockResolvedValue('{"engine":"ready","note":"api_key=abc123"}');
    wrap(<ActivityScreen />);
    await user.click(await screen.findByRole('button', { name: 'Export diagnostics' }));
    const dlg = await screen.findByRole('dialog');
    const text = within(dlg).getByRole('textbox') as HTMLTextAreaElement;
    expect(text.value).toContain('"engine":"ready"');
    expect(text.value).not.toContain('abc123');
    expect(within(dlg).getByRole('button', { name: 'Save as file' })).toBeInTheDocument();
  });
});
