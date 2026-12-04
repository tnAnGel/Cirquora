import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { toast } from '@/store/toastStore';
import { useSystemStore } from '@/store/systemStore';
import { ConfirmDialog } from '@/components/ui';
import { isServing } from '@/lib/status';
import { useSettingsIntent } from '@/components/shell/settingsIntent';
import { HomeView } from './HomeView';
import { HelperDialog } from './HelperDialog';
import { median } from './model';
import type { PoolSummary } from './model';
import type { StatData } from './StatCards';
import { HELPER_MISSING_CODE, isHelperMissing, isRequiresService, useHelperProgress, useHelperStatus, useInstallHelper, useProxyOps, useRefreshLanes, useRestoreNetwork, useRotateIp, useSetProtection, useSystemConnect, useSystemDisconnect, useSystemSettings, useSystemStatus } from './sys';
import type { ConnectMode } from './sys';

/** Pool numbers for the stat cards and the pool phase, from the live proxy store (Proxy-pool mode). */
function usePoolStats(): { stats: StatData; summary: PoolSummary } {
  const order = useProxyStore((s) => s.order);
  const statuses = useProxyStore((s) => s.statuses);
  return useMemo(() => {
    let alive = 0;
    let desired = 0;
    let failed = 0;
    let reason: string | null = null;
    const countries = new Set<string>();
    const lat: number[] = [];
    for (const id of order) {
      const st = statuses[id];
      if (!st) continue;
      // wanted running = anything but stopped / stopping (a stopped proxy is never revived by auto-recover)
      if (st.state !== 'stopped' && st.state !== 'stopping') desired++;
      if (st.state === 'failed') {
        failed++;
        reason ??= st.last_error;
      }
      if (!isServing(st.state)) continue;
      alive++;
      if (st.exit?.country) countries.add(st.exit.country);
      if (st.latency_ms != null) lat.push(st.latency_ms);
    }
    return {
      stats: { alive, total: order.length, countries: [...countries].sort(), latencyMs: median(lat), idle: false },
      summary: { total: order.length, desired, serving: alive, failed, reason },
    };
  }, [order, statuses]);
}

export function HomeScreen() {
  const { t } = useTranslation();
  const status = useSystemStatus() ?? undefined;
  const settings = useSystemSettings().data;
  const connect = useSystemConnect();
  const disconnect = useSystemDisconnect();
  const protection = useSetProtection();
  const refresh = useRefreshLanes();
  const restore = useRestoreNetwork();
  const install = useInstallHelper();
  const { stats: pool, summary: poolSummary } = usePoolStats();
  const proxyOps = useProxyOps();
  const rotate = useRotateIp();
  const poolOrder = useProxyStore((st) => st.order);
  const setScreen = useUiStore((s) => s.setScreen);
  const requestSection = useSettingsIntent((s) => s.request);
  const [helperOpen, setHelperOpen] = useState(false);
  // The embedded manager refused whole-system mode (`requires_service`): the dialog then offers the background service.
  const [serviceNeeded, setServiceNeeded] = useState(false);
  const [newIp, setNewIp] = useState<number | null>(null);
  const [lastMode, setLastMode] = useState<ConnectMode | undefined>();
  const [dismissed, setDismissed] = useState(false);
  const [confirmOff, setConfirmOff] = useState(false);
  const trayRequest = useSystemStore((s) => s.trayRequest);

  // Requests from the tray menu: it cannot ask or explain by itself.
  useEffect(() => {
    if (!trayRequest) return;
    useSystemStore.getState().setTrayRequest(null);
    if (trayRequest === 'confirm_protection_off') setConfirmOff(true);
    else {
      setDismissed(false);
      setHelperOpen(true);
    }
  }, [trayRequest]);

  // Proxy-pool mode is the proxies themselves (the whole-system controller is idle then, and with the background
  // service installed `system_*` goes to a different process that does not own them), so Connect / Disconnect /
  // Refresh act on the proxy store's ids through the proxy API.
  const poolConnect = () => {
    if (poolOrder.length === 0) {
      toast.error(t('home.toast.noProxies'), t('home.toast.noProxiesDetail'));
      return;
    }
    proxyOps.mutate({ op: 'start', ids: [...poolOrder] }, { onError: (e) => toast.error(t('home.toast.connectFailed'), e.message) });
  };
  const doConnect = (mode: ConnectMode) => {
    if (mode === 'proxy_pool') return poolConnect();
    setLastMode(mode);
    setDismissed(false);
    connect.mutate(
      mode,
      {
        onSuccess: () => setHelperOpen(false),
        onError: (e) => {
          if (isRequiresService(e)) {
            setServiceNeeded(true);
            setHelperOpen(true);
          } else if (isHelperMissing(e)) {
            setServiceNeeded(false);
            setHelperOpen(true);
          } else toast.error(t('home.toast.connectFailed'), e.message);
        },
      },
    );
  };

  const failedReason = status?.state.state === 'failed' ? status.state.reason : null;
  // The backend may also report a missing helper as the failure reason of the state machine.
  const helperFromState = failedReason === HELPER_MISSING_CODE;

  // Install the helper (OS authorization prompt), then connect again.
  const installHelper = () => {
    const mode = lastMode ?? status?.mode ?? settings?.mode ?? 'whole_system';
    install.mutate(undefined, {
      onSuccess: () => doConnect(mode),
    });
  };
  const helperOpen2 = helperOpen || (helperFromState && !dismissed);
  const helperStatus = useHelperStatus(helperOpen2);
  const progress = useHelperProgress(install.isPending);


  return (
    <>
      <HomeView
        status={status}
        initialMode={status?.mode ?? settings?.mode ?? 'whole_system'}
        protectionFallback={settings?.ip_protection ?? true}
        pool={pool}
        poolSummary={poolSummary}
        pending={{
          connect: connect.isPending || (proxyOps.isPending && proxyOps.variables?.op === 'start'),
          disconnect: disconnect.isPending || (proxyOps.isPending && proxyOps.variables?.op === 'stop'), protection: protection.isPending,
          refresh: (refresh.isPending && newIp == null) || rotate.isPending,
          restore: restore.isPending,
        }}
        newIpPending={newIp}
        onConnect={doConnect}
        onDisconnect={(mode) =>
          mode === 'proxy_pool'
            ? proxyOps.mutate({ op: 'stop', ids: [...poolOrder] }, { onError: (e) => toast.error(t('home.toast.disconnectFailed'), e.message) })
            : disconnect.mutate(undefined, { onError: (e) => toast.error(t('home.toast.disconnectFailed'), e.message) })
        }
        onProtection={(on) =>
          protection.mutate(on, {
            onError: (e) => toast.error(t('home.toast.protectionFailed'), e.message),
          })
        }
        onRefresh={(mode) => {
          const cb = {
            onSuccess: () => toast.success(t('home.toast.refreshed')),
            onError: (e: { message: string }) => toast.error(t('home.toast.refreshFailed'), e.message),
          };
          // pool: a new identity (exit IP) for every proxy; the proxies' own status events deliver the new IPs
          if (mode === 'proxy_pool') rotate.mutate('all', cb);
          else refresh.mutate(undefined, cb);
        }}
        onNewIp={(id) => {
          setNewIp(id);
          refresh.mutate([id], {
            onSuccess: () => setNewIp(null),
            onError: (e) => {
              setNewIp(null);
              toast.error(t('home.toast.refreshFailed'), e.message);
            },
          });
        }}
        onRestore={() =>
          restore.mutate(undefined, {
            onSuccess: () => toast.success(t('home.toast.restored')),
            onError: (e) => toast.error(t('home.toast.restoreFailed'), e.message),
          })
        }
        onOpenSettings={() => {
          requestSection('system');
          setScreen('settings');
        }}
        onOpenSystem={() => setScreen('system')}
        onOpenProxies={() => setScreen('proxies')}
      />
      <HelperDialog
        open={helperOpen2}
        onOpenChange={(o) => {
          setHelperOpen(o);
          if (!o) {
            setDismissed(true);
            install.reset();
          }
        }}
        busy={install.isPending || connect.isPending}
        progress={progress}
        error={install.error ?? null}
        variant={serviceNeeded ? 'service' : 'helper'}
        problem={
          helperStatus.data?.needs_machine_install
            ? 'machine_install_required'
            : helperStatus.data && !helperStatus.data.installer_ready
              ? (helperStatus.data.installer_problem ?? 'installer_missing')
              : null
        }
        onInstall={installHelper}
      />
      <ConfirmDialog
        open={confirmOff}
        onOpenChange={setConfirmOff}
        title={t('home.protection.confirmTitle')}
        body={t('home.protection.confirmBody')}
        confirmLabel={t('home.protection.confirmOff')}
        destructive
        onConfirm={() => {
          setConfirmOff(false);
          protection.mutate(false, { onError: (e) => toast.error(t('home.toast.protectionFailed'), e.message) });
        }}
      />
    </>
  );
}
