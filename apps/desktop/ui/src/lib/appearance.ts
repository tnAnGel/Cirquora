import { patchBackendSettings } from '@/api/hooks';
import { useAppStore } from '@/store/appStore';
import type { Lang } from '@/store/appStore';
import type { Theme } from '@/api/types';

export const THEMES: Theme[] = ['system', 'light', 'dark'];
export const LANGS: Lang[] = ['en', 'ru'];

export function changeTheme(t: Theme) {
  useAppStore.getState().setTheme(t);
  void patchBackendSettings({ theme: t });
}
export function cycleTheme() {
  const cur = useAppStore.getState().theme;
  changeTheme(THEMES[(THEMES.indexOf(cur) + 1) % THEMES.length]!);
}
export function changeLang(l: Lang) {
  useAppStore.getState().setLang(l);
  void patchBackendSettings({ language: l });
}
