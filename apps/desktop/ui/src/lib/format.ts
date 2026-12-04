export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n < 0) return '–';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${i === 0 || v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

/** Backend reports bytes per second. */
export function formatRate(bytesPerSec: number): string {
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatUptime(secs: number): string {
  if (!secs || secs < 1) return '–';
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = Math.floor(secs % 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s}s`;
  return `${s}s`;
}

export function formatClock(tsMs: number): string {
  const d = new Date(tsMs);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

export function formatAgo(unixSecs: number, nowMs = Date.now()): string {
  const diff = Math.max(0, Math.round(nowMs / 1000 - unixSecs));
  if (diff < 5) return 'now';
  if (diff < 60) return `${diff}s`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

export type LatencyTone = 'good' | 'fair' | 'poor' | 'none';
/** Colour is purely meaningful: 0–350 ms good, 351–800 ms acceptable, above 800 ms unacceptable. */
export function latencyTone(ms: number | null | undefined): LatencyTone {
  if (ms == null) return 'none';
  if (ms <= 350) return 'good';
  if (ms <= 800) return 'fair';
  return 'poor';
}

const names = new Map<string, Intl.DisplayNames>();
export function countryName(code: string, lang = 'en'): string {
  try {
    let dn = names.get(lang);
    if (!dn) {
      dn = new Intl.DisplayNames([lang], { type: 'region' });
      names.set(lang, dn);
    }
    return dn.of(code.toUpperCase()) ?? code;
  } catch {
    return code;
  }
}

export function formatEndpoint(ip: string, port: number): string {
  return ip.includes(':') ? `[${ip}]:${port}` : `${ip}:${port}`;
}
