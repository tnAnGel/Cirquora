import { create } from 'zustand';
import type { ActivityEvent } from '@/api/types';

const MAX = 200;

interface ActivityState {
  events: ActivityEvent[]; // newest first
  seed: (events: ActivityEvent[]) => void;
  add: (e: ActivityEvent) => void;
}

const key = (e: ActivityEvent) => `${e.ts_ms}|${e.component}|${e.proxy ?? ''}|${e.message}`;

export const useActivityStore = create<ActivityState>((set) => ({
  events: [],
  seed: (events) =>
    set((st) => {
      const seen = new Set(st.events.map(key));
      const merged = [...st.events, ...events.filter((e) => !seen.has(key(e)))];
      merged.sort((a, b) => b.ts_ms - a.ts_ms);
      return { events: merged.slice(0, MAX) };
    }),
  add: (e) => set((st) => ({ events: [e, ...st.events].slice(0, MAX) })),
}));
