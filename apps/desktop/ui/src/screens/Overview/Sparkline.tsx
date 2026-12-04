import { useMemo } from 'react';
import type { RateSample } from '@/store/trafficStore';

const W = 600;
const H = 96;
const PAD = 4;

function path(values: number[], max: number): string {
  if (values.length < 2) return '';
  const step = (W - PAD * 2) / (values.length - 1);
  return values
    .map((v, i) => {
      const x = PAD + i * step;
      const y = H - PAD - (max > 0 ? (v / max) * (H - PAD * 2) : 0);
      return `${i === 0 ? 'M' : 'L'}${x.toFixed(1)} ${y.toFixed(1)}`;
    })
    .join(' ');
}

/** Single compact two-series chart (down = accent, up = muted). Real samples only. */
export function Sparkline({ samples, label }: { samples: RateSample[]; label: string }) {
  const { down, up } = useMemo(() => {
    const max = Math.max(1, ...samples.map((s) => Math.max(s.inBps, s.outBps)));
    return { down: path(samples.map((s) => s.inBps), max), up: path(samples.map((s) => s.outBps), max) };
  }, [samples]);
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="h-24 w-full">
      {[0.25, 0.5, 0.75].map((f) => (
        <line key={f} x1="0" x2={W} y1={H * f} y2={H * f} stroke="var(--c-line)" strokeWidth="1" vectorEffect="non-scaling-stroke" />
      ))}
      <path d={up} fill="none" stroke="var(--c-fg-subtle)" strokeWidth="1.5" vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
      <path d={down} fill="none" stroke="var(--c-accent)" strokeWidth="1.75" vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
    </svg>
  );
}
