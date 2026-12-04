import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import '@/i18n';
import i18n from '@/i18n';
import { ConfirmDialog, EmptyState, ErrorState, LatencyPill, Segmented, Toggle, TooltipProvider } from '@/components/ui';
import { useProxyStore } from '@/store/proxyStore';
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
    getSettings: vi.fn().mockResolvedValue({ unique_exit_default: false }),
  },
}));
import { api } from '@/api/client';
import { ProxyDialog } from '@/screens/Proxies/ProxyDialog';
import { ProxyInspector } from '@/screens/Proxies/ProxyInspector';
import { ExitUniqueMark } from '@/screens/Proxies/ProxyRowView';
import type { TableActions } from '@/screens/Proxies/ProxyTable';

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
});

describe('primitives', () => {
  it('Toggle is an accessible switch', async () => {
    const onChange = vi.fn();
    render(<Toggle checked={false} onChange={onChange} label="Auto" />);
    const sw = screen.getByRole('switch', { name: 'Auto' });
    expect(sw).toHaveAttribute('aria-checked', 'false');
    await userEvent.click(sw);
    expect(onChange).toHaveBeenCalledWith(true);
  });

  it('Segmented exposes a labelled group and reports changes', async () => {
    const onChange = vi.fn();
    render(<Segmented label="Engine" value="a" onChange={onChange} options={[{ value: 'a', label: 'Arti' }, { value: 'b', label: 'Tor' }]} />);
    expect(screen.getByRole('radiogroup', { name: 'Engine' })).toBeInTheDocument();
    await userEvent.click(screen.getByText('Tor'));
    expect(onChange).toHaveBeenCalledWith('b');
  });

  it('LatencyPill shows a dash when unmeasured, never a fake number', () => {
    const { rerender } = render(<LatencyPill ms={null} />);
    expect(screen.getByText('–')).toBeInTheDocument();
    rerender(<LatencyPill ms={87} />);
    expect(screen.getByText('87 ms')).toBeInTheDocument();
  });

  it('ConfirmDialog confirms and cancels', async () => {
    const onConfirm = vi.fn();
    const onOpenChange = vi.fn();
    wrap(<ConfirmDialog open onOpenChange={onOpenChange} title="Delete?" confirmLabel="Delete" destructive onConfirm={onConfirm} />);
    await userEvent.click(screen.getByRole('button', { name: 'Delete' }));
    expect(onConfirm).toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it('ErrorState shows code and retries', async () => {
    const retry = vi.fn();
    render(<ErrorState error={{ code: 'engine', message: 'Engine is not ready' }} onRetry={retry} />);
    expect(screen.getByRole('alert')).toHaveTextContent('Engine is not ready');
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(retry).toHaveBeenCalled();
  });

  it('EmptyState renders action', () => {
    render(<EmptyState title="Nothing" body="Add one" action={<button>Add</button>} />);
    expect(screen.getByRole('heading', { name: 'Nothing' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Add' })).toBeInTheDocument();
  });
});

describe('ProxyDialog', () => {
  beforeEach(() => {
    useProxyStore.getState().reset();
    useProxyStore.getState().hydrate([{ config: cfg('1', { name: 'Taken', listen_port: 9050 }), status: st('1') }]);
  });

  it('prefills a suggested free port for a new proxy', async () => {
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
  });

  it('blocks submit and shows errors for an empty name and a conflicting port', async () => {
    const user = userEvent.setup();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    const name = screen.getByLabelText('Name');
    await user.clear(name);
    const port = screen.getByLabelText('Local port');
    await user.clear(port);
    await user.type(port, '9050');
    await user.click(screen.getByRole('button', { name: 'Create' }));
    expect(await screen.findByText('Enter a name.')).toBeInTheDocument();
    expect(screen.getByText(/already used by/)).toHaveTextContent('Taken');
    expect(api.createProxy).not.toHaveBeenCalled();
  });

  it('requires credentials and acknowledgement for external access', async () => {
    const user = userEvent.setup();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
    await user.click(screen.getByRole('switch', { name: 'Allow external access' }));
    expect(screen.getByText('This exposes the proxy to your network')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Create' }));
    expect(await screen.findByText('External access requires a username and password.')).toBeInTheDocument();
    expect(screen.getByText('Confirm that you understand the risk.')).toBeInTheDocument();
    expect(api.createProxy).not.toHaveBeenCalled();
  });

  it('creates a loopback proxy with the typed config', async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={onClose} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
    await user.clear(screen.getByLabelText('Name'));
    await user.type(screen.getByLabelText('Name'), 'Mine');
    await user.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(api.createProxy).toHaveBeenCalled());
    const sent = vi.mocked(api.createProxy).mock.calls[0]![0];
    expect(sent).toMatchObject({ name: 'Mine', listen_ip: '127.0.0.1', listen_port: 9123, protocol: 'socks5', allow_external: false, auth: null });
    expect(onClose).toHaveBeenCalled();
  });
});

describe('ProxyDialog multiple mode', () => {
  beforeEach(() => {
    useProxyStore.getState().reset();
    useProxyStore.getState().hydrate([{ config: cfg('1', { name: 'Taken', listen_port: 9124 }), status: st('1') }]);
    vi.mocked(api.createProxy).mockClear();
  });

  it('creates N proxies on sequential free ports and reports a partial failure honestly', async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    vi.mocked(api.createProxy).mockResolvedValueOnce({} as never).mockRejectedValueOnce({ code: 'x', message: 'port refused' });
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={onClose} initialMode="multiple" />);
    await waitFor(() => expect(screen.getByLabelText('First port')).toHaveValue('9123'));
    const count = screen.getByLabelText('How many');
    await user.clear(count);
    await user.type(count, '3');
    expect(screen.getByText(/Ports 9123–9126/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Create 3 proxies' }));
    expect(await screen.findByText('Created 1 of 3.')).toBeInTheDocument();
    expect(screen.getByText(/port refused/)).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
    expect(vi.mocked(api.createProxy).mock.calls.map((c) => c[0].listen_port)).toEqual([9123, 9125]);
    expect(screen.getByRole('button', { name: 'Delete the created ones' })).toBeInTheDocument();
  });
});

describe('ProxyDialog exit IP settings', () => {
  beforeEach(() => {
    useProxyStore.getState().reset();
  });

  it('pre-fills unique exit from the app default and sends rotation settings', async () => {
    const user = userEvent.setup();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
    // app default is "off" in the mocked settings
    await waitFor(() => expect(screen.getByRole('switch', { name: 'Unique exit IP' })).toHaveAttribute('aria-checked', 'false'));
    await user.click(screen.getByRole('switch', { name: 'Unique exit IP' }));
    await user.click(screen.getByRole('radio', { name: 'Every N seconds' }));
    const secs = screen.getByLabelText('Seconds between new IPs');
    await user.clear(secs);
    await user.type(secs, '45');
    await user.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(api.createProxy).toHaveBeenCalled());
    expect(vi.mocked(api.createProxy).mock.calls[0]![0]).toMatchObject({
      unique_exit: true,
      rotation: { interval_secs: 45, sticky: false },
    });
  });

  it('rejects an interval below the minimum and sticky sends no interval', async () => {
    const user = userEvent.setup();
    wrap(<ProxyDialog editing={null} defaultGroup={null} onClose={() => {}} />);
    await waitFor(() => expect(screen.getByLabelText('Local port')).toHaveValue('9123'));
    await user.click(screen.getByRole('radio', { name: 'Every N seconds' }));
    const secs = screen.getByLabelText('Seconds between new IPs');
    await user.clear(secs);
    await user.type(secs, '10');
    expect(screen.getByRole('alert')).toHaveTextContent(/from 30 to/);
    await user.click(screen.getByRole('button', { name: 'Create' }));
    expect(api.createProxy).not.toHaveBeenCalled();
    await user.click(screen.getByRole('radio', { name: 'Sticky' }));
    await user.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(api.createProxy).toHaveBeenCalled());
    expect(vi.mocked(api.createProxy).mock.calls[0]![0].rotation).toEqual({ interval_secs: null, sticky: true });
  });
});

describe('exit uniqueness indicator and New IP action', () => {
  it('flags a measured duplicate, shows a quiet check for unique and nothing when unknown', () => {
    const { rerender } = render(<ExitUniqueMark unique={false} />);
    expect(screen.getByText('dup')).toBeInTheDocument();
    rerender(<ExitUniqueMark unique />);
    expect(screen.getByText('Unique exit IP')).toBeInTheDocument();
    expect(screen.queryByText('dup')).not.toBeInTheDocument();
    rerender(<ExitUniqueMark unique={null} />);
    expect(screen.queryByText('dup')).not.toBeInTheDocument();
    expect(screen.queryByText('Unique exit IP')).not.toBeInTheDocument();
  });

  it('inspector shows duplicate status, rotation policy and a New IP button for serving endpoints', async () => {
    const user = userEvent.setup();
    useProxyStore.getState().reset();
    useProxyStore.getState().hydrate([
      { config: cfg('1', { rotation: { interval_secs: 120, sticky: false } }), status: st('1', { exit_unique: false, ip_changed_at: 1 }) },
      { config: cfg('2'), status: st('2', { state: 'stopped' }) },
    ]);
    const actions = { rotate: vi.fn() } as unknown as TableActions;
    const { unmount } = wrap(<ProxyInspector id="1" groups={[]} actions={actions} onClose={() => {}} />);
    expect(screen.getByText('Shared with another endpoint')).toBeInTheDocument();
    expect(screen.getByText('New IP every 120 s')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'New IP' }));
    expect((actions.rotate as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([['1']]);
    unmount();
    wrap(<ProxyInspector id="2" groups={[]} actions={actions} onClose={() => {}} />);
    expect(screen.getByRole('button', { name: 'New IP' })).toBeDisabled();
  });
});

