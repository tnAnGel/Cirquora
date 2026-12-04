/**
 * Progressive collapse of the Proxies toolbar, driven by the toolbar's own width (not the window's),
 * so it behaves the same with the inspector open or closed. The row never wraps: the search input
 * flexes (min 110px) and these tiers decide what else is shown in full.
 *
 *   full     status / country / group selects with text
 *   compact  three icon-only filter buttons (tooltip + aria-label, dot when active)
 *   popover  one "Filters" button holding all three
 *   iconOnly Actions and the primary button drop their text labels
 */
export interface ToolbarLayout {
  filters: 'full' | 'compact' | 'popover';
  iconOnly: boolean;
}

export const TOOLBAR_BREAKPOINTS = { full: 1056, compact: 640, labels: 580 } as const;

/** `width` is the toolbar's border-box width; 0 means "not measured yet" and renders the widest layout. */
export function toolbarLayout(width: number): ToolbarLayout {
  if (!(width > 0)) return { filters: 'full', iconOnly: false };
  return {
    filters: width >= TOOLBAR_BREAKPOINTS.full ? 'full' : width >= TOOLBAR_BREAKPOINTS.compact ? 'compact' : 'popover',
    iconOnly: width < TOOLBAR_BREAKPOINTS.labels,
  };
}

/** Number of active filter facets (search excluded) — drives the dot/count on collapsed filter buttons. */
export function activeFilterCount(f: { status: string; country: string; group: string }): number {
  return (f.status !== 'all' ? 1 : 0) + (f.country ? 1 : 0) + (f.group ? 1 : 0);
}
