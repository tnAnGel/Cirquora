import type { GroupConfig, ProxyConfig, ProxyEntry } from '@/api/types';
import { findPortConflict, validateName, validatePort } from './validation';

export const BATCH_MAX = 200;
export const BATCH_DEFAULT_PREFIX = 'Proxy';

export type BatchPortError = 'portInvalid' | 'portPrivileged' | 'portsOverflow';

export interface PortPlan {
  ports: number[];
  /** Ports between the first and last that were skipped because something already listens there. */
  skipped: number;
  error: BatchPortError | null;
}

type PortOwner = Pick<ProxyConfig, 'id' | 'name' | 'listen_ip' | 'listen_port'>;

/**
 * Allocate `count` ports sequentially from `start` on loopback, skipping ports already used by known
 * endpoints. Everything is decided up front so the user sees the range (and any overflow) before creating.
 */
export function planPorts(start: string | number, count: number, known: PortOwner[]): PortPlan {
  const bad = validatePort(start);
  if (bad === 'portInvalid' || bad === 'portPrivileged') return { ports: [], skipped: 0, error: bad };
  const used = new Set<number>();
  for (const o of known) used.add(o.listen_port);
  const taken = (p: number) => used.has(p) && findPortConflict({ id: '', listen_ip: '127.0.0.1', listen_port: p }, known as PortOwner[]) !== null;
  const ports: number[] = [];
  let skipped = 0;
  for (let p = Number(start); ports.length < count; p++) {
    if (p > 65535) return { ports, skipped, error: 'portsOverflow' };
    if (taken(p)) {
      skipped++;
      continue;
    }
    ports.push(p);
  }
  return { ports, skipped, error: null };
}

/** `Proxy 1`, `Proxy 2`, ... (the prefix is trimmed; names must fit the core's name limit). */
export function batchNames(prefix: string, count: number): string[] {
  const p = prefix.trim();
  return Array.from({ length: count }, (_, i) => `${p} ${i + 1}`);
}

export type BatchCountError = 'countInvalid' | 'countLimit';

/** `room` = how many endpoints may still be added under `limits.max_endpoints`. */
export function validateCount(count: number, room: number): BatchCountError | null {
  if (!Number.isInteger(count) || count < 1 || count > BATCH_MAX) return 'countInvalid';
  if (count > room) return 'countLimit';
  return null;
}

export const batchRoom = (maxEndpoints: number | undefined, existing: number) =>
  Math.max(0, Math.min(BATCH_MAX, (maxEndpoints ?? Infinity) - existing));

export function validatePrefix(prefix: string, count: number) {
  // The longest generated name is the prefix + " " + count; validate that one against the shared name rules.
  return validateName(`${prefix.trim()} ${count}`) ?? (prefix.trim() ? null : 'nameRequired');
}

export interface BatchResult {
  /** Ids (as returned by the backend) of everything that was created, in order. */
  created: string[];
  total: number;
  cancelled: boolean;
  failure: { index: number; name: string; error: string } | null;
  /** Set when a *new* group was created for this run. */
  newGroup: GroupConfig | null;
}

export interface BatchDeps {
  createProxy: (c: ProxyConfig) => Promise<ProxyEntry | undefined>;
  upsertGroup: (g: GroupConfig) => Promise<GroupConfig | undefined>;
}

/**
 * Create endpoints strictly one after another. Stops at the first failure (the reason is returned, nothing is
 * rolled back) and between items when `signal` is aborted. Never reports success for items that were not created.
 */
export async function runBatch(
  items: ProxyConfig[],
  deps: BatchDeps,
  opts: { signal?: AbortSignal; newGroup?: GroupConfig | null; onProgress?: (done: number, total: number) => void } = {},
): Promise<BatchResult> {
  const result: BatchResult = { created: [], total: items.length, cancelled: false, failure: null, newGroup: null };
  let group = opts.newGroup ?? null;
  if (group) {
    try {
      const saved = await deps.upsertGroup(group);
      group = saved ?? group;
      result.newGroup = group;
    } catch (e) {
      result.failure = { index: -1, name: group.name, error: errMsg(e) };
      return result;
    }
  }
  opts.onProgress?.(0, items.length);
  for (let i = 0; i < items.length; i++) {
    if (opts.signal?.aborted) {
      result.cancelled = true;
      return result;
    }
    const item = group ? { ...items[i]!, group: group.id } : items[i]!;
    try {
      const entry = await deps.createProxy(item);
      result.created.push(entry?.config?.id ?? item.id);
    } catch (e) {
      result.failure = { index: i, name: item.name, error: errMsg(e) };
      return result;
    }
    opts.onProgress?.(i + 1, items.length);
  }
  return result;
}

function errMsg(e: unknown): string {
  return (e as { message?: string } | null)?.message ?? String(e);
}
