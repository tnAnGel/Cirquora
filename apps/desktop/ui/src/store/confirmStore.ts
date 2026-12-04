import { create } from 'zustand';

export interface ConfirmRequest {
  title: string;
  body?: string;
  confirmLabel: string;
  destructive?: boolean;
  run: () => Promise<unknown> | void;
}
interface ConfirmState {
  req: ConfirmRequest | null;
  ask: (r: ConfirmRequest) => void;
  close: () => void;
}
export const useConfirmStore = create<ConfirmState>((set) => ({
  req: null,
  ask: (req) => set({ req }),
  close: () => set({ req: null }),
}));
export const askConfirm = (r: ConfirmRequest) => useConfirmStore.getState().ask(r);
