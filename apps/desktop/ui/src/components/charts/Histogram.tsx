import { useMemo } from 'react';
import { Bars } from './Bars';
import type { Tone, ValueFormatter } from './types';

export interface HistogramBin {
  id: string;
  /** Short range label, e.g. "0–350 ms". */
  label: string;
  /** Longer label for tooltip / table, e.g. "Good: 0–350 ms". */
  fullLabel?: string;
  value: number;
  /** Colour tier. good/fair/poor use the status colours (as in the latency pill) plus a hatch/dot pattern. */
  tone?: Tone;
}

export interface HistogramProps {
  bins: HistogramBin[];
  title: string;
  /** Series name in tooltips (e.g. "Probes"). */
  valueLabel: string;
  format?: ValueFormatter;
  height?: number;
  /** Print counts above the bars (default true). */
  valueLabels?: boolean;
  onSelect?: (binId: string) => void;
  className?: string;
}

/** Distribution histogram: one coloured column per bin (latency tiers 0–350 / 351–800 / >800 ms use good/fair/poor). */
export function Histogram({ bins, title, valueLabel, format, height = 180, valueLabels = true, onSelect, className }: HistogramProps) {
  const categories = useMemo(() => bins.map((b) => ({ id: b.id, label: b.label, fullLabel: b.fullLabel })), [bins]);
  const series = useMemo(() => [{ id: 'v', label: valueLabel, values: bins.map((b) => b.value) }], [bins, valueLabel]);
  const tones = useMemo<Tone[]>(() => bins.map((b) => b.tone ?? 'neutral'), [bins]);
  return <Bars categories={categories} series={series} title={title} tones={tones} height={height} format={format} valueLabels={valueLabels} onSelect={onSelect} className={className} />;
}
