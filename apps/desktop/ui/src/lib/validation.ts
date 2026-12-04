import type { ProxyConfig } from '@/api/types';

/**
 * Client-side mirror of `cirquora-core::validate` for instant feedback. The backend
 * remains authoritative; every error key here is an i18n key under `validation.*`.
 */

export type ValidationKey =
  | 'nameRequired'
  | 'nameTooLong'
  | 'nameControl'
  | 'portInvalid'
  | 'portPrivileged'
  | 'portInUse'
  | 'ipInvalid'
  | 'externalNeedsOptIn'
  | 'externalNeedsAuth'
  | 'geoOverlap'
  | 'ackRequired'
  | 'groupNameTaken'
  | 'profileNameTaken'
  | 'policyEmpty';

export const MAX_NAME = 64;

export function validateName(name: string): ValidationKey | null {
  const t = name.trim();
  if (!t) return 'nameRequired';
  if ([...name].length > MAX_NAME) return 'nameTooLong';
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f-\u009f]/.test(name)) return 'nameControl';
  return null;
}

export function validatePort(raw: string | number): ValidationKey | null {
  const s = String(raw).trim();
  if (!/^\d+$/.test(s)) return 'portInvalid';
  const n = Number(s);
  if (n < 1 || n > 65535) return 'portInvalid';
  if (n < 1024) return 'portPrivileged';
  return null;
}

export function isIPv4(s: string): boolean {
  const p = s.split('.');
  return p.length === 4 && p.every((x) => /^\d{1,3}$/.test(x) && Number(x) <= 255);
}
export function isIPv6(s: string): boolean {
  if (!s.includes(':') || !/^[0-9a-fA-F:.]+$/.test(s)) return false;
  if ((s.match(/::/g) ?? []).length > 1) return false;
  const groups = s.split(':');
  return groups.length >= 3 && groups.length <= 8 && groups.every((g) => g === '' || /^[0-9a-fA-F]{1,4}$/.test(g) || isIPv4(g));
}
export const isIp = (s: string) => isIPv4(s) || isIPv6(s);

export function isLoopback(ip: string): boolean {
  return ip === '::1' || (isIPv4(ip) && ip.startsWith('127.'));
}
export function isUnspecified(ip: string): boolean {
  return ip === '0.0.0.0' || ip === '::';
}

/** Same rule as Rust `check_port_conflicts`: equal ip, or either side is a wildcard bind. */
export function findPortConflict(
  candidate: Pick<ProxyConfig, 'id' | 'listen_ip' | 'listen_port'>,
  others: Pick<ProxyConfig, 'id' | 'name' | 'listen_ip' | 'listen_port'>[],
): string | null {
  for (const o of others) {
    if (o.id === candidate.id) continue;
    if (
      o.listen_port === candidate.listen_port &&
      (o.listen_ip === candidate.listen_ip || isUnspecified(o.listen_ip) || isUnspecified(candidate.listen_ip))
    ) {
      return o.name;
    }
  }
  return null;
}

export interface ProxyDraft {
  name: string;
  port: string;
  listenIp: string;
  allowExternal: boolean;
  authUser: string;
  authSecret: string;
  externalAck: boolean;
  allow: string[];
  exclude: string[];
}

export type DraftErrors = Partial<Record<'name' | 'port' | 'listenIp' | 'auth' | 'ack' | 'geo', ValidationKey>> & {
  portConflictWith?: string;
};

export function validateDraft(
  d: ProxyDraft,
  id: string,
  others: Pick<ProxyConfig, 'id' | 'name' | 'listen_ip' | 'listen_port'>[],
  opts: { hasExistingSecret?: boolean } = {},
): DraftErrors {
  const e: DraftErrors = {};
  const n = validateName(d.name);
  if (n) e.name = n;
  const p = validatePort(d.port);
  if (p) e.port = p;
  const ip = d.listenIp.trim();
  if (!isIp(ip)) e.listenIp = 'ipInvalid';
  else if (!isLoopback(ip) && !d.allowExternal) e.listenIp = 'externalNeedsOptIn';
  if (!e.port && !e.listenIp) {
    const c = findPortConflict({ id, listen_ip: ip, listen_port: Number(d.port) }, others);
    if (c) {
      e.port = 'portInUse';
      e.portConflictWith = c;
    }
  }
  if (d.allowExternal) {
    if (!d.authUser.trim() || (!d.authSecret && !opts.hasExistingSecret)) e.auth = 'externalNeedsAuth';
    if (!d.externalAck) e.ack = 'ackRequired';
  }
  if (d.allow.some((c) => d.exclude.includes(c))) e.geo = 'geoOverlap';
  return e;
}

export const hasErrors = (e: DraftErrors) => Object.keys(e).some((k) => k !== 'portConflictWith');
