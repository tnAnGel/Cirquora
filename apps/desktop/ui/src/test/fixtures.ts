import type { ProxyConfig, ProxyStatus } from '@/api/types';

export function cfg(id: string, over: Partial<ProxyConfig> = {}): ProxyConfig {
  return {
    id,
    name: `Proxy ${id}`,
    group: null,
    listen_ip: '127.0.0.1',
    listen_port: 9000 + Number(id.replace(/\D/g, '') || 0),
    protocol: 'socks5',
    overrides: {},
    allow_external: false,
    auth: null,
    auto_start: false,
    unique_exit: true,
    rotation: null,
    ...over,
  };
}

export function st(id: string, over: Partial<ProxyStatus> = {}): ProxyStatus {
  return {
    id,
    state: 'healthy',
    exit: { ip: '1.2.3.4', country: 'NL' },
    latency_ms: 100,
    uptime_secs: 60,
    active_connections: 1,
    bytes_in: 10,
    bytes_out: 5,
    last_error: null,
    last_check: 1,
    ip_changed_at: null,
    exit_unique: null,
    ...over,
  };
}
