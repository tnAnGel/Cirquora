import { useEffect, useMemo } from 'react';
import { create } from 'zustand';
import type { AppError } from '@/api/types';
import { normalizeSystemSettings, useSaveSystemSettings, useSystemSettings, validateSystemSettings } from '@/screens/System/data';
import type { SystemSettings } from '@/screens/System/data';
import { toast } from '@/store/toastStore';

/** Unsaved "Whole-system mode" draft. Lives outside the component so switching categories never loses edits. */
interface DraftState {
  draft: SystemSettings | null;
  set: (s: SystemSettings | null) => void;
  patch: (p: Partial<SystemSettings>) => void;
}
export const useSystemDraft = create<DraftState>((set) => ({
  draft: null,
  set: (draft) => set({ draft }),
  patch: (p) => set((s) => (s.draft ? { draft: { ...s.draft, ...p } } : s)),
}));

const norm = (s: SystemSettings): SystemSettings => ({ ...s, exit_countries: [...s.exit_countries].sort() });

/** Same value semantics as the Rust struct: NaN lanes count as different from any saved value. */
export function isSystemDirty(draft: SystemSettings | null | undefined, saved: SystemSettings | null | undefined): boolean {
  if (!draft || !saved) return false;
  return JSON.stringify(norm(draft)) !== JSON.stringify(norm(saved)) || Number.isNaN(draft.lanes);
}

/** Draft + validation + save/discard/reset for the whole-system settings category. */
export function useSystemSettingsEditor() {
  const query = useSystemSettings();
  const save = useSaveSystemSettings();
  const draft = useSystemDraft((s) => s.draft);
  const setDraft = useSystemDraft((s) => s.set);
  const patch = useSystemDraft((s) => s.patch);
  const saved = useMemo(() => (query.data ? normalizeSystemSettings(query.data) : undefined), [query.data]);

  useEffect(() => {
    if (saved && !draft) setDraft({ ...saved, exit_countries: [...saved.exit_countries] });
  }, [saved, draft, setDraft]);

  const errors = useMemo(() => {
    const out: Partial<Record<'lanes' | 'lane_rotation_secs' | 'exit_countries', 'lanesRange' | 'rotationFloor' | 'tooManyCountries'>> = {};
    if (draft) for (const e of validateSystemSettings(draft)) out[e.field] = e.key;
    return out;
  }, [draft]);
  const invalid = Object.keys(errors).length > 0;
  const dirty = isSystemDirty(draft, saved);

  return {
    query,
    saved,
    draft,
    patch,
    errors,
    invalid,
    dirty,
    saving: save.isPending,
    saveError: save.error as AppError | null,
    canSave: dirty && !invalid && !save.isPending,
    save: (onDone?: () => void) => {
      if (!draft || !dirty || invalid) return;
      save.mutate(draft, {
        onSuccess: (s) => {
          setDraft({ ...normalizeSystemSettings(s) });
          onDone?.();
        },
        onError: (e: AppError) => toast.error(e.message),
      });
    },
    discard: () => saved && setDraft({ ...saved, exit_countries: [...saved.exit_countries] }),
    resetToDefaults: (defaults: SystemSettings) => setDraft({ ...defaults }),
  };
}
