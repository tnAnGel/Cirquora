import type { KeyboardEvent, PointerEvent as RPointerEvent } from 'react';
import { useTranslation } from 'react-i18next';

export interface PlotSliderProps {
  /** Plot rectangle inside its (position: relative) container. */
  rect: { left: number; top: number; width: number; height: number };
  /** Number of navigable items. */
  count: number;
  /** Current item (null = none). */
  index: number | null;
  /** Called with a new item index from the keyboard. */
  onIndex: (i: number) => void;
  /** Called with pointer coordinates relative to the plot rect, or null when the pointer leaves. */
  onPointer: (pt: { x: number; y: number } | null) => void;
  onFocusChange?: (focused: boolean) => void;
  /** Accessible name (chart title). */
  label: string;
  /** Spoken description of the current item. */
  valueText: string;
  /** Items per Up/Down step (2D grids: 24 for a 7x24 heatmap); omit for 1D charts. */
  rowStep?: number;
  onClick?: () => void;
}

/**
 * Transparent keyboard/pointer layer over a plot. Exposed as a slider so assistive tech announces `valueText` as the
 * user moves between points (Left/Right, Home/End, Up/Down for grids). Cursor/crosshair drawing stays with the chart.
 */
export function PlotSlider({ rect, count, index, onIndex, onPointer, onFocusChange, label, valueText, rowStep, onClick }: PlotSliderProps) {
  const { t } = useTranslation();
  if (count <= 0) return null;
  const cur = index ?? count - 1;
  const key = (e: KeyboardEvent) => {
    let next: number;
    switch (e.key) {
      case 'ArrowLeft': next = cur - 1; break;
      case 'ArrowRight': next = cur + 1; break;
      case 'ArrowUp': if (rowStep) next = cur - rowStep; else return; break;
      case 'ArrowDown': if (rowStep) next = cur + rowStep; else return; break;
      case 'Home': next = 0; break;
      case 'End': next = count - 1; break;
      case 'PageUp': next = cur - Math.max(1, Math.round(count / 10)); break;
      case 'PageDown': next = cur + Math.max(1, Math.round(count / 10)); break;
      case 'Enter': case ' ': if (onClick) { e.preventDefault(); onClick(); } return;
      default: return;
    }
    e.preventDefault();
    onIndex(Math.max(0, Math.min(count - 1, next)));
  };
  const move = (e: RPointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    onPointer({ x: e.clientX - r.left, y: e.clientY - r.top });
  };
  return (
    <div
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-description={rowStep ? t('charts.navHint2d') : t('charts.navHint')}
      aria-valuemin={1}
      aria-valuemax={count}
      aria-valuenow={cur + 1}
      aria-valuetext={`${t('charts.pointOf', { n: cur + 1, total: count })}. ${valueText}`}
      className="cq-plot-nav absolute"
      style={{ left: rect.left, top: rect.top, width: rect.width, height: rect.height, touchAction: 'pan-y' }}
      onKeyDown={key}
      onPointerMove={move}
      onPointerDown={move}
      onPointerLeave={() => onPointer(null)}
      onFocus={() => onFocusChange?.(true)}
      onBlur={() => onFocusChange?.(false)}
      onClick={onClick}
    />
  );
}
