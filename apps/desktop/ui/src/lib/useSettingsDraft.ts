import { useEffect } from 'react';
import { useSettings } from '@/api/hooks';
import { useSettingsStore } from '@/store/settingsStore';
import { isSettingsDirty } from './settings';

/** Seeds the draft from the saved settings once they load. */
export function useSettingsDraft() {
  const query = useSettings();
  const saved = query.data;
  const draft = useSettingsStore((s) => s.draft);
  const setDraft = useSettingsStore((s) => s.set);
  useEffect(() => {
    if (saved && !draft) setDraft({ ...saved, limits: { ...saved.limits } });
  }, [saved, draft, setDraft]);
  return { query, saved, draft, dirty: isSettingsDirty(draft, saved) };
}

/** Cheap dirty flag for the sidebar badge. */
export function useSettingsDirty(): boolean {
  const saved = useSettings().data;
  const draft = useSettingsStore((s) => s.draft);
  return isSettingsDirty(draft, saved);
}
