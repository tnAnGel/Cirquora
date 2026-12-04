import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { useSettingsStore } from '@/store/settingsStore';
import { useActivityStore } from '@/store/activityStore';
import { useToastStore } from '@/store/toastStore';
import { DEFAULT_SETTINGS } from '@/lib/settings';
import { geoipNotice } from '@/lib/geoip';
import { EVENTS } from '@/api/types';
import type { GeoipStatus } from '@/api/types';

vi.mock('@/api/client', () => ({
  api: {
    engineStatus: vi.fn(),
    overview: vi.fn(),
    listProxies: vi.fn(),
    getSettings: vi.fn(),
    setSettings: vi.fn(),
    listCountries: vi.fn(),
    listGroups: vi.fn(),
    listGeoProfiles: vi.fn(),
    activityQuery: vi.fn(),
    getShellPrefs: vi.fn(),
    shellInfo: vi.fn(),
    geoipStatus: vi.fn(),
    geoipCheckNow: vi.fn(),
    openExternal: vi.fn(),
  },
}));
const handlers = new Map<string, (p: unknown) => void>();
vi.mock('@/api/transport', async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  subscribe: vi.fn(async (event: string, cb: (p: unknown) => void) => {
    handlers.set(event, cb);
    return () => handlers.delete(event);
  }),
}));
import { api } from '@/api/client';
import { useBackendSync } from '@/api/hooks';
import { SettingsScreen } from '@/screens/Settings/SettingsScreen';
import { LocationsScreen } from '@/screens/Locations/LocationsScreen';
import { StatusBar } from '@/components/shell/StatusBar';

const m = vi.mocked(api);
const ready: GeoipStatus = {
  state: 'ready',
  version: '2026-12-01',
  build_epoch: 1796083200,
  source: 'tor',
  last_checked: 1796100000,
  last_updated: 1796090000,
  error: null,
  waiting_for_tor: false,
  editions: [{ edition: 'GeoLite2-Country', build_epoch: 1796083200, size: 3434397 }],
};

function wrap(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <TooltipProvider>{ui}</TooltipProvider>
    </QueryClientProvider>,
  );
}

beforeEach(async () => {
  await i18n.changeLanguage('en');
  vi.clearAllMocks();
  handlers.clear();
  useSettingsStore.getState().set(null);
  useProxyStore.getState().reset();
  useActivityStore.setState({ events: [] });
  useToastStore.setState({ toasts: [] });
  m.engineStatus.mockResolvedValue({ state: 'ready' });
  m.overview.mockResolvedValue({ engine: { state: 'ready' }, running: 0, problem: 0, total: 0, active_connections: 0, rate_in_bps: 0, rate_out_bps: 0 });
  m.listProxies.mockResolvedValue([]);
  m.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, limits: { ...DEFAULT_SETTINGS.limits } });
  m.setSettings.mockImplementation(async (s) => s);
  m.listCountries.mockResolvedValue([{ code: 'NL', name: 'Netherlands', available: true }]);
  m.listGroups.mockResolvedValue([]);
  m.listGeoProfiles.mockResolvedValue([]);
  m.activityQuery.mockResolvedValue([]);
  m.getShellPrefs.mockResolvedValue({ close_to_tray: false });
  m.shellInfo.mockResolvedValue({ backend: 'embedded', version: 't', note: null, tray_available: true });
  m.geoipStatus.mockResolvedValue(ready);
  m.geoipCheckNow.mockResolvedValue({ ...ready, state: 'updating' });
});

describe('geoipNotice (what the user sees outside Settings)', () => {
  const t = (k: string) => k;
  it('says nothing when the database is fine and is honest about every other state', () => {
    expect(geoipNotice(undefined, t)).toBeNull();
    expect(geoipNotice(ready, t)).toBeNull();
    expect(geoipNotice({ ...ready, state: 'downloading' }, t)?.label).toBe('geoip.downloading');
    expect(geoipNotice({ ...ready, state: 'updating' }, t)?.label).toBe('geoip.updating');
    expect(geoipNotice({ ...ready, state: 'missing', waiting_for_tor: true }, t)?.label).toBe('geoip.waitingTor');
    expect(geoipNotice({ ...ready, state: 'missing' }, t)).toBeNull();
    const e = geoipNotice({ ...ready, state: 'error', error: 'HTTP 503' }, t);
    expect(e).toMatchObject({ tone: 'warn', label: 'geoip.unavailable', detail: 'HTTP 503' });
  });
});

describe('GeoIP in the UI', () => {
  it('first-run download shows in the status bar and on Locations', async () => {
    m.geoipStatus.mockResolvedValue({ ...ready, state: 'downloading', version: null, build_epoch: null, last_checked: null, last_updated: null, editions: [] });
    wrap(
      <>
        <LocationsScreen />
        <StatusBar />
      </>,
    );
    expect(await screen.findByTestId('geoip-notice')).toHaveTextContent('Downloading GeoIP database…');
    expect(await screen.findByTestId('geoip-banner')).toHaveTextContent('Downloading GeoIP database…');
  });

  it('shows an honest error with its reason, and nothing at all when ready', async () => {
    m.geoipStatus.mockResolvedValue({ ...ready, state: 'error', version: null, build_epoch: null, editions: [], error: 'download failed: connect: refused' });
    const { unmount } = wrap(<StatusBar />);
    expect(await screen.findByText('GeoIP database unavailable')).toBeInTheDocument();
    expect(screen.getByTestId('geoip-notice')).toHaveAttribute('title', 'download failed: connect: refused');
    unmount();
    m.geoipStatus.mockResolvedValue(ready);
    wrap(<StatusBar />);
    await waitFor(() => expect(m.geoipStatus).toHaveBeenCalledTimes(2));
    expect(screen.queryByTestId('geoip-notice')).not.toBeInTheDocument();
  });

  it('Settings > Network: build date, last check, Check now, and the saved toggles', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Network' }));
    expect(await screen.findByText('Build 2026-12-01')).toBeInTheDocument();
    expect(screen.getByTestId('geoip-state')).toHaveTextContent('Up to date');
    expect(screen.getByText(/Last checked/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Check now' }));
    await waitFor(() => expect(m.geoipCheckNow).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByTestId('geoip-state')).toHaveTextContent('Updating'));

    // defaults: auto-update on, via Tor, ASN on, City off
    expect(screen.getByRole('switch', { name: 'Update automatically' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('radio', { name: 'Through Tor' })).toBeChecked();
    expect(screen.getByRole('switch', { name: 'Network names (ASN)' })).toHaveAttribute('aria-checked', 'true');
    const city = screen.getByRole('switch', { name: 'Cities' });
    expect(city).toHaveAttribute('aria-checked', 'false');
    expect(screen.queryByText('Direct download reveals your IP address')).not.toBeInTheDocument();

    await user.click(screen.getByRole('radio', { name: 'Direct' }));
    expect(await screen.findByText('Direct download reveals your IP address')).toBeInTheDocument();
    await user.click(city);
    await user.click(screen.getByRole('switch', { name: 'Update automatically' }));
    await user.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(m.setSettings).toHaveBeenCalledTimes(1));
    expect(m.setSettings.mock.calls[0]![0]).toMatchObject({ geoip_update_via: 'direct', geoip_city: true, geoip_auto_update: false, geoip_asn: true });
  });

  it('shows a failed attempt without hiding the installed database', async () => {
    m.geoipStatus.mockResolvedValue({ ...ready, error: 'the server answered HTTP 503' });
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'Network' }));
    expect(await screen.findByText('Build 2026-12-01')).toBeInTheDocument();
    expect(screen.getByText(/Last attempt failed: the server answered HTTP 503/)).toBeInTheDocument();
  });

  it('About attribution says "GeoLite Data" in Russian too', async () => {
    await i18n.changeLanguage('ru');
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'О программе' }));
    expect(await screen.findByTestId('geoip-attribution')).toHaveTextContent('Этот продукт включает GeoLite Data, созданные MaxMind');
  });

  it('About carries the MaxMind attribution', async () => {
    const user = userEvent.setup();
    wrap(<SettingsScreen />);
    await user.click(await screen.findByRole('tab', { name: 'About' }));
    const a = await screen.findByTestId('geoip-attribution');
    expect(a).toHaveTextContent('This product includes GeoLite Data created by MaxMind, available from');
    expect(a.querySelector('a[href="https://www.maxmind.com"]')).not.toBeNull();
    expect(a.querySelector('a[href="https://creativecommons.org/licenses/by-sa/4.0/"]')).not.toBeNull();
  });
});

describe('automatic update toast', () => {
  function Mount() {
    useBackendSync();
    return null;
  }
  it('shows one gentle toast and refreshes status from events', async () => {
    wrap(<Mount />);
    await waitFor(() => expect(handlers.has(EVENTS.geoipUpdated)).toBe(true));
    act(() => handlers.get(EVENTS.geoipUpdated)!({ version: '2026-12-05', build_epoch: 1796428800 }));
    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]).toMatchObject({ kind: 'success', title: 'GeoIP database updated automatically', detail: 'Build 2026-12-05' });
  });

  it('is localized', async () => {
    await i18n.changeLanguage('ru');
    wrap(<Mount />);
    await waitFor(() => expect(handlers.has(EVENTS.geoipUpdated)).toBe(true));
    act(() => handlers.get(EVENTS.geoipUpdated)!({ version: '2026-12-05', build_epoch: 1 }));
    expect(useToastStore.getState().toasts[0]).toMatchObject({ title: 'База GeoIP обновлена автоматически', detail: 'Сборка 2026-12-05' });
  });
});
