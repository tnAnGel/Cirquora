import { useEffect } from 'react';
import { useAppStore, resolveTheme } from '@/store/appStore';

/** Applies data-theme to <html> and follows the OS when mode is "system". */
export function useApplyTheme() {
  const mode = useAppStore((s) => s.theme);
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      document.documentElement.dataset.theme = resolveTheme(mode, mq.matches);
    };
    apply();
    if (mode === 'system') {
      mq.addEventListener('change', apply);
      return () => mq.removeEventListener('change', apply);
    }
  }, [mode]);
}
