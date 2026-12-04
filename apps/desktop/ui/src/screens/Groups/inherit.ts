import type { GroupConfig, ProxyConfig, RotationPolicy } from '@/api/types';
import { isPolicyEmpty } from '@/lib/geo';

export interface Inherited {
  geo: boolean;
  recovery: boolean;
  /** The group's rotation default when the endpoint has no own policy. */
  rotation: RotationPolicy | null;
}

/** Which group defaults a member endpoint actually inherits (it has no override of its own). */
export function inheritedFrom(c: ProxyConfig, g: GroupConfig): Inherited {
  const d = g.defaults;
  return {
    geo: !c.overrides.geo && !!d.geo && !isPolicyEmpty(d.geo),
    recovery: !c.overrides.recovery && !!d.recovery,
    rotation: !c.rotation && d.rotation && (d.rotation.sticky || !!d.rotation.interval_secs) ? d.rotation : null,
  };
}

export const hasInherited = (i: Inherited): boolean => i.geo || i.recovery || !!i.rotation;
