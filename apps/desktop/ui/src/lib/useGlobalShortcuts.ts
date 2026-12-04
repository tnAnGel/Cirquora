import { useEffect } from 'react';
import { useUiStore } from '@/store/uiStore';
import { NAV } from '@/components/shell/nav';

export function isEditable(el: EventTarget | null): boolean {
  if (!(el instanceof HTMLElement)) return false;
  return el.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(el.tagName);
}

/** App-wide shortcuts. Mod = Cmd on macOS, Ctrl elsewhere. */
export function useGlobalShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod || e.altKey) return;
      const ui = useUiStore.getState();
      const k = e.key.toLowerCase();
      if (k === 'k') {
        e.preventDefault();
        ui.setPaletteOpen(!ui.paletteOpen);
      } else if (k === 'b') {
        e.preventDefault();
        ui.toggleSidebar();
      } else if (k === 'n' && !e.shiftKey) {
        e.preventDefault();
        ui.setScreen('proxies');
        ui.setNewProxyOpen(true);
      } else {
        const nav = NAV.find((n) => n.key === e.key);
        if (nav) {
          e.preventDefault();
          ui.setScreen(nav.id);
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
}
