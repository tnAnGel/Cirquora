import { create } from 'zustand';
import type { Theme } from '@/api/types';

const THEME_KEY = 'cirquora.theme';
const LANG_KEY = 'cirquora.lang';

export type Lang = 'en' | 'ru';

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function write(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    /* ignore */
  }
}

export function initialTheme(): Theme {
  const v = read(THEME_KEY);
  return v === 'light' || v === 'dark' || v === 'system' ? v : 'dark';
}
export function initialLang(): Lang {
  const v = read(LANG_KEY);
  if (v === 'en' || v === 'ru') return v;
  return typeof navigator !== 'undefined' && navigator.language?.toLowerCase().startsWith('ru') ? 'ru' : 'en';
}

export function resolveTheme(mode: Theme, prefersDark: boolean): 'light' | 'dark' {
  return mode === 'system' ? (prefersDark ? 'dark' : 'light') : mode;
}

interface AppState {
  theme: Theme;
  lang: Lang;
  setTheme: (t: Theme) => void;
  setLang: (l: Lang) => void;
}

export const useAppStore = create<AppState>((set) => ({
  theme: initialTheme(),
  lang: initialLang(),
  setTheme: (theme) => {
    write(THEME_KEY, theme);
    set({ theme });
  },
  setLang: (lang) => {
    write(LANG_KEY, lang);
    set({ lang });
  },
}));
