import { useCallback, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { useProxyOps, useRotateIp } from '@/api/hooks';
import type { HealthState } from '@/api/types';
import type { ProxyOp } from '@/api/hooks';
import { useProxyStore } from '@/store/proxyStore';
import { toast } from '@/store/toastStore';
import { askConfirm } from '@/store/confirmStore';
import { useUiStore } from '@/store/uiStore';
import { canStart, canStop, isServing } from './status';
import { summarizeRotation } from './rotation';

/** Proxy lifecycle operations with honest error toasts and confirmation for destructive ones. */
export function useProxyActions() {
  const { t } = useTranslation();
  const ops = useProxyOps();
  const mutateAsync = ops.mutateAsync;
  const rotateAsync = useRotateIp().mutateAsync;

  const run = useCallback(
    async (op: ProxyOp, ids: string[]) => {
      if (ids.length === 0) return;
      try {
        await mutateAsync({ op, ids });
        if (op === 'delete') {
          const ui = useUiStore.getState();
          const rest = Object.keys(ui.selected).filter((i) => !ids.includes(i));
          ui.setSelection(rest, ui.activeId && ids.includes(ui.activeId) ? null : ui.activeId);
          toast.success(t('proxies.deleted'));
        }
      } catch (e) {
        const err = e as { message?: string };
        toast.error(t('proxies.opFailed'), err.message);
      }
    },
    [mutateAsync, t],
  );

  const idsWhere = useCallback((pred: (s: HealthState) => boolean, only?: string[]) => {
    const { statuses, order } = useProxyStore.getState();
    return (only ?? order).filter((id) => statuses[id] && pred(statuses[id].state));
  }, []);

  /** "New IP": serving endpoints only; one honest toast for the whole batch. */
  const rotate = useCallback(
    async (ids: string[] | 'all') => {
      const { statuses, order } = useProxyStore.getState();
      const pool = ids === 'all' ? order : ids;
      const target = pool.filter((id) => statuses[id] && isServing(statuses[id].state));
      if (target.length === 0) {
        toast.info(t('proxies.rotate.none'));
        return;
      }
      try {
        const res = await rotateAsync(ids === 'all' ? 'all' : target);
        const s = summarizeRotation(res);
        if (res.length === 1 && res[0]!.ok) {
          const r = res[0]!;
          toast.success(t('proxies.rotate.one', { ip: r.new_ip ?? '?' }), r.unique === false ? t('proxies.rotate.dupNote') : undefined);
        } else if (s.failed > 0) {
          toast.error(t('proxies.rotate.partial', { ok: s.ok, total: res.length }), s.firstError ?? undefined);
        } else if (s.pending > 0) {
          toast.info(t('proxies.rotate.pending', { count: s.pending }));
        } else {
          toast.success(t('proxies.rotate.many', { count: s.ok }), s.duplicate > 0 ? t('proxies.rotate.dupCount', { count: s.duplicate }) : undefined);
        }
      } catch (e) {
        toast.error(t('proxies.rotate.failed'), (e as { message?: string }).message);
      }
    },
    [rotateAsync, t],
  );

  return useMemo(() => ({
    rotate,
    start: (ids: string[]) => run('start', idsWhere(canStart, ids)),
    restart: (ids: string[]) => run('restart', ids),
    stop: (ids: string[], opts?: { confirm?: boolean; all?: boolean }) => {
      const target = idsWhere(canStop, ids);
      if (target.length === 0) return;
      if (opts?.confirm) {
        askConfirm({
          title: opts.all ? t('proxies.stopAllConfirm') : t('proxies.stopSelectedConfirm', { count: target.length }),
          body: t('proxies.stopBody'),
          confirmLabel: t('proxies.stop'),
          run: () => run('stop', target),
        });
      } else void run('stop', target);
    },
    startAll: () => run('start', idsWhere(canStart)),
    stopAll: () => {
      const target = idsWhere(canStop);
      if (target.length === 0) return;
      askConfirm({
        title: t('proxies.stopAllConfirm'),
        body: t('proxies.stopBody'),
        confirmLabel: t('proxies.stopAll'),
        run: () => run('stop', target),
      });
    },
    remove: (ids: string[], name?: string) => {
      if (ids.length === 0) return;
      askConfirm({
        title: ids.length === 1 && name ? t('proxies.deleteNamed', { name }) : t('proxies.deleteTitle', { count: ids.length }),
        body: t('proxies.deleteBody'),
        confirmLabel: t('common.delete'),
        destructive: true,
        run: () => run('delete', ids),
      });
    },
  }), [run, idsWhere, rotate, t]);
}
