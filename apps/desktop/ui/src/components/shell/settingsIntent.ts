import { create } from 'zustand';

/** One-shot request to open a Settings section ("Options" on Home -> `system`). The Settings screen consumes it on mount. */
interface SettingsIntent {
  section: string | null;
  request: (section: string) => void;
  consume: () => string | null;
}
export const useSettingsIntent = create<SettingsIntent>((set, get) => ({
  section: null,
  request: (section) => set({ section }),
  consume: () => {
    const s = get().section;
    if (s) set({ section: null });
    return s;
  },
}));
