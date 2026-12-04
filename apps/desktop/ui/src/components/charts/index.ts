/**
 * Dependency-free SVG chart library (graphite surfaces, teal accent, colour-blind-safe `--chart-1..8` palette).
 * Import from '@/components/charts'. Every chart: responsive (320-1400 px), light + dark, keyboard accessible,
 * `role="img"` + aria-label summary, a table alternative (`ChartCard table=...`), safe on empty/NaN/Infinity data.
 */
import './chart-tokens.css';

export { Donut } from './Donut';
export type { DonutProps } from './Donut';
export { AreaChart, LineChart } from './AreaChart';
export type { AreaChartProps } from './AreaChart';
export { BarList } from './BarList';
export type { BarListProps } from './BarList';
export { Bars } from './Bars';
export type { BarsProps, BarCategory, BarSeries } from './Bars';
export { Histogram } from './Histogram';
export type { HistogramProps, HistogramBin } from './Histogram';
export { Heatmap } from './Heatmap';
export type { HeatmapProps } from './Heatmap';
export { Sparkline } from './Sparkline';
export type { SparklineProps } from './Sparkline';
export { KpiCard } from './KpiCard';
export type { KpiCardProps, KpiDelta } from './KpiCard';
export { ChartCard, DataTable } from './ChartCard';
export type { ChartCardProps } from './ChartCard';
export { ChartTooltip } from './ChartTooltip';
export type { ChartTooltipProps } from './ChartTooltip';
export { PlotSlider } from './PlotSlider';
export { useChartSize } from './useChartSize';
export { rankedTable, donutTable, seriesTable, barsTable, heatmapTable } from './tables';
export { groupTopN, lttb, niceTicks, timeTicks, monotonePath, linear, paletteColor, OTHER_COLOR, safe, safePos, cleanPoints, nearestIndex } from './scale';
export type { Grouped, Ticks } from './scale';
export { formatNumber, formatCompact, formatPercent, formatBytesL, formatDurationL, formatTimeTick, formatTimeFull, weekdayNames, hourLabel, chartLang } from './format';
export type { Datum, ChartTable, TimePointInput, TimeSeries, TooltipExtraRow, TooltipRow, Tone, ValueFormatter } from './types';
