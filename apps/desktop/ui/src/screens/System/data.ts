/**
 * Single seam between the System screens and the data layer. Types and validation come from `@/api/system`;
 * the hooks are re-exported from there once S8 ships them (TEMP shim below until then).
 */
export {
  LANES_DEFAULT,
  LANES_MAX,
  LANES_MIN,
  LANE_ROTATION_MIN_SECS,
  MAX_EXIT_COUNTRIES,
  defaultSystemSettings,
  disconnectedStatus,
  isSystemActive,
  normalizeSystemSettings,
  validateSystemSettings,
} from '@/api/system';
export type { DispatchPolicy, Ipv6Policy, LaneStatus, ProtectionState, SystemSettings, SystemState, SystemStatus } from '@/api/system';

import { useQuery } from '@tanstack/react-query';
import { api } from '@/api/client';
import { qk, useRefreshLanes, useRestoreNetwork, useSaveSystemSettings, useSystemSettings, useSystemStatus as useLiveSystemStatus } from '@/api/hooks';
import type { AppError } from '@/api/types';
import type { SystemStatus as Status } from '@/api/system';

export { useRefreshLanes, useRestoreNetwork, useSaveSystemSettings, useSystemSettings };

/**
 * Live status (store, fed by `cirquora://system`) plus the loading/error state of the initial `system_status` call,
 * so the screen can say "could not load" instead of loading forever.
 */
export function useSystemStatus(): { data: Status | null; isError: boolean; error: AppError | null; refetch: () => Promise<unknown> } {
  const data = useLiveSystemStatus();
  const q = useQuery<Status, AppError>({ queryKey: qk.systemStatus, queryFn: api.systemStatus, retry: false, staleTime: Infinity });
  return { data, isError: q.isError, error: q.error, refetch: q.refetch };
}
