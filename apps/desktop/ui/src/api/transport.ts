import type { AppError } from './types';

/**
 * Transport: Tauri `invoke`/`listen` when running inside the desktop shell, otherwise
 * the DEV-only in-memory backend (tree-shaken from production builds), otherwise a clear
 * "no backend" failure. Nothing here ever fabricates data in a production build.
 */

export type BackendKind = 'tauri' | 'dev' | 'none';

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export interface DevBackendModule {
  devInvoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  devListen: (event: string, cb: (payload: unknown) => void) => () => void;
}

let devModule: Promise<DevBackendModule> | null = null;

function loadDev(): Promise<DevBackendModule> | null {
  if (import.meta.env.DEV && !isTauri()) {
    devModule ??= import('./dev/devBackend');
    return devModule;
  }
  return null;
}

export function backendKind(): BackendKind {
  if (isTauri()) return 'tauri';
  if (import.meta.env.DEV) return 'dev';
  return 'none';
}

export function toAppError(e: unknown): AppError {
  if (e && typeof e === 'object' && 'code' in e && 'message' in e) {
    const o = e as { code: unknown; message: unknown };
    return { code: String(o.code), message: String(o.message) };
  }
  if (typeof e === 'string') return { code: 'unknown', message: e };
  if (e instanceof Error) return { code: 'unknown', message: e.message };
  return { code: 'unknown', message: 'Unknown error' };
}

export async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    if (isTauri()) {
      const { invoke } = await import('@tauri-apps/api/core');
      return await invoke<T>(cmd, args);
    }
    const dev = loadDev();
    if (dev) return (await (await dev).devInvoke(cmd, args)) as T;
  } catch (e) {
    throw toAppError(e);
  }
  throw { code: 'no_backend', message: 'No Cirquora backend is available in this environment.' } satisfies AppError;
}

/** Subscribe to a backend event. Resolves to an unlisten function. */
export async function subscribe<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  if (isTauri()) {
    const { listen } = await import('@tauri-apps/api/event');
    return listen<T>(event, (e) => handler(e.payload));
  }
  const dev = loadDev();
  if (dev) return (await dev).devListen(event, (p) => handler(p as T));
  return () => {};
}
