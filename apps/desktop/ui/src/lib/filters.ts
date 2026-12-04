import type { ProxyConfig, ProxyStatus } from '@/api/types';
import type { Filters, SortState } from '@/store/uiStore';
import { isProblem, isServing, statusRank } from './status';
import { formatEndpoint } from './format';

export interface ProxyRow {
  id: string;
  config: ProxyConfig;
  status: ProxyStatus;
}

/** Stable handle used by the table; live status is read per-row from the store. */
export interface RowRef {
  id: string;
  config: ProxyConfig;
}

export function matchesFilters(
  row: ProxyRow,
  f: Filters,
  groupName: (id: string | null) => string,
): boolean {
  const { config: c, status: s } = row;
  if (f.status === 'running' && !isServing(s.state)) return false;
  if (f.status === 'problem' && !isProblem(s.state)) return false;
  if (f.status === 'stopped' && s.state !== 'stopped' && s.state !== 'stopping') return false;
  if (f.country && (s.exit?.country ?? '') !== f.country) return false;
  if (f.group === '__none' ? c.group !== null : f.group && c.group !== f.group) return false;
  const q = f.search.trim().toLowerCase();
  if (q) {
    const hay = [
      c.name,
      formatEndpoint(c.listen_ip, c.listen_port),
      String(c.listen_port),
      groupName(c.group),
      s.exit?.ip ?? '',
      s.exit?.country ?? '',
    ]
      .join(' ')
      .toLowerCase();
    if (!hay.includes(q)) return false;
  }
  return true;
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
const cmpStr = (a: string, b: string) => collator.compare(a, b);
/** Nulls always sort last regardless of direction. */
function cmpNullable(a: number | string | null | undefined, b: number | string | null | undefined, dir: number) {
  const an = a == null || a === '';
  const bn = b == null || b === '';
  if (an && bn) return 0;
  if (an) return 1;
  if (bn) return -1;
  const r = typeof a === 'string' || typeof b === 'string' ? cmpStr(String(a), String(b)) : (a as number) - (b as number);
  return r * dir;
}

function ipNum(ip: string | null | undefined): string | null {
  if (!ip) return null;
  return ip.includes('.') ? ip.split('.').map((p) => p.padStart(3, '0')).join('.') : ip;
}

export function sortRows(
  rows: ProxyRow[],
  sort: SortState,
  groupName: (id: string | null) => string,
): ProxyRow[] {
  const dir = sort.dir === 'asc' ? 1 : -1;
  const out = rows.slice();
  out.sort((a, b) => {
    let r = 0;
    switch (sort.key) {
      case 'status':
        r = (statusRank(a.status.state) - statusRank(b.status.state)) * dir;
        break;
      case 'name':
        r = cmpStr(a.config.name, b.config.name) * dir;
        break;
      case 'group':
        r = cmpNullable(a.config.group ? groupName(a.config.group) : null, b.config.group ? groupName(b.config.group) : null, dir);
        break;
      case 'country':
        r = cmpNullable(a.status.exit?.country, b.status.exit?.country, dir);
        break;
      case 'endpoint':
        r = (a.config.listen_port - b.config.listen_port) * dir;
        break;
      case 'exit_ip':
        r = cmpNullable(ipNum(a.status.exit?.ip), ipNum(b.status.exit?.ip), dir);
        break;
      case 'latency':
        r = cmpNullable(a.status.latency_ms, b.status.latency_ms, dir);
        break;
      case 'uptime':
        r = (a.status.uptime_secs - b.status.uptime_secs) * dir;
        break;
    }
    return r !== 0 ? r : a.config.listen_port - b.config.listen_port;
  });
  return out;
}

export function countOf(rows: ProxyRow[]) {
  let running = 0;
  let problem = 0;
  let conns = 0;
  for (const r of rows) {
    if (isServing(r.status.state)) running++;
    if (isProblem(r.status.state)) problem++;
    conns += r.status.active_connections;
  }
  return { running, problem, total: rows.length, conns };
}
