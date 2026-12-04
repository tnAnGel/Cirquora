import { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { api } from './client';
import { backendKind, subscribe, toAppError } from './transport';
import { EVENTS } from './types';
import type { GeoipStatus, GeoipUpdated } from './types';
import { SYSTEM_EVENTS, defaultSystemSettings, normalizeSystemSettings, validateSystemSettings } from './system';
import type { ConnectMode, HelperProgressEvent, HelperStatus, SystemBlockedEvent, SystemSettings, SystemStatus, TrayAction } from './system';
import { useSystemStore } from '@/store/systemStore';
import i18n from '@/i18n';
import { toast } from '@/store/toastStore';
import { useUiStore } from '@/store/uiStore';
import type { ActivityEvent, ActivityQuery, AppError, AppSettings, Country, EngineState, GeoProfile, ProfileFormat, GroupConfig, ProxyConfig, ProxyEntry, ProxyStatus, RotateResult } from './types';
import { useProxyStore } from '@/store/proxyStore';
import { useTrafficStore } from '@/store/trafficStore';
import { useActivityStore } from '@/store/activityStore';

export const qk = {
  engine: ['engine'] as const,
  overview: ['overview'] as const,
  proxies: ['proxies'] as const,
  groups: ['groups'] as const,
  countries: ['countries'] as const,
  geoProfiles: ['geo-profiles'] as const,
  settings: ['settings'] as const,
  geoip: ['geoip'] as const,
  systemStatus: ['system', 'status'] as const,
  systemSettings: ['system', 'settings'] as const,
  helperStatus: ['system', 'helper'] as const,
  activity: (q: ActivityQuery) => ['activity', q] as const,
};

export const useEngine = () => useQuery<EngineState, AppError>({ queryKey: qk.engine, queryFn: api.engineStatus, retry: false });

export const useOverview = () =>
  useQuery({ queryKey: qk.overview, queryFn: api.overview, refetchInterval: 2000, retry: false });

export const useProxiesQuery = () => useQuery<ProxyEntry[], AppError>({ queryKey: qk.proxies, queryFn: api.listProxies, retry: false });
export const useGroups = () => useQuery<GroupConfig[], AppError>({ queryKey: qk.groups, queryFn: api.listGroups, retry: false });
export const useCountries = () => useQuery<Country[], AppError>({ queryKey: qk.countries, queryFn: api.listCountries, staleTime: 5 * 60_000, retry: false });
export const useGeoProfiles = () => useQuery<GeoProfile[], AppError>({ queryKey: qk.geoProfiles, queryFn: api.listGeoProfiles, retry: false });
/** Status of the local GeoIP database; kept fresh by `cirquora://geoip` events (see `useBackendSync`). */
export const useGeoip = () => useQuery<GeoipStatus, AppError>({ queryKey: qk.geoip, queryFn: api.geoipStatus, retry: false, staleTime: 60_000 });

export function useGeoipCheckNow() {
  const qc = useQueryClient();
  return useMutation<GeoipStatus, AppError>({
    mutationFn: api.geoipCheckNow,
    onSuccess: (s) => qc.setQueryData(qk.geoip, s),
  });
}

export const useSettings = () => useQuery<AppSettings, AppError>({ queryKey: qk.settings, queryFn: api.getSettings, retry: false });
export const useActivity = (q: ActivityQuery) => useQuery({ queryKey: qk.activity(q), queryFn: () => api.activityQuery(q), retry: false });

export function useBackendKind() {
  return backendKind();
}

/**
 * Mounted once at the root. Subscribes to shell events and feeds the live stores:
 *  - status-batch  -> proxyStore (coalesced to one store write per animation frame)
 *  - engine        -> Query cache
 *  - activity      -> activityStore
 * and mirrors list_proxies into the proxy store and overview polls into the traffic ring buffer.
 */
export function useBackendSync() {
  const qc = useQueryClient();
  const proxies = useProxiesQuery();
  const overview = useOverview();

  const data = proxies.data;
  useEffect(() => {
    if (data) useProxyStore.getState().hydrate(data);
  }, [data]);

  const ov = overview.data;
  const ovUpdated = overview.dataUpdatedAt;
  useEffect(() => {
    if (ov) useTrafficStore.getState().push({ t: ovUpdated, inBps: ov.rate_in_bps, outBps: ov.rate_out_bps });
  }, [ov, ovUpdated]);

  useEffect(() => {
    let disposed = false;
    const unsubs: Array<() => void> = [];
    let pending: ProxyStatus[] = [];
    let raf = 0;
    const flush = () => {
      raf = 0;
      const batch = pending;
      pending = [];
      useProxyStore.getState().applyStatusBatch(batch);
    };
    const add = (u: () => void) => (disposed ? u() : unsubs.push(u));

    void subscribe<ProxyStatus[]>(EVENTS.statusBatch, (batch) => {
      pending.push(...batch);
      if (!raf) raf = requestAnimationFrame(flush);
    }).then(add);
    void subscribe<EngineState>(EVENTS.engine, (e) => {
      qc.setQueryData(qk.engine, e);
      void qc.invalidateQueries({ queryKey: qk.countries });
      void qc.invalidateQueries({ queryKey: qk.overview });
    }).then(add);
    void subscribe<ActivityEvent>(EVENTS.activity, (e) => useActivityStore.getState().add(e)).then(add);
    // System status: latest snapshot wins, one store write per animation frame.
    let sysPending: SystemStatus | null = null;
    let sysRaf = 0;
    void subscribe<SystemStatus>(SYSTEM_EVENTS.status, (s) => {
      sysPending = s;
      if (!sysRaf) {
        sysRaf = requestAnimationFrame(() => {
          sysRaf = 0;
          if (sysPending) useSystemStore.getState().apply(sysPending);
          sysPending = null;
        });
      }
    }).then((u) => add(() => { if (sysRaf) cancelAnimationFrame(sysRaf); u(); }));
    void subscribe<SystemBlockedEvent>(SYSTEM_EVENTS.blocked, (b) => useSystemStore.getState().setBlocked(b)).then(add);
    void subscribe<{ action: TrayAction }>(SYSTEM_EVENTS.trayAction, ({ action }) => {
      if (action === 'quit_warning') {
        toast.info(i18n.t('home.toast.quitWarnTitle'), i18n.t('home.toast.quitWarn'));
        return;
      }
      // The tray cannot ask or explain by itself: bring the Home screen up and let it do so.
      useUiStore.getState().setScreen('home');
      useSystemStore.getState().setTrayRequest(action);
    }).then(add);
    void Promise.resolve().then(() => api.systemStatus()).then((s) => useSystemStore.getState().apply(s)).catch(() => {});
    void subscribe<GeoipStatus>(EVENTS.geoip, (s) => qc.setQueryData(qk.geoip, s)).then(add);
    void subscribe<GeoipUpdated>(EVENTS.geoipUpdated, (u) => {
      // A gentle, non-blocking notice: the user never has to do anything about the database.
      toast.success(i18n.t('geoip.updatedToast'), i18n.t('geoip.updatedDetail', { version: u.version }));
      void qc.invalidateQueries({ queryKey: qk.countries });
    }).then(add);
    void api.activityQuery({ limit: 50 }).then((ev) => useActivityStore.getState().seed(ev)).catch(() => {});

    return () => {
      disposed = true;
      if (raf) cancelAnimationFrame(raf);
      unsubs.forEach((u) => u());
    };
  }, [qc]);
}

export function useEngineActions() {
  const qc = useQueryClient();
  const done = () => {
    void qc.invalidateQueries({ queryKey: qk.engine });
    void qc.invalidateQueries({ queryKey: qk.overview });
  };
  const start = useMutation<void, AppError>({ mutationFn: api.engineStart, onSuccess: done });
  const stop = useMutation<void, AppError>({ mutationFn: api.engineStop, onSuccess: done });
  const refresh = useMutation<void, AppError>({ mutationFn: api.engineRefreshCircuits });
  return { start, stop, refresh };
}

export type ProxyOp = 'start' | 'stop' | 'restart' | 'delete';

export function useProxyOps() {
  const qc = useQueryClient();
  return useMutation<void, AppError, { op: ProxyOp; ids: string[] }>({
    mutationFn: ({ op, ids }) => {
      switch (op) {
        case 'start': return api.startProxies(ids);
        case 'stop': return api.stopProxies(ids);
        case 'restart': return api.restartProxies(ids);
        case 'delete': return api.deleteProxies(ids);
      }
    },
    onSuccess: (_d, v) => {
      if (v.op === 'delete') void qc.invalidateQueries({ queryKey: qk.proxies });
      void qc.invalidateQueries({ queryKey: qk.overview });
    },
  });
}

/** New identity (new exit IP) for specific endpoints or the whole pool. New IPs arrive through status events. */
export function useRotateIp() {
  return useMutation<RotateResult[], AppError, string[] | 'all'>({
    mutationFn: (ids) => (ids === 'all' ? api.rotateIpAll() : api.rotateIp(ids)),
  });
}

export function useSaveProxy() {
  const qc = useQueryClient();
  return useMutation<unknown, AppError, { config: ProxyConfig; isNew: boolean; secret?: { ref: string; value: string } }>({
    mutationFn: async ({ config, isNew, secret }) => {
      if (secret) await api.setProxySecret(secret.ref, secret.value);
      return isNew ? api.createProxy(config) : api.updateProxy(config);
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.proxies });
      void qc.invalidateQueries({ queryKey: qk.overview });
    },
  });
}

export function useUpsertGroup() {
  const qc = useQueryClient();
  return useMutation<GroupConfig, AppError, GroupConfig>({
    mutationFn: api.upsertGroup,
    onSuccess: () => void qc.invalidateQueries({ queryKey: qk.groups }),
  });
}

export function useDeleteGroup() {
  const qc = useQueryClient();
  return useMutation<void, AppError, string>({
    mutationFn: api.deleteGroup,
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.groups });
      void qc.invalidateQueries({ queryKey: qk.proxies });
    },
  });
}

export function useUpsertGeoProfile() {
  const qc = useQueryClient();
  return useMutation<GeoProfile, AppError, GeoProfile>({
    mutationFn: api.upsertGeoProfile,
    onSuccess: () => void qc.invalidateQueries({ queryKey: qk.geoProfiles }),
  });
}

export function useDeleteGeoProfile() {
  const qc = useQueryClient();
  return useMutation<void, AppError, string>({
    mutationFn: api.deleteGeoProfile,
    onSuccess: () => void qc.invalidateQueries({ queryKey: qk.geoProfiles }),
  });
}

/** Persists changed proxy configs one by one (the contract has no batch update); reports how many failed. */
export function useUpdateProxies() {
  const qc = useQueryClient();
  return useMutation<{ ok: number; failed: Array<{ name: string; error: AppError }> }, AppError, ProxyConfig[]>({
    mutationFn: async (configs) => {
      const failed: Array<{ name: string; error: AppError }> = [];
      let ok = 0;
      for (const c of configs) {
        try {
          await api.updateProxy(c);
          ok++;
        } catch (e) {
          failed.push({ name: c.name, error: toAppError(e) });
        }
      }
      return { ok, failed };
    },
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: qk.proxies });
      void qc.invalidateQueries({ queryKey: qk.overview });
    },
  });
}

export function useImportProfile() {
  const qc = useQueryClient();
  return useMutation<void, AppError, { text: string; format?: ProfileFormat }>({
    mutationFn: ({ text, format }) => api.importProfile(text, format),
    onSuccess: () => {
      for (const k of [qk.proxies, qk.groups, qk.geoProfiles, qk.settings, qk.overview]) void qc.invalidateQueries({ queryKey: k });
    },
  });
}

export function useSaveSettings() {
  const qc = useQueryClient();
  return useMutation<AppSettings, AppError, AppSettings>({
    mutationFn: api.setSettings,
    onSuccess: (s) => qc.setQueryData(qk.settings, s),
  });
}

/** Best-effort sync of a settings field to the backend; silently ignored if unavailable. */
export async function patchBackendSettings(patch: Partial<AppSettings>): Promise<void> {
  try {
    const cur = await api.getSettings();
    await api.setSettings({ ...cur, ...patch });
  } catch (e) {
    void toAppError(e);
  }
}

// ---- Whole-system mode ----

/**
 * Live system status from the store (hydrated by `system_status`, then `cirquora://system` events).
 * Returns null until the first snapshot. Pass a selector to subscribe to a slice only
 * (e.g. `useSystemStatus((s) => s?.state.state)`), which avoids re-renders on every tick.
 */
export function useSystemStatus(): SystemStatus | null;
export function useSystemStatus<T>(selector: (s: SystemStatus | null) => T): T;
export function useSystemStatus<T>(selector?: (s: SystemStatus | null) => T): T | SystemStatus | null {
  const q = useQuery<SystemStatus, AppError>({ queryKey: qk.systemStatus, queryFn: api.systemStatus, retry: false, staleTime: Infinity });
  const data = q.data;
  useEffect(() => {
    if (data) useSystemStore.getState().apply(data);
  }, [data]);
  return useSystemStore((s) => (selector ? selector(s.status) : s.status));
}

/** Helper status (installed / reachable / installer usable); refetched while `enabled`. */
export function useHelperStatus(enabled = true) {
  return useQuery<HelperStatus, AppError>({ queryKey: qk.helperStatus, queryFn: api.systemHelperStatus, enabled, retry: false, staleTime: 0 });
}

/** Install the helper through the OS authorization prompt (no arguments: the installer is fixed in the app bundle). */
export function useInstallHelper() {
  const qc = useQueryClient();
  return useMutation<HelperStatus, AppError, void>({
    mutationFn: () => api.systemInstallHelper(),
    onSuccess: (s) => qc.setQueryData(qk.helperStatus, s),
  });
}

export function useUninstallHelper() {
  const qc = useQueryClient();
  return useMutation<HelperStatus, AppError, void>({
    mutationFn: () => api.systemUninstallHelper(),
    onSuccess: (s) => qc.setQueryData(qk.helperStatus, s),
  });
}

/** Latest `cirquora://helper-install` progress event while `active`; reset to null when it turns inactive. */
export function useHelperProgress(active: boolean): HelperProgressEvent | null {
  const [p, setP] = useState<HelperProgressEvent | null>(null);
  useEffect(() => {
    if (!active) {
      setP(null);
      return;
    }
    let off: (() => void) | undefined;
    let dead = false;
    void subscribe<HelperProgressEvent>(SYSTEM_EVENTS.helper, setP).then((u) => (dead ? u() : (off = u)));
    return () => {
      dead = true;
      off?.();
    };
  }, [active]);
  return p;
}

/** Last `cirquora://system-blocked` event, or null. */
export const useSystemBlocked = () => useSystemStore((s) => s.blocked);

/** Saved system settings (`AppSettings.system`, via `system_settings_get`); never undefined once loaded. */
export function useSystemSettings() {
  return useQuery<SystemSettings, AppError>({
    queryKey: qk.systemSettings,
    queryFn: async () => normalizeSystemSettings(await api.systemSettingsGet()),
    retry: false,
  });
}

export { defaultSystemSettings };

/** Validates client-side first (same rules as the core), then saves; keeps `AppSettings` cache in sync. */
export function useSaveSystemSettings() {
  const qc = useQueryClient();
  return useMutation<SystemSettings, AppError, SystemSettings>({
    mutationFn: async (s) => {
      const errs = validateSystemSettings(s);
      if (errs[0]) throw { code: 'invalid_config', message: errs[0].message } satisfies AppError;
      return normalizeSystemSettings(await api.systemSettingsSet(s));
    },
    onSuccess: (s) => {
      qc.setQueryData(qk.systemSettings, s);
      qc.setQueryData<AppSettings>(qk.settings, (cur) => (cur ? { ...cur, system: s } : cur));
      // lanes_total / ip_protection_enabled in the status follow the saved settings.
      void qc.invalidateQueries({ queryKey: qk.systemStatus });
    },
  });
}

function useStatusMutation<V>(fn: (v: V) => Promise<SystemStatus>) {
  const qc = useQueryClient();
  return useMutation<SystemStatus, AppError, V>({
    mutationFn: fn,
    onSuccess: (s) => {
      useSystemStore.getState().apply(s);
      qc.setQueryData(qk.systemStatus, s);
    },
  });
}

/** Connect the chosen mode (default: the saved one). Rejects with `HelperMissingError` when the helper is absent. */
export const useSystemConnect = () => useStatusMutation<ConnectMode | undefined>((mode) => api.systemConnect(mode));
export const useSystemDisconnect = () => useStatusMutation<{ restoreNetwork?: boolean } | undefined>((v) => api.systemDisconnect(v?.restoreNetwork));
export const useRestoreNetwork = () => useStatusMutation<void>(() => api.systemRestore());
export const useSetProtection = () => useStatusMutation<boolean>((enabled) => api.systemSetProtection(enabled));
/** New identity for the given lanes (all when omitted). */
export const useRefreshLanes = () => useStatusMutation<number[] | undefined>((ids) => api.systemRefreshLanes(ids));
