import { create } from 'zustand';
import type { AppSettings, Limits } from '@/api/types';

/** Unsaved Settings draft; lives outside the screen so switching sections/screens never loses edits. */
interface SettingsDraftState {
  draft: AppSettings | null;
  set: (s: AppSettings | null) => void;
  patch: (p: Partial<AppSettings>) => void;
  patchLimit: (k: keyof Limits, v: number) => void;
}

export const useSettingsStore = create<SettingsDraftState>((set) => ({
  draft: null,
  set: (draft) => set({ draft }),
  patch: (p) => set((s) => (s.draft ? { draft: { ...s.draft, ...p } } : s)),
  patchLimit: (k, v) => set((s) => (s.draft ? { draft: { ...s.draft, limits: { ...s.draft.limits, [k]: v } } } : s)),
}));
