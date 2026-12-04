import { create } from 'zustand';

export interface RateSample {
  t: number;
  inBps: number;
  outBps: number;
}

const MAX_SAMPLES = 90;

export function pushSample(samples: RateSample[], s: RateSample, max = MAX_SAMPLES): RateSample[] {
  const next = samples.length >= max ? samples.slice(samples.length - max + 1) : samples.slice();
  next.push(s);
  return next;
}

interface TrafficState {
  samples: RateSample[];
  push: (s: RateSample) => void;
}

/** Ring buffer of real rate samples taken from `overview` polls. Never synthesised. */
export const useTrafficStore = create<TrafficState>((set) => ({
  samples: [],
  push: (s) => set((st) => ({ samples: pushSample(st.samples, s) })),
}));
