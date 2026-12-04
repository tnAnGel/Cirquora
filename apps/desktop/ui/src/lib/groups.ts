import type { GroupConfig, ProxyConfig, ProxyStatus } from '@/api/types';
import { isProblem, isServing } from './status';

export interface GroupSummary {
  id: string | null;
  name: string;
  total: number;
  running: number;
  problem: number;
}

/** Per-group counts. Ungrouped proxies are reported under id `null`; groups are listed even when empty. */
export function summarizeGroups(
  groups: GroupConfig[],
  order: string[],
  configs: Record<string, ProxyConfig>,
  statuses: Record<string, ProxyStatus>,
): { groups: GroupSummary[]; ungrouped: GroupSummary } {
  const by = new Map<string | null, GroupSummary>();
  const mk = (id: string | null, name: string): GroupSummary => ({ id, name, total: 0, running: 0, problem: 0 });
  for (const g of groups) by.set(g.id, mk(g.id, g.name));
  const ungrouped = mk(null, '');
  for (const id of order) {
    const c = configs[id];
    if (!c) continue;
    const s = c.group ? by.get(c.group) : ungrouped;
    const target = s ?? ungrouped;
    target.total++;
    const st = statuses[id];
    if (st && isServing(st.state)) target.running++;
    if (st && isProblem(st.state)) target.problem++;
  }
  return { groups: groups.map((g) => by.get(g.id)!), ungrouped };
}

export function groupTone(s: GroupSummary): 'ok' | 'warn' | 'danger' | 'idle' {
  if (s.total === 0 || s.running === 0) return s.problem > 0 ? 'danger' : 'idle';
  if (s.problem > 0) return 'warn';
  return s.running === s.total ? 'ok' : 'warn';
}

export type GroupNameError = 'nameRequired' | 'nameTooLong' | 'nameControl' | 'groupNameTaken';

export function groupNameTaken(name: string, groups: GroupConfig[], exceptId?: string): boolean {
  const n = name.trim().toLowerCase();
  return groups.some((g) => g.id !== exceptId && g.name.trim().toLowerCase() === n);
}

/** Members whose group differs from `target` get re-assigned; others are untouched. */
export function assignToGroup(configs: ProxyConfig[], ids: string[], target: string | null): ProxyConfig[] {
  const want = new Set(ids);
  return configs.filter((c) => want.has(c.id) && c.group !== target).map((c) => ({ ...c, group: target }));
}
