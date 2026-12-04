import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import axe from 'axe-core';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { HomeView } from '@/screens/Home/HomeView';
import type { HomeViewProps } from '@/screens/Home/HomeView';
import { deriveModel, median } from '@/screens/Home/model';
import type { PoolSummary } from '@/screens/Home/model';
import type { LaneStatus, SystemState, SystemStatus } from '@/screens/Home/sys';
import { useSettingsIntent } from '@/components/shell/settingsIntent';
import { NAV } from '@/components/shell/nav';

const lane = (id: number, over: Partial<LaneStatus> = {}): LaneStatus => ({
  id,
  state: 'healthy',
  exit: { ip: `185.220.101.${id}`, country: 'DE' },
  latency_ms: 240,
  active_flows: 3,
  bytes_in: 0,
  bytes_out: 0,
  last_error: null,
  ip_changed_at: null,
  last_ok: null,
  duplicate_exit: false,
  ...over,
});

function status(state: SystemState, over: Partial<SystemStatus> = {}): SystemStatus {
  return {
    mode: 'whole_system',
    state,
    protection: { state: 'armed' },
    ip_protection_enabled: true,
    lanes_total: 12,
    lanes_alive: 12,
    lanes: [lane(1), lane(2, { duplicate_exit: true })],
    exit_countries: ['DE', 'NL'],
    median_latency_ms: 240,
    active_flows: 7,
    blocked_udp_packets: 0,
    bytes_in: 0,
    bytes_out: 0,
    last_error: null,
    ...over,
  };
}

const noPending = { connect: false, disconnect: false, protection: false, refresh: false, restore: false };
function props(over: Partial<HomeViewProps> = {}): HomeViewProps {
  return {
    status: undefined,
    initialMode: 'whole_system',
    protectionFallback: true,
    pool: { alive: 5, total: 8, countries: ['SE'], latencyMs: 900, idle: false },
    pending: noPending,
    newIpPending: null,
    onConnect: vi.fn(),
    onDisconnect: vi.fn(),
    onProtection: vi.fn(),
    onRefresh: vi.fn(),
    onNewIp: vi.fn(),
    onRestore: vi.fn(),
    onOpenSettings: vi.fn(),
    onOpenSystem: vi.fn(),
    onOpenProxies: vi.fn(),
    ...over,
  };
}
const wrap = (ui: ReactNode) => render(<TooltipProvider>{ui}</TooltipProvider>);
const primary = () => screen.getByTestId('primary-action');
const statusText = () => screen.getByTestId('home-status');

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

describe('Home: leftover protection rules after a restart', () => {
  it('shows the blocked banner with Retry and Restore although no session exists', async () => {
    const p = props({
      status: status({ state: 'disconnected' }, { protection: { state: 'blocking', since_ms: 1 }, lanes: [], lanes_alive: 0, exit_countries: [], median_latency_ms: null }),
    });
    wrap(<HomeView {...p} />);
    const banner = screen.getByRole('alert');
    expect(banner).toHaveTextContent('still blocked by rules from an earlier run');
    await userEvent.click(within(banner).getByRole('button', { name: 'Retry' }));
    expect(p.onConnect).toHaveBeenCalledWith('whole_system');
    await userEvent.click(within(banner).getByRole('button', { name: 'Restore network' }));
    expect(p.onRestore).toHaveBeenCalled();
  });

  it('no banner for a clean disconnected state', () => {
    wrap(<HomeView {...props({ status: status({ state: 'disconnected' }, { protection: { state: 'off' } }) })} />);
    expect(screen.queryByText(/earlier run/)).toBeNull();
  });
});

describe('Home: primary button and status per state', () => {
  it('disconnected: Connect starts the selected mode', async () => {
    const p = props({ status: status({ state: 'disconnected' }, { lanes: [], lanes_alive: 0, exit_countries: [], median_latency_ms: null }) });
    wrap(<HomeView {...p} />);
    expect(primary()).toHaveTextContent('Connect');
    expect(statusText()).toHaveTextContent('Disconnected');
    expect(statusText()).toHaveAttribute('aria-live', 'polite');
    await userEvent.click(primary());
    expect(p.onConnect).toHaveBeenCalledWith('whole_system');
  });

  it('works before the first status arrives (treated as disconnected, never a fake success)', () => {
    wrap(<HomeView {...props()} />);
    expect(primary()).toHaveTextContent('Connect');
    expect(statusText()).toHaveTextContent('Disconnected');
    expect(screen.getByTestId('stat-alive')).toHaveTextContent('–');
  });

  it('preparing: button disabled and busy', () => {
    wrap(<HomeView {...props({ status: status({ state: 'preparing' }) })} />);
    expect(primary()).toBeDisabled();
    expect(primary()).toHaveTextContent('Preparing');
    expect(statusText()).toHaveTextContent('Preparing');
  });

  it('connecting: n/N progress and Cancel disconnects', async () => {
    const p = props({ status: status({ state: 'connecting', lanes_up: 5, lanes_total: 12 }, { lanes_alive: 5 }) });
    wrap(<HomeView {...p} />);
    expect(statusText()).toHaveTextContent('5 of 12');
    const bar = screen.getByRole('progressbar');
    expect(bar).toHaveAttribute('aria-valuenow', '42');
    expect(bar).toHaveAccessibleName('Lanes ready: 5 of 12');
    expect(primary()).toHaveTextContent('Cancel');
    await userEvent.click(primary());
    expect(p.onDisconnect).toHaveBeenCalled();
  });

  it('connected: Disconnect, no banners', async () => {
    const p = props({ status: status({ state: 'connected' }) });
    wrap(<HomeView {...p} />);
    expect(statusText()).toHaveTextContent('Connected');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await userEvent.click(primary());
    expect(p.onDisconnect).toHaveBeenCalled();
    expect(p.onConnect).not.toHaveBeenCalled();
  });

  it('degraded: shows alive/total and a warning banner', () => {
    wrap(<HomeView {...props({ status: status({ state: 'degraded', lanes_up: 9, lanes_total: 12 }, { lanes_alive: 9 }) })} />);
    expect(statusText()).toHaveTextContent('Partly connected');
    expect(statusText()).toHaveTextContent('9 of 12');
    expect(screen.getByText('Only 9 of 12 lanes are alive')).toBeInTheDocument();
    expect(primary()).toHaveTextContent('Disconnect');
  });

  it('blocked + protection: banner with Retry and Restore network', async () => {
    const p = props({ status: status({ state: 'blocked' }, { protection: { state: 'blocking', since_ms: 1 }, lanes_alive: 0, lanes: [] }) });
    wrap(<HomeView {...p} />);
    expect(statusText()).toHaveTextContent('Network blocked');
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('Network is blocked while Tor is unavailable');
    await userEvent.click(within(alert).getByRole('button', { name: 'Retry' }));
    expect(p.onRefresh).toHaveBeenCalled();
    await userEvent.click(within(alert).getByRole('button', { name: 'Restore network' }));
    expect(p.onRestore).toHaveBeenCalled();
  });

  it('blocked without protection: honest warning, no Restore needed', () => {
    wrap(<HomeView {...props({ status: status({ state: 'blocked' }, { ip_protection_enabled: false, protection: { state: 'off' } }) })} />);
    expect(screen.getByRole('alert')).toHaveTextContent('protection is off');
    expect(statusText()).toHaveTextContent('traffic is not blocked');
  });

  it('disconnecting: button disabled', () => {
    wrap(<HomeView {...props({ status: status({ state: 'disconnecting' }) })} />);
    expect(primary()).toBeDisabled();
    expect(statusText()).toHaveTextContent('Disconnecting');
  });

  it('failed: reason in words, Try again reconnects, Restore network offered', async () => {
    const p = props({ status: status({ state: 'failed', reason: 'The helper refused the rules' }, { lanes: [], lanes_alive: 0 }) });
    wrap(<HomeView {...p} />);
    expect(statusText()).toHaveTextContent('Connection failed');
    expect(screen.getByRole('alert')).toHaveTextContent('The helper refused the rules');
    expect(primary()).toHaveTextContent('Try again');
    await userEvent.click(primary());
    expect(p.onConnect).toHaveBeenCalledWith('whole_system');
    await userEvent.click(screen.getByRole('button', { name: 'Restore network' }));
    expect(p.onRestore).toHaveBeenCalled();
  });

  it('protection unavailable is surfaced', () => {
    wrap(<HomeView {...props({ status: status({ state: 'failed', reason: 'x' }, { protection: { state: 'unavailable', reason: 'rules not verified' } }) })} />);
    expect(screen.getByText('rules not verified')).toBeInTheDocument();
  });

  it('every state has an indicator for the phase', () => {
    wrap(<HomeView {...props({ status: status({ state: 'connected' }) })} />);
    expect(screen.getByTestId('state-indicator')).toHaveAttribute('data-phase', 'connected');
  });
});

describe('Home: mode selector', () => {
  it('selects the mode and connects it; locked while active', async () => {
    const p = props({ status: status({ state: 'disconnected' }, { mode: 'whole_system', lanes: [] }) });
    const { rerender } = wrap(<HomeView {...p} />);
    const group = screen.getByRole('group', { name: 'What to connect' });
    const pool = within(group).getByRole('radio', { name: /Proxy pool/ });
    await userEvent.click(pool);
    await userEvent.click(primary());
    expect(p.onConnect).toHaveBeenCalledWith('proxy_pool');
    rerender(
      <TooltipProvider>
        <HomeView {...props({ status: status({ state: 'connected' }) })} />
      </TooltipProvider>,
    );
    expect(screen.getByRole('radio', { name: /Whole system/ })).toBeDisabled();
    expect(screen.getByText('Disconnect to change the mode.')).toBeInTheDocument();
  });
});

describe('Home: stat cards', () => {
  it('system mode: lanes alive/total, country badges with names, latency tier', () => {
    wrap(<HomeView {...props({ status: status({ state: 'connected' }) })} />);
    expect(screen.getByText('Active lanes')).toBeInTheDocument();
    expect(screen.getByTestId('stat-alive')).toHaveTextContent('12');
    expect(screen.getByText('of 12')).toBeInTheDocument();
    const c = screen.getByTestId('stat-countries');
    expect(within(c).getByTitle('DE · Germany')).toBeInTheDocument();
    expect(within(c).getByText('Germany')).toBeInTheDocument();
    expect(screen.getByTestId('stat-latency')).toHaveAttribute('data-tone', 'good');
  });

  it.each([
    [350, 'good', 'Good'],
    [351, 'fair', 'Acceptable'],
    [800, 'fair', 'Acceptable'],
    [801, 'poor', 'Poor'],
  ])('latency %i ms is %s', (ms, tone, label) => {
    wrap(<HomeView {...props({ status: status({ state: 'connected' }, { median_latency_ms: ms }) })} />);
    expect(screen.getByTestId('stat-latency')).toHaveAttribute('data-tone', tone);
    expect(screen.getByText(label)).toBeInTheDocument();
  });

  it('proxy-pool mode: running proxies from the pool numbers', () => {
    wrap(<HomeView {...props({ initialMode: 'proxy_pool', status: status({ state: 'disconnected' }, { mode: 'proxy_pool', lanes: [] }) })} />);
    expect(screen.getByText('Running proxies')).toBeInTheDocument();
    expect(screen.getByTestId('stat-alive')).toHaveTextContent('5');
    expect(screen.getByText('of 8')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Lanes/ })).not.toBeInTheDocument();
  });
});

describe('Home: IP protection radio', () => {
  const radios = () => {
    const g = screen.getByRole('radiogroup', { name: 'IP exposure protection' });
    return { on: within(g).getByRole('radio', { name: 'On' }), off: within(g).getByRole('radio', { name: 'Off' }) };
  };

  it('is ON by default (also before any status) and explains the total block', () => {
    wrap(<HomeView {...props()} />);
    expect(radios().on).toBeChecked();
    expect(radios().off).not.toBeChecked();
    expect(screen.getByText(/ALL network access of this computer is blocked/)).toBeInTheDocument();
  });

  it('turning OFF asks for confirmation and only then applies', async () => {
    const p = props({ status: status({ state: 'connected' }) });
    wrap(<HomeView {...p} />);
    await userEvent.click(radios().off);
    const dlg = await screen.findByRole('dialog', { name: 'Turn off IP protection?' });
    expect(p.onProtection).not.toHaveBeenCalled();
    await userEvent.click(within(dlg).getByRole('button', { name: 'Turn off protection' }));
    expect(p.onProtection).toHaveBeenCalledWith(false);
  });

  it('cancelling the confirmation changes nothing', async () => {
    const p = props({ status: status({ state: 'connected' }) });
    wrap(<HomeView {...p} />);
    await userEvent.click(radios().off);
    await userEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Cancel' }));
    expect(p.onProtection).not.toHaveBeenCalled();
    expect(radios().on).toBeChecked();
  });

  it('turning ON needs no confirmation; OFF while connected shows a warning', async () => {
    const p = props({ status: status({ state: 'connected' }, { ip_protection_enabled: false, protection: { state: 'off' } }) });
    wrap(<HomeView {...p} />);
    expect(radios().off).toBeChecked();
    expect(screen.getByText('Protection is off')).toBeInTheDocument();
    await userEvent.click(radios().on);
    expect(p.onProtection).toHaveBeenCalledWith(true);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('is keyboard operable (arrow keys switch the radio)', async () => {
    const p = props({ status: status({ state: 'connected' }, { ip_protection_enabled: false, protection: { state: 'off' } }) });
    wrap(<HomeView {...p} />);
    radios().off.focus();
    await userEvent.keyboard('{ArrowLeft}');
    expect(p.onProtection).toHaveBeenCalledWith(true);
  });
});

describe('Home: secondary actions and lanes block', () => {
  it('Options and Refresh circuits', async () => {
    const p = props({ status: status({ state: 'connected' }) });
    wrap(<HomeView {...p} />);
    await userEvent.click(screen.getByRole('button', { name: 'Options' }));
    expect(p.onOpenSettings).toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'Refresh circuits' }));
    expect(p.onRefresh).toHaveBeenCalled();
  });

  it('Refresh circuits is disabled while disconnected', () => {
    wrap(<HomeView {...props({ status: status({ state: 'disconnected' }, { lanes: [] }) })} />);
    expect(screen.getByRole('button', { name: 'Refresh circuits' })).toBeDisabled();
  });

  it('lanes block is collapsed, expands, shows duplicate mark and a per-lane New IP', async () => {
    const p = props({ status: status({ state: 'connected' }) });
    wrap(<HomeView {...p} />);
    const toggle = screen.getByRole('button', { name: /Lanes/ });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    const table = screen.getByRole('table');
    expect(within(table).getByText('185.220.101.1')).toBeInTheDocument();
    expect(within(table).getByText('Duplicate')).toBeInTheDocument();
    await userEvent.click(within(table).getByRole('button', { name: 'New IP for lane 2' }));
    expect(p.onNewIp).toHaveBeenCalledWith(2);
    await userEvent.click(screen.getByRole('button', { name: 'Open lanes screen' }));
    expect(p.onOpenSystem).toHaveBeenCalled();
  });
});

describe('Home: model, navigation, a11y', () => {
  it('deriveModel maps every state to an action', () => {
    const a = (s: SystemState) => deriveModel(status(s), 'whole_system').action;
    expect(a({ state: 'disconnected' })).toBe('connect');
    expect(a({ state: 'failed', reason: '' })).toBe('connect');
    expect(a({ state: 'preparing' })).toBe('none');
    expect(a({ state: 'disconnecting' })).toBe('none');
    for (const s of ['connected', 'blocked'] as const) expect(a({ state: s })).toBe('disconnect');
    expect(a({ state: 'connecting', lanes_up: 1, lanes_total: 8 })).toBe('disconnect');
  });

  it('median', () => {
    expect(median([])).toBeNull();
    expect(median([300, 100, 200])).toBe(200);
    expect(median([100, 200])).toBe(150);
  });

  it('Home is the first nav item and the system screen is registered', () => {
    expect(NAV[0]!.id).toBe('home');
    expect(NAV.some((n) => n.id === 'system')).toBe(true);
    useSettingsIntent.getState().request('system');
    expect(useSettingsIntent.getState().consume()).toBe('system');
    expect(useSettingsIntent.getState().consume()).toBeNull();
  });

  for (const lang of ['en', 'ru']) {
    for (const s of [{ state: 'connected' }, { state: 'blocked' }, { state: 'connecting', lanes_up: 3, lanes_total: 12 }, { state: 'failed', reason: 'boom' }] as SystemState[]) {
      it(`has no axe violations: ${s.state} (${lang})`, async () => {
        await i18n.changeLanguage(lang);
        const { container } = wrap(
          <main>
            <HomeView {...props({ status: status(s, s.state === 'blocked' ? { protection: { state: 'blocking', since_ms: 1 } } : {}) })} />
          </main>,
        );
        const res = await axe.run(container, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } } });
        expect(res.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual([]);
      });
    }
  }
});

describe('Home: proxy-pool mode reflects the proxies, not the whole-system controller', () => {
  const sum = (over: Partial<PoolSummary> = {}): PoolSummary => ({ total: 4, desired: 4, serving: 4, failed: 0, reason: null, ...over });
  const idle = status({ state: 'disconnected' }, { mode: 'proxy_pool', lanes: [], lanes_alive: 0, exit_countries: [], median_latency_ms: null });
  const poolProps = (o: Partial<HomeViewProps> = {}) => props({ initialMode: 'proxy_pool', status: idle, ...o });

  it.each([
    [sum(), 'connected', 'ok', 'disconnect', 'Disconnect'],
    [sum({ desired: 0, serving: 0 }), 'disconnected', 'idle', 'connect', 'Connect'],
    [sum({ serving: 3, failed: 1, reason: 'boom' }), 'degraded', 'warn', 'disconnect', 'Disconnect'],
    [sum({ serving: 0, failed: 4, reason: 'port busy' }), 'failed', 'danger', 'connect', 'Try again'],
    [sum({ serving: 1, failed: 0 }), 'connecting', 'info', 'disconnect', 'Cancel'],
  ] as const)('%j -> %s', (pool, phase, tone, action, label) => {
    const m = deriveModel(idle, 'proxy_pool', pool);
    expect([m.phase, m.tone, m.action]).toEqual([phase, tone, action]);
    wrap(<HomeView {...poolProps({ poolSummary: pool })} />);
    expect(primary()).toHaveTextContent(label);
  });

  it('4 of 4 serving while the controller says disconnected: Connected, Disconnect stops the pool', async () => {
    const p = poolProps({ poolSummary: sum() });
    wrap(<HomeView {...p} />);
    expect(statusText()).toHaveTextContent('Connected');
    expect(statusText()).not.toHaveTextContent('Disconnected');
    expect(screen.getByTestId('stat-alive')).toHaveTextContent('5');
    await userEvent.click(primary());
    expect(p.onDisconnect).toHaveBeenCalledWith('proxy_pool');
    expect(p.onConnect).not.toHaveBeenCalled();
  });

  it('nothing running: Connect asks for the pool; failed ones show a degraded banner with the pool wording', async () => {
    const p = poolProps({ poolSummary: sum({ desired: 0, serving: 0 }) });
    const { unmount } = wrap(<HomeView {...p} />);
    await userEvent.click(primary());
    expect(p.onConnect).toHaveBeenCalledWith('proxy_pool');
    unmount();
    wrap(<HomeView {...poolProps({ poolSummary: sum({ serving: 3, failed: 1 }) })} />);
    expect(screen.getByText('Only 3 of 4 proxies are running')).toBeInTheDocument();
  });

  it('running proxies pin the mode to the pool and lock the selector', () => {
    const m = deriveModel(undefined, 'whole_system', sum());
    expect(m.mode).toBe('proxy_pool');
    expect(m.modeLocked).toBe(true);
  });

  it('whole-system active wins over the pool facts', () => {
    const m = deriveModel(status({ state: 'connected' }), 'proxy_pool', sum({ desired: 0, serving: 0 }));
    expect([m.mode, m.phase]).toEqual(['whole_system', 'connected']);
  });

  it('zero proxies: explanatory callout with a button to the Proxies screen', async () => {
    const p = poolProps({ poolSummary: sum({ total: 0, desired: 0, serving: 0 }) });
    wrap(<HomeView {...p} />);
    expect(screen.getByText('There are no proxies yet')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Create a proxy' }));
    expect(p.onOpenProxies).toHaveBeenCalled();
  });

  it('refresh in pool mode asks for the pool and is disabled while nothing runs', async () => {
    const on = poolProps({ poolSummary: sum() });
    const { unmount } = wrap(<HomeView {...on} />);
    await userEvent.click(screen.getByRole('button', { name: 'Refresh circuits' }));
    expect(on.onRefresh).toHaveBeenCalledWith('proxy_pool');
    unmount();
    wrap(<HomeView {...poolProps({ poolSummary: sum({ desired: 0, serving: 0 }) })} />);
    expect(screen.getByRole('button', { name: 'Refresh circuits' })).toBeDisabled();
    expect(screen.getByText('Start the proxies to get new exit IPs for them.')).toBeInTheDocument();
  });
});
