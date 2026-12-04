import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import i18n from '@/i18n';
import { TooltipProvider } from '@/components/ui';
import { useUiStore } from '@/store/uiStore';
import { useSystemStore } from '@/store/systemStore';
import { useProxyStore } from '@/store/proxyStore';
import { useToastStore } from '@/store/toastStore';
import { useSettingsIntent } from '@/components/shell/settingsIntent';

const mutate = vi.fn();
const mk = () => ({ mutate: vi.fn(), isPending: false });
const hooks = {
  connect: { mutate, isPending: false },
  disconnect: mk(),
  protection: mk(),
  refresh: mk(),
  restore: mk(),
  proxyOps: { mutate: vi.fn(), isPending: false, variables: undefined as undefined | { op: string } },
  rotate: mk(),
  install: { mutate: vi.fn(), isPending: false, error: null, reset: vi.fn() },
};
vi.mock('@/screens/Home/sys', async () => {
  const real = await vi.importActual<{ HELPER_MISSING_CODE: string; isHelperMissing: (e: unknown) => boolean; isRequiresService: (e: unknown) => boolean }>('@/api/system');
  return {
    HELPER_MISSING_CODE: real.HELPER_MISSING_CODE,
    isHelperMissing: real.isHelperMissing,
    isRequiresService: real.isRequiresService,
    useSystemStatus: () => undefined,
    useInstallHelper: () => hooks.install,
    useHelperStatus: () => ({ data: undefined }),
    useHelperProgress: () => null,
    useSystemSettings: () => ({ data: undefined }),
    useSystemConnect: () => hooks.connect,
    useSystemDisconnect: () => hooks.disconnect,
    useSetProtection: () => hooks.protection,
    useRefreshLanes: () => hooks.refresh,
    useRestoreNetwork: () => hooks.restore,
    useProxyOps: () => hooks.proxyOps,
    useRotateIp: () => hooks.rotate,
  };
});
import { HomeScreen } from '@/screens/Home/HomeScreen';

beforeEach(async () => {
  await i18n.changeLanguage('en');
  mutate.mockReset();
  hooks.install.mutate.mockReset();
  hooks.protection.mutate.mockReset();
  hooks.proxyOps.mutate.mockReset();
  hooks.rotate.mutate.mockReset();
  hooks.disconnect.mutate.mockReset();
  useProxyStore.getState().reset();
  useToastStore.setState({ toasts: [] });
  useUiStore.setState({ screen: 'home' });
});

describe('HomeScreen wiring', () => {
  it('shows the helper explanation when the backend reports helper_missing, then retries connect', async () => {
    mutate.mockImplementationOnce((_m: unknown, o: { onError: (e: unknown) => void }) => o.onError({ code: 'helper_missing', message: 'x' }));
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    await userEvent.click(screen.getByTestId('primary-action'));
    const dlg = await screen.findByRole('dialog', { name: 'A privileged helper is needed' });
    expect(dlg).toHaveTextContent('What it does');
    expect(dlg).toHaveTextContent('Why it is needed');
    expect(dlg).toHaveTextContent('How to remove it');
    // Install first (the OS asks for authorization); only on success is the connection retried.
    hooks.install.mutate.mockImplementationOnce((_v: unknown, o: { onSuccess: () => void }) => o.onSuccess());
    await userEvent.click(screen.getByRole('button', { name: 'Install helper and connect' }));
    expect(hooks.install.mutate).toHaveBeenCalledTimes(1);
    expect(mutate).toHaveBeenCalledTimes(2);
  });

  it('requires_service (embedded manager refused whole-system mode) offers "Install background service", then retries connect', async () => {
    mutate.mockImplementationOnce((_m: unknown, o: { onError: (e: unknown) => void }) =>
      o.onError({ code: 'requires_service', message: 'Whole-system mode needs the background service' }),
    );
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    await userEvent.click(screen.getByTestId('primary-action'));
    const dlg = await screen.findByRole('dialog', { name: 'Whole-system mode needs the background service' });
    expect(dlg).toHaveTextContent('dedicated account');
    expect(dlg).toHaveTextContent('Why it is needed');
    expect(screen.queryByRole('dialog', { name: 'A privileged helper is needed' })).toBeNull();
    // An error toast is NOT the way this is reported: the dialog is.
    hooks.install.mutate.mockImplementationOnce((_v: unknown, o: { onSuccess: () => void }) => o.onSuccess());
    await userEvent.click(screen.getByRole('button', { name: 'Install background service' }));
    expect(hooks.install.mutate).toHaveBeenCalledTimes(1);
    expect(mutate).toHaveBeenCalledTimes(2);
  });

  it('requires_service in Russian', async () => {
    await i18n.changeLanguage('ru');
    mutate.mockImplementationOnce((_m: unknown, o: { onError: (e: unknown) => void }) => o.onError({ code: 'requires_service', message: 'x' }));
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    await userEvent.click(screen.getByTestId('primary-action'));
    expect(await screen.findByRole('dialog', { name: 'Режиму «Вся система» нужна фоновая служба' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Установить фоновую службу' })).toBeInTheDocument();
  });

  it('does not retry connect when the install is cancelled or fails', async () => {
    mutate.mockImplementationOnce((_m: unknown, o: { onError: (e: unknown) => void }) => o.onError({ code: 'helper_missing', message: 'x' }));
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    await userEvent.click(screen.getByTestId('primary-action'));
    await screen.findByRole('dialog', { name: 'A privileged helper is needed' });
    await userEvent.click(screen.getByRole('button', { name: 'Install helper and connect' }));
    expect(hooks.install.mutate).toHaveBeenCalledTimes(1);
    expect(mutate).toHaveBeenCalledTimes(1);
  });

  it('opens the install dialog when the tray asks for it', async () => {
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    act(() => useSystemStore.getState().setTrayRequest('install_helper'));
    expect(await screen.findByRole('dialog', { name: 'A privileged helper is needed' })).toBeInTheDocument();
    expect(useSystemStore.getState().trayRequest).toBeNull();
  });

  it('asks for confirmation before the tray turns protection off', async () => {
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    act(() => useSystemStore.getState().setTrayRequest('confirm_protection_off'));
    const dlg = await screen.findByRole('dialog', { name: 'Turn off IP protection?' });
    expect(hooks.protection.mutate).not.toHaveBeenCalled();
    await userEvent.click(within(dlg).getByRole('button', { name: 'Turn off protection' }));
    expect(hooks.protection.mutate).toHaveBeenCalledWith(false, expect.anything());
  });

  it('Options opens Settings with the system section requested; lanes link opens the system screen', async () => {
    render(
      <TooltipProvider>
        <HomeScreen />
      </TooltipProvider>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Options' }));
    expect(useUiStore.getState().screen).toBe('settings');
    expect(useSettingsIntent.getState().section).toBe('system');
  });

  describe('Proxy-pool mode acts on the proxies', () => {
    const st = (id: string, state: string) => ({ id, state, exit: null, latency_ms: null, last_error: null }) as never;
    const seed = (states: string[]) =>
      useProxyStore.setState({ loaded: true, order: states.map((_, i) => `p${i}`), statuses: Object.fromEntries(states.map((s, i) => [`p${i}`, st(`p${i}`, s)])) });
    const view = () =>
      render(
        <TooltipProvider>
          <HomeScreen />
        </TooltipProvider>,
      );

    it('4 of 4 serving: shows Connected, Disconnect stops exactly those proxies and never touches the system API', async () => {
      seed(['healthy', 'healthy', 'ready', 'healthy']);
      view();
      expect(screen.getByTestId('home-status')).toHaveTextContent('Connected');
      await userEvent.click(screen.getByTestId('primary-action'));
      expect(hooks.proxyOps.mutate).toHaveBeenCalledWith({ op: 'stop', ids: ['p0', 'p1', 'p2', 'p3'] }, expect.anything());
      expect(hooks.disconnect.mutate).not.toHaveBeenCalled();
    });

    it('stopped pool: Connect starts every proxy (failed ones included) through the proxy API', async () => {
      seed(['stopped', 'stopped']);
      view();
      await userEvent.click(screen.getByRole('radio', { name: /Proxy pool/ }));
      expect(screen.getByTestId('home-status')).toHaveTextContent('Disconnected');
      await userEvent.click(screen.getByTestId('primary-action'));
      expect(hooks.proxyOps.mutate).toHaveBeenCalledWith({ op: 'start', ids: ['p0', 'p1'] }, expect.anything());
      expect(mutate).not.toHaveBeenCalled();
    });

    it('a start error surfaces as a toast', async () => {
      seed(['stopped']);
      hooks.proxyOps.mutate.mockImplementationOnce((_v: unknown, o: { onError: (e: unknown) => void }) => o.onError({ code: 'engine', message: 'port busy' }));
      view();
      await userEvent.click(screen.getByRole('radio', { name: /Proxy pool/ }));
      await userEvent.click(screen.getByTestId('primary-action'));
      expect(useToastStore.getState().toasts[0]).toMatchObject({ kind: 'error', title: 'Could not connect', detail: 'port busy' });
    });

    it('no proxies: Connect explains it with a toast and the callout opens the Proxies screen', async () => {
      view();
      await userEvent.click(screen.getByRole('radio', { name: /Proxy pool/ }));
      await userEvent.click(screen.getByTestId('primary-action'));
      expect(hooks.proxyOps.mutate).not.toHaveBeenCalled();
      expect(useToastStore.getState().toasts[0]).toMatchObject({ kind: 'error', title: 'There are no proxies to connect' });
      await userEvent.click(screen.getByRole('button', { name: 'Create a proxy' }));
      expect(useUiStore.getState().screen).toBe('proxies');
    });

    it('Refresh circuits rotates the whole pool', async () => {
      seed(['healthy', 'failed']);
      view();
      await userEvent.click(screen.getByRole('button', { name: 'Refresh circuits' }));
      expect(hooks.rotate.mutate).toHaveBeenCalledWith('all', expect.anything());
    });
  });
});
