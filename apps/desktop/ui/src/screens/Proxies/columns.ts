import type { ColumnDef } from '@tanstack/react-table';
import type { RowRef } from '@/lib/filters';
import type { SortKey } from '@/store/uiStore';

export type ColumnId =
  | 'select'
  | 'status'
  | 'name'
  | 'group'
  | 'country'
  | 'endpoint'
  | 'exit_ip'
  | 'latency'
  | 'uptime'
  | 'protocol'
  | 'connections'
  | 'traffic'
  | 'last_check'
  | 'actions';

export interface ColumnMeta {
  /** CSS grid track. */
  track: string;
  min: number;
  sort?: SortKey;
  align?: 'right';
}

export const COLUMN_META: Record<ColumnId, ColumnMeta> = {
  select: { track: '36px', min: 36 },
  status: { track: '112px', min: 112, sort: 'status' },
  name: { track: 'minmax(130px, 1.5fr)', min: 130, sort: 'name' },
  group: { track: 'minmax(80px, 0.9fr)', min: 80, sort: 'group' },
  country: { track: 'minmax(120px, 1.6fr)', min: 120, sort: 'country' },
  endpoint: { track: '144px', min: 144, sort: 'endpoint' },
  exit_ip: { track: '176px', min: 176, sort: 'exit_ip' },
  latency: { track: '84px', min: 84, sort: 'latency' },
  uptime: { track: '72px', min: 72, sort: 'uptime', align: 'right' },
  protocol: { track: '104px', min: 104 },
  connections: { track: '64px', min: 64, align: 'right' },
  traffic: { track: '140px', min: 140, align: 'right' },
  last_check: { track: '80px', min: 80, align: 'right' },
  actions: { track: '96px', min: 96 },
};

const ORDER: ColumnId[] = [
  'select', 'status', 'name', 'group', 'country', 'endpoint', 'exit_ip', 'latency', 'uptime',
  'protocol', 'connections', 'traffic', 'last_check', 'actions',
];

export const columns: ColumnDef<RowRef>[] = ORDER.map((id) => ({
  id,
  header: id,
  meta: COLUMN_META[id],
  enableSorting: false,
}));

export const OPTIONAL_COLUMNS = ['protocol', 'connections', 'traffic', 'last_check'] as const;

/** Columns dropped first (in this order) when the table area is too narrow, e.g. with the inspector open. */
export const AUTO_HIDE_ORDER: ColumnId[] = ['last_check', 'traffic', 'connections', 'protocol', 'uptime', 'group', 'exit_ip', 'country', 'latency'];
