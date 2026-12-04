import type { ReactNode } from 'react';

/** Number -> display string (already localised by the caller, e.g. `formatBytes`). */
export type ValueFormatter = (n: number) => string;

/** One slice / bar / row. `color` defaults to the palette (`--chart-N`) by index; "Other" gets the neutral grey. */
export interface Datum {
  /** Stable key (country code, IP, ASN...). */
  id: string;
  /** Human label shown in legends and tooltips. */
  label: string;
  /** Measured value. NaN / Infinity / negative are treated as 0. */
  value: number;
  /** CSS colour (usually `var(--chart-N)`). */
  color?: string;
  /** Small secondary text under/next to the label (e.g. organisation, "3 endpoints"). */
  sub?: string;
  /** Slot rendered before the label (flag, badge, icon). */
  badge?: ReactNode;
}

/** Accessible text alternative built from the same data as the chart (rendered by `ChartCard` "View as table"). */
export interface ChartTable {
  caption: string;
  columns: string[];
  rows: (string | number)[][];
}

/** A point in a time series. `t` is Unix milliseconds. */
export interface TimePointInput {
  t: number;
  v: number;
}

export interface TimeSeries {
  id: string;
  label: string;
  color?: string;
  points: TimePointInput[];
}

/** Extra rows the tooltip adds for a timestamp (e.g. connections, identity changes). */
export interface TooltipExtraRow {
  label: string;
  value: string;
}

export interface TooltipRow {
  color?: string;
  label: string;
  value: string;
  /** Marker shape (non-colour cue) */
  shape?: 'square' | 'line' | 'dash';
}

export type Tone = 'good' | 'fair' | 'poor' | 'neutral';
