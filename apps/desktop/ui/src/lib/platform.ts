import { isTauri } from '@/api/transport';

export type Platform = 'mac' | 'windows' | 'linux';

export function detectPlatform(): Platform {
  const nav = typeof navigator === 'undefined' ? null : navigator;
  const src = `${(nav as (Navigator & { userAgentData?: { platform?: string } }) | null)?.userAgentData?.platform ?? ''} ${nav?.platform ?? ''} ${nav?.userAgent ?? ''}`.toLowerCase();
  if (src.includes('mac')) return 'mac';
  if (src.includes('win')) return 'windows';
  return 'linux';
}

export interface ShellChrome {
  platform: Platform;
  /** macOS with the overlay title bar: native traffic lights float over the sidebar and need a safe area. */
  macOverlay: boolean;
  /** Candidate for custom window controls; confirmed at runtime via `isDecorated()` (only shown when false). */
  tauri: boolean;
}

declare global {
  interface Window {
    /** Optional hint injected by the shell: 'native' disables the macOS overlay safe-area. */
    __CIRQUORA_TITLEBAR__?: 'overlay' | 'native' | 'custom';
  }
}

/**
 * DEV only: `?chrome=mac|custom` previews the Tauri window chrome in a plain browser.
 */
function devOverride(): 'mac' | 'custom' | null {
  if (!import.meta.env.DEV || typeof location === 'undefined') return null;
  const v = new URLSearchParams(location.search).get('chrome');
  return v === 'mac' || v === 'custom' ? v : null;
}

export function shellChrome(): ShellChrome {
  const o = devOverride();
  if (o) return { platform: o === 'mac' ? 'mac' : 'windows', macOverlay: o === 'mac', tauri: o === 'custom' };
  const tauri = isTauri();
  const platform = detectPlatform();
  const macOverlay = tauri && platform === 'mac' && window.__CIRQUORA_TITLEBAR__ !== 'native';
  return { platform, macOverlay, tauri };
}

export function applyChromeClasses(root: HTMLElement = document.documentElement): ShellChrome {
  const c = shellChrome();
  root.classList.toggle('mac-overlay', c.macOverlay);
  root.classList.toggle('is-tauri', c.tauri || c.macOverlay);
  root.dataset.platform = c.platform;
  return c;
}
