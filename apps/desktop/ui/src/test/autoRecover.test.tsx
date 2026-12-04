import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import '@/i18n';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
import { useActivityStore } from '@/store/activityStore';
import type { GroupConfig } from '@/api/types';
import { DEFAULT_RECOVERY, effectiveAutoRecover, retrySecondsLeft, withAutoRecover } from '@/lib/geo';
import { RetryHint } from '@/components/shared/RetryHint';
import { cfg, st } from './fixtures';

vi.mock('@/api/client', () => ({
  api: {
    suggestPort: vi.fn().mockResolvedValue(9123),
    listGroups: vi.fn().mockResolvedValue([]),
    listCountries: vi.fn().mockResolvedValue([{ code: 'NL', name: 'Netherlands', available: true }]),
    createProxy: vi.fn().mockResolvedValue({}),
    updateProxy: vi.fn().mockResolvedValue({}),
    setProxySecret: vi.fn().mockResolvedValue(undefined),
    activityQuery: vi.fn().mockResolvedValue([]),
    getSettings: vi.fn().mockResolvedValue({ unique_exit_default: true }),
  },
}));
import { api } from '@/api/client';
import { ProxyDialog } from '@/screens/Proxies/ProxyDialog';
import { ProxyInspector } from '@/screens/Proxies/ProxyInspector';
import type { TableActions } from '@/screens/Proxies/ProxyTable';

function wrap(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <TooltipProvider>{ui}</TooltipProvider>
    </QueryClientProvider>,
  );
}

const group = (rec?: Partial<typeof DEFAULT_RECOVERY>): GroupConfig => ({
  id: 'g1',
  name: 'G',
  defaults: rec ? { recovery: { ...DEFAULT_RECOVERY, ...rec } } : {},
});

describe('auto-recover helpers', () => {
  it('is on by default and inherits proxy > group > default', () => {
    expect(effectiveAutoRecover(cfg('1'), null)).toBe(true);
    expect(effectiveAutoRecover(cfg('1'), group({ auto_recover: false }))).toBe(false);
    expect(effectiveAutoRecover(cfg('1', { overrides: { recovery: { ...DEFAULT_RECOVERY, auto_recover: true } } }), group({ auto_recover: false }))).toBe(true);
  });

  it('stays inherited when the value matches, otherwise overrides only the flag', () => {
    expect(withAutoRecover(null, null, true)).toBeNull();
    expect(withAutoRecover(null, group({ auto_recover: false }), false)).toBeNull();
    expect(withAutoRecover(null, null, false)).toEqual({ ...DEFAULT_RECOVERY, auto_recover: false });
    const g = group({ auto_recover: false, max_attempts: 9 });
    expect(withAutoRecover(null, g, true)).toEqual({ ...DEFAULT_RECOVERY, max_attempts: 9, auto_recover: true });
    const own = { ...DEFAULT_RECOVERY, max_attempts: 2 };
    expect(withAutoRecover(own, null, false)).toEqual({ ...own, auto_recover: false });
  });

  it('counts down whole seconds and never goes negative', () => {
    expect(retrySecondsLeft(null, 0)).toBeNull();
    expect(retrySecondsLeft(100, 90_000)).toBe(10);
    expect(retrySecondsLeft(100, 99_100)).toBe(1);
    expect(retrySecondsLeft(100, 200_000)).toBe(0);
  });
});

describe('auto-recover UI', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
    vi.clearAllMocks();
    useProxyStore.getState().reset();
  });

  it('new proxy: switch is on by default and saves inherited (no override)', async () => {
    const user = userEvent.setup();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
    expect(screen.getByRole('switch', { name: 'Auto-recover after failure' })).toHaveAttribute('aria-checked', 'true');
    await user.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(api.createProxy).toHaveBeenCalled());
    expect(vi.mocked(api.createProxy).mock.calls[0]![0].overrides.recovery ?? null).toBeNull();
  });

  it('turning it off stores an explicit recovery override with auto_recover=false', async () => {
    const user = userEvent.setup();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
    await user.click(screen.getByRole('switch', { name: 'Auto-recover after failure' }));
    await user.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(api.createProxy).toHaveBeenCalled());
    expect(vi.mocked(api.createProxy).mock.calls[0]![0].overrides.recovery).toMatchObject({ auto_recover: false });
  });

  it('edit dialog shows the endpoint effective value', async () => {
    const c = cfg('1', { overrides: { recovery: { ...DEFAULT_RECOVERY, auto_recover: false } } });
    useProxyStore.getState().hydrate([{ config: c, status: st('1') }]);
    wrap(<ProxyDialog editing={c} defaultGroup={null} onClose={() => {}} />);
    expect(screen.getByRole('switch', { name: 'Auto-recover after failure' })).toHaveAttribute('aria-checked', 'false');
  });

  it('inspector shows Auto-recover: On and the next attempt for a failed proxy; Russian text', async () => {
    const at = Math.floor(Date.now() / 1000) + 40;
    useProxyStore.getState().hydrate([{ config: cfg('1'), status: st('1', { state: 'failed', next_retry_at: at }) }]);
    useActivityStore.setState({ events: [] });
    const actions = {} as TableActions;
    const r = wrap(<ProxyInspector id="1" groups={[]} actions={actions} onClose={() => {}} />);
    expect(screen.getByText('Auto-recover')).toBeInTheDocument();
    expect(screen.getByText(/next attempt in \d+ s/)).toBeInTheDocument();
    r.unmount();
    await i18n.changeLanguage('ru');
    wrap(<ProxyInspector id="1" groups={[]} actions={actions} onClose={() => {}} />);
    expect(screen.getByText('Автоподъём')).toBeInTheDocument();
    expect(screen.getByText(/следующая попытка через \d+ с/)).toBeInTheDocument();
  });

  it('inspector shows Off when the group turned it off', () => {
    useProxyStore.getState().hydrate([{ config: cfg('1', { group: 'g1' }), status: st('1', { state: 'failed', next_retry_at: null }) }]);
    useActivityStore.setState({ events: [] });
    wrap(<ProxyInspector id="1" groups={[group({ auto_recover: false })]} actions={{} as TableActions} onClose={() => {}} />);
    expect(screen.getByText('Auto-recover').parentElement).toHaveTextContent('Off');
    expect(screen.queryByText(/next attempt/)).toBeNull();
  });

  it('RetryHint renders nothing without a planned attempt', () => {
    const { container } = wrap(<RetryHint at={null} />);
    expect(container).toBeEmptyDOMElement();
  });
});
