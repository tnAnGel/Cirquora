import type { ProxyConfig } from '@/api/types';

/** Plain-text pool formats for other software: `socks5://127.0.0.1:9050` or `127.0.0.1:9050`. */
export type PoolFormat = 'url' | 'hostport';

/** Address other software on this machine connects to (a wildcard bind is reached via loopback). */
export function connectHost(ip: string): string {
  const host = ip === '0.0.0.0' ? '127.0.0.1' : ip === '::' ? '::1' : ip;
  return host.includes(':') ? `[${host}]` : host;
}

export function poolLine(c: ProxyConfig, format: PoolFormat): string {
  const addr = `${connectHost(c.listen_ip)}:${c.listen_port}`;
  if (format === 'hostport') return addr;
  return `${c.protocol === 'socks5' ? 'socks5' : 'http'}://${addr}`;
}

/** One line per endpoint, ordered by port (stable, predictable for scripts). */
export function poolText(configs: ProxyConfig[], format: PoolFormat): string {
  const sorted = [...configs].sort((a, b) => a.listen_port - b.listen_port || a.name.localeCompare(b.name));
  return sorted.length ? sorted.map((c) => poolLine(c, format)).join('\n') + '\n' : '';
}

/** Endpoints whose connection needs credentials that are not part of the export. */
export const needsAuth = (configs: ProxyConfig[]): number => configs.filter((c) => !!c.auth).length;

/** The endpoint shown in examples: lowest port, so the choice is predictable. */
export function primaryEndpoint(configs: ProxyConfig[]): ProxyConfig | null {
  return [...configs].sort((a, b) => a.listen_port - b.listen_port || a.name.localeCompare(b.name))[0] ?? null;
}
