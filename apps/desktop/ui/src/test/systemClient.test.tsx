import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';

const call = vi.fn();
vi.mock('@/api/transport', async (orig) => ({ ...(await orig<Record<string, unknown>>()), call: (...a: unknown[]) => call(...a), subscribe: async () => () => {} }));

import { api } from '@/api/client';
import { HelperMissingError, defaultSystemSettings, disconnectedStatus } from '@/api/system';
import { useSaveSystemSettings, useSetProtection, useSystemConnect, useSystemSettings, useSystemStatus } from '@/api/hooks';
import { useSystemStore } from '@/store/systemStore';

const wrap = () => {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return ({ children }: { children: ReactNode }) => <QueryClientProvider client={qc}>{children}</QueryClientProvider>;
};

beforeEach(() => { call.mockReset(); useSystemStore.getState().reset(); });

describe('system client', () => {
  it('sends the contract command names and argument keys', async () => {
    call.mockResolvedValue({});
    await api.systemConnect('whole_system');
    await api.systemDisconnect(true);
    await api.systemSetProtection(false);
    await api.systemSetProtection(true);
    await api.systemHelperStatus();
    await api.systemInstallHelper();
    await api.systemUninstallHelper();
    await api.systemRefreshLanes([1, 2]);
    await api.systemRestore();
    await api.systemStatus();
    await api.systemSettingsGet();
    const s = defaultSystemSettings();
    await api.systemSettingsSet(s);
    expect(call.mock.calls).toEqual([
      ['system_connect', { mode: 'whole_system' }],
      ['system_disconnect', { restore_network: true }],
      // The UI confirmed before switching OFF: that answer is sent as `confirmed`.
      ['system_set_protection', { enabled: false, confirmed: true }],
      ['system_set_protection', { enabled: true, confirmed: false }],
      ['system_helper_status'],
      ['system_install_helper'],
      ['system_uninstall_helper'],
      ['system_refresh_lanes', { ids: [1, 2] }],
      ['system_restore'],
      ['system_status'],
      ['system_settings_get'],
      ['system_settings_set', { settings: s }],
    ]);
  });

  it('turns helper_missing into a typed HelperMissingError', async () => {
    call.mockRejectedValue({ code: 'helper_missing', message: 'helper is not installed' });
    await expect(api.systemConnect()).rejects.toBeInstanceOf(HelperMissingError);
    call.mockRejectedValue({ code: 'engine', message: 'boom' });
    await expect(api.systemConnect()).rejects.toMatchObject({ code: 'engine' });
  });
});

describe('system hooks', () => {
  it('useSystemStatus hydrates the store from system_status', async () => {
    call.mockResolvedValue(disconnectedStatus(defaultSystemSettings()));
    const { result } = renderHook(() => useSystemStatus(), { wrapper: wrap() });
    await waitFor(() => expect(result.current?.state.state).toBe('disconnected'));
  });

  it('useSystemSettings fills defaults for partial data', async () => {
    call.mockResolvedValue({ lanes: 9 });
    const { result } = renderHook(() => useSystemSettings(), { wrapper: wrap() });
    await waitFor(() => expect(result.current.data?.lanes).toBe(9));
    expect(result.current.data?.ip_protection).toBe(true);
  });

  it('useSaveSystemSettings rejects invalid lanes without calling the backend', async () => {
    const { result } = renderHook(() => useSaveSystemSettings(), { wrapper: wrap() });
    await act(async () => { await result.current.mutateAsync({ ...defaultSystemSettings(), lanes: 7 }).catch(() => {}); });
    expect(call).not.toHaveBeenCalled();
    await waitFor(() => expect(result.current.error?.code).toBe('invalid_config'));
  });

  it('mutations push the returned status into the store', async () => {
    const st = { ...disconnectedStatus(defaultSystemSettings()), state: { state: 'preparing' } as const };
    call.mockResolvedValue(st);
    const { result } = renderHook(() => useSystemConnect(), { wrapper: wrap() });
    await act(async () => { await result.current.mutateAsync('whole_system'); });
    expect(useSystemStore.getState().status?.state.state).toBe('preparing');
    const prot = renderHook(() => useSetProtection(), { wrapper: wrap() });
    call.mockResolvedValue({ ...st, protection: { state: 'armed' } });
    await act(async () => { await prot.result.current.mutateAsync(true); });
    expect(useSystemStore.getState().status?.protection.state).toBe('armed');
  });
});
