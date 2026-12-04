import { create } from 'zustand';

/** Open state of the keyboard-shortcuts dialog (`?`). Kept out of uiStore so the shell owns it. */
interface ShortcutsState {
  open: boolean;
  setOpen: (o: boolean) => void;
}

export const useShortcutsStore = create<ShortcutsState>((set) => ({
  open: false,
  setOpen: (open) => set({ open }),
}));
