import { useShallow } from 'zustand/react/shallow';
import { useEngine, useOverview } from '@/api/hooks';
import { useProxyStore } from '@/store/proxyStore';
import type { Tone } from './status';
import { engineTone, isProblem, isServing } from './status';
import { useTranslation } from 'react-i18next';

/** Live counters derived from the status store (falls back to the overview poll until loaded). */
export function useLiveCounts() {
  const overview = useOverview().data;
  const live = useProxyStore(
    useShallow((s) => {
      if (!s.loaded) return null;
      let running = 0;
      let problem = 0;
      let conns = 0;
      for (const id of s.order) {
        const st = s.statuses[id];
        if (!st) continue;
        if (isServing(st.state)) running++;
        if (isProblem(st.state)) problem++;
        conns += st.active_connections;
      }
      return { running, problem, total: s.order.length, conns };
    }),
  );
  return {
    running: live?.running ?? overview?.running ?? 0,
    problem: live?.problem ?? overview?.problem ?? 0,
    total: live?.total ?? overview?.total ?? 0,
    conns: live?.conns ?? overview?.active_connections ?? 0,
    rateIn: overview?.rate_in_bps ?? 0,
    rateOut: overview?.rate_out_bps ?? 0,
    known: !!live || !!overview,
  };
}

export function useEngineView(): { tone: Tone; label: string; state: string; ready: boolean; error?: string } {
  const { t } = useTranslation();
  const q = useEngine();
  const e = q.data;
  if (!e) {
    return { tone: 'idle', label: q.isError ? t('engine.unavailable') : t('common.loading'), state: q.isError ? 'unavailable' : 'loading', ready: false };
  }
  const label =
    e.state === 'bootstrapping' ? t('engine.bootstrapping', { percent: e.percent }) : t(`engine.${e.state}`);
  return { tone: engineTone(e), label, state: e.state, ready: e.state === 'ready', error: e.state === 'failed' ? e.reason : undefined };
}
