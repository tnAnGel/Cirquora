import type { ActivityEvent, LogLevel } from '@/api/types';

export const LEVELS: LogLevel[] = ['debug', 'info', 'warn', 'error'];
export const LEVEL_RANK: Record<LogLevel, number> = { debug: 0, info: 1, warn: 2, error: 3 };
export const KNOWN_COMPONENTS = ['engine', 'proxy', 'health', 'geo', 'storage', 'api'];

export interface ActivityFilter {
  /** Minimum level (same semantics as the backend's `activity_query`). */
  level: LogLevel | '';
  component: string;
  search: string;
}

/**
 * Defence in depth: the core never logs secrets or traffic, but anything that looks like a credential is masked
 * before it reaches the screen, the clipboard or an export.
 */
const SENSITIVE: Array<[RegExp, string]> = [
  [/\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{8,}/g, '$1 [redacted]'],
  [/\b(password|passwd|pwd|secret|token|api[_-]?key|authorization|auth)\b(\s*[=:]\s*)("[^"]*"|'[^']*'|\S+)/gi, '$1$2[redacted]'],
  [/\b([a-z][a-z0-9+.-]*:\/\/)[^\s/:@]+:[^\s/@]+@/gi, '$1[redacted]@'],
];
export function redact(text: string): string {
  let out = text;
  for (const [re, rep] of SENSITIVE) out = out.replace(re, rep);
  return out;
}

export function matchesActivity(e: ActivityEvent, f: ActivityFilter): boolean {
  if (f.level && LEVEL_RANK[e.level] < LEVEL_RANK[f.level]) return false;
  if (f.component && e.component !== f.component) return false;
  const q = f.search.trim().toLowerCase();
  if (q && !`${e.message} ${e.component} ${e.proxy ?? ''}`.toLowerCase().includes(q)) return false;
  return true;
}

export const eventKey = (e: ActivityEvent) => `${e.ts_ms}|${e.component}|${e.proxy ?? ''}|${e.message}`;

/** Merge any number of event lists, de-duplicate, apply the filter and return chronological order (oldest first). */
export function mergeEvents(lists: ActivityEvent[][], f: ActivityFilter, cap = 5000): ActivityEvent[] {
  const seen = new Set<string>();
  const out: ActivityEvent[] = [];
  for (const list of lists) {
    for (const e of list) {
      const k = eventKey(e);
      if (seen.has(k) || !matchesActivity(e, f)) continue;
      seen.add(k);
      out.push(e);
    }
  }
  out.sort((a, b) => a.ts_ms - b.ts_ms);
  return out.length > cap ? out.slice(out.length - cap) : out;
}

export function formatTimestamp(tsMs: number): string {
  const d = new Date(tsMs);
  const p = (n: number, w = 2) => String(n).padStart(w, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(d.getMilliseconds(), 3)}`;
}

/** Plain-text single-line form used for copy. Always redacted. */
export function eventToText(e: ActivityEvent, proxyName?: string): string {
  const who = e.proxy ? ` (${proxyName ?? e.proxy})` : '';
  return `${formatTimestamp(e.ts_ms)} ${e.level.toUpperCase().padEnd(5)} [${e.component}]${who} ${redact(e.message)}`;
}

export function diagnosticsFileName(now = new Date()): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `cirquora-diagnostics-${now.getFullYear()}${p(now.getMonth() + 1)}${p(now.getDate())}-${p(now.getHours())}${p(now.getMinutes())}.json`;
}
