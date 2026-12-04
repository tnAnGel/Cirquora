import { useMemo, useRef } from 'react';
import { useGroups } from '@/api/hooks';
import { useProxyStore } from '@/store/proxyStore';
import { useUiStore } from '@/store/uiStore';
import { matchesFilters, sortRows } from '@/lib/filters';
import type { ProxyRow, RowRef } from '@/lib/filters';

/** Joined, filtered and sorted rows. Row objects keep identity while (config, status) are unchanged. */
export function useProxyRows() {
  const order = useProxyStore((s) => s.order);
  const configs = useProxyStore((s) => s.configs);
  const statuses = useProxyStore((s) => s.statuses);
  const filters = useUiStore((s) => s.filters);
  const sort = useUiStore((s) => s.sort);
  const groups = useGroups().data;
  const cache = useRef(new Map<string, ProxyRow>());
  const refCache = useRef(new Map<string, RowRef>());
  const prevRefs = useRef<RowRef[]>([]);

  const groupNames = useMemo(() => new Map((groups ?? []).map((g) => [g.id, g.name])), [groups]);
  const groupName = useMemo(() => (id: string | null) => (id ? (groupNames.get(id) ?? '') : ''), [groupNames]);

  const all = useMemo(() => {
    const prev = cache.current;
    const next = new Map<string, ProxyRow>();
    const out: ProxyRow[] = [];
    for (const id of order) {
      const config = configs[id];
      const status = statuses[id];
      if (!config || !status) continue;
      const hit = prev.get(id);
      const row = hit && hit.config === config && hit.status === status ? hit : { id, config, status };
      next.set(id, row);
      out.push(row);
    }
    cache.current = next;
    return out;
  }, [order, configs, statuses]);

  const rows = useMemo(
    () => sortRows(all.filter((r) => matchesFilters(r, filters, groupName)), sort, groupName),
    [all, filters, sort, groupName],
  );

  // Structural sharing: the table only sees a new array when ids/configs/order changed, so a
  // status delta never rebuilds the table model. Rows read their live status from the store.
  const refs = useMemo(() => {
    const prev = prevRefs.current;
    if (prev.length === rows.length && rows.every((r, i) => prev[i]!.id === r.id && prev[i]!.config === r.config)) return prev;
    const next = new Map<string, RowRef>();
    const out = rows.map((r) => {
      const hit = refCache.current.get(r.id);
      const ref = hit && hit.config === r.config ? hit : { id: r.id, config: r.config };
      next.set(r.id, ref);
      return ref;
    });
    refCache.current = next;
    prevRefs.current = out;
    return out;
  }, [rows]);

  const countries = useMemo(() => {
    const s = new Set<string>();
    for (const r of all) if (r.status.exit?.country) s.add(r.status.exit.country);
    return [...s].sort();
  }, [all]);

  return { all, rows: refs, groupName, groups: groups ?? [], countries };
}
