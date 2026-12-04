/**
 * DEV-ONLY simulation of whole-system mode (state machine, lane churn, kill switch). All data is
 * fabricated, in memory, and imported only from `devBackend.ts` (itself behind `import.meta.env.DEV`),
 * so none of it reaches a production bundle. Time is driven by `tick(dtMs)` so tests are deterministic.
 *
 * URL knobs (read by devBackend): ?helper=missing -> connect rejects with `helper_missing`.
 */
import {
  LANES_MAX,
  LANES_MIN,
  SYSTEM_EVENTS,
  disconnectedStatus,
  isSystemActive,
  validateSystemSettings,
} from '../system';
import type { ConnectMode, LaneStatus, ProtectionState, SystemBlockedEvent, SystemSettings, SystemState, SystemStatus } from '../system';

const COUNTRY_CODES = ['AT', 'AU', 'BE', 'BR', 'CA', 'CH', 'CZ', 'DE', 'DK', 'ES', 'FI', 'FR', 'GB', 'IT', 'JP', 'NL', 'NO', 'PL', 'RO', 'SE', 'SG', 'US'];

export const PREPARE_MS = 800;
export const LANE_UP_MS = 350;
export const LANE_REPLACE_MIN_MS = 1500;
export const LANE_REPLACE_MAX_MS = 4000;
/** Per live lane and second. */
export const LANE_DEATH_RATE = 1 / 90;

export interface SimEnv {
  emit: (event: string, payload: unknown) => void;
  getSettings: () => SystemSettings;
  setSettings: (s: SystemSettings) => void;
  rng?: () => number;
  now?: () => number;
  helperMissing?: boolean;
  log?: (level: 'debug' | 'info' | 'warn' | 'error', message: string) => void;
}

export class SimError extends Error {
  constructor(readonly code: string, message: string) {
    super(message);
  }
}

type Phase = 'idle' | 'preparing' | 'connecting' | 'running' | 'disconnecting';

interface Lane extends LaneStatus {
  /** ms left until a starting/recovering lane becomes healthy. */
  wait: number;
}

export function createSystemSim(env: SimEnv) {
  const rng = env.rng ?? Math.random;
  const nowMs = env.now ?? Date.now;
  const rnd = (a: number, b: number) => a + rng() * (b - a);
  const logf = env.log ?? (() => {});

  let phase: Phase = 'idle';
  let phaseLeft = 0;
  let lanes: Lane[] = [];
  let nextUp = 0;
  let everConnected = false;
  let protectionOn = false; // rules installed (armed or blocking)
  let blockingSince: number | null = null;
  let blockedUdp = 0;
  let lastError: string | null = null;
  let failedReason: string | null = null;
  let mode: ConnectMode = env.getSettings().mode;
  let keepBlock = false;

  const settings = () => env.getSettings();
  const isLive = (l: Lane) => l.state === 'healthy';

  const freshExit = (): { ip: string; country: string } => ({
    ip: `${Math.floor(rnd(30, 200))}.${Math.floor(rnd(0, 255))}.${Math.floor(rnd(0, 255))}.${Math.floor(rnd(1, 254))}`,
    country: allowedCountries()[Math.floor(rng() * allowedCountries().length)]!,
  });
  const allowedCountries = () => {
    const allow = settings().exit_countries;
    return allow.length ? allow : COUNTRY_CODES;
  };

  const newLane = (id: number): Lane => ({
    id, state: 'starting', exit: null, latency_ms: null, active_flows: 0, bytes_in: 0, bytes_out: 0, last_error: null,
    ip_changed_at: null, last_ok: null, duplicate_exit: false, wait: rnd(LANE_UP_MS, LANE_UP_MS * 2),
  });

  const bringUp = (l: Lane) => {
    const t = Math.floor(nowMs() / 1000);
    l.state = 'healthy';
    l.exit = freshExit();
    l.latency_ms = Math.round(rnd(80, 420));
    l.ip_changed_at = t;
    l.last_ok = t;
    l.last_error = null;
    l.wait = 0;
  };

  const killLane = (l: Lane, why = 'circuit closed by relay') => {
    l.state = 'recovering';
    l.latency_ms = null;
    l.active_flows = 0;
    l.last_error = why;
    l.wait = rnd(LANE_REPLACE_MIN_MS, LANE_REPLACE_MAX_MS);
  };

  const alive = () => lanes.filter(isLive).length;

  function protection(): ProtectionState {
    if (!protectionOn) return { state: 'off' };
    return blockingSince !== null ? { state: 'blocking', since_ms: blockingSince } : { state: 'armed' };
  }

  function state(): SystemState {
    const total = lanes.length || settings().lanes;
    switch (phase) {
      case 'idle':
        return failedReason ? { state: 'failed', reason: failedReason } : { state: 'disconnected' };
      case 'preparing':
        return { state: 'preparing' };
      case 'disconnecting':
        return { state: 'disconnecting' };
      case 'connecting':
        return { state: 'connecting', lanes_up: alive(), lanes_total: total };
      case 'running': {
        const up = alive();
        if (up === 0) return settings().ip_protection ? { state: 'blocked' } : { state: 'degraded', lanes_up: 0, lanes_total: total };
        return up === total ? { state: 'connected' } : { state: 'degraded', lanes_up: up, lanes_total: total };
      }
    }
  }

  function snapshot(): SystemStatus {
    const s = settings();
    const live = lanes.filter(isLive);
    const ips = new Map<string, number>();
    for (const l of live) if (l.exit?.ip) ips.set(l.exit.ip, (ips.get(l.exit.ip) ?? 0) + 1);
    const out: LaneStatus[] = lanes.map((l) => ({
      id: l.id, state: l.state, exit: l.exit ? { ...l.exit } : null, latency_ms: l.latency_ms, active_flows: l.active_flows,
      bytes_in: l.bytes_in, bytes_out: l.bytes_out, last_error: l.last_error, ip_changed_at: l.ip_changed_at, last_ok: l.last_ok,
      duplicate_exit: isLive(l) && !!l.exit?.ip && (ips.get(l.exit.ip) ?? 0) > 1,
    }));
    const lat = live.map((l) => l.latency_ms!).sort((a, b) => a - b);
    return {
      ...disconnectedStatus(s),
      mode,
      state: state(),
      protection: protection(),
      ip_protection_enabled: s.ip_protection,
      lanes_total: lanes.length || s.lanes,
      lanes_alive: live.length,
      lanes: out,
      exit_countries: [...new Set(live.map((l) => l.exit?.country).filter((c): c is string => !!c))].sort(),
      median_latency_ms: lat.length ? lat[Math.floor(lat.length / 2)]! : null,
      active_flows: lanes.reduce((n, l) => n + l.active_flows, 0),
      blocked_udp_packets: blockedUdp,
      bytes_in: lanes.reduce((n, l) => n + l.bytes_in, 0),
      bytes_out: lanes.reduce((n, l) => n + l.bytes_out, 0),
      last_error: lastError,
    };
  }

  let lastKey = '';
  function publish(force = false) {
    const snap = snapshot();
    // Coalesce: identical snapshots are not re-emitted.
    const key = JSON.stringify(snap);
    if (!force && key === lastKey) return;
    lastKey = key;
    env.emit(SYSTEM_EVENTS.status, snap);
  }

  /** Re-evaluate the kill switch after lane changes (running phase only). */
  function reevaluate() {
    if (phase !== 'running') return;
    const s = settings();
    if (alive() === 0 && s.ip_protection && protectionOn) {
      if (blockingSince === null) {
        blockingSince = nowMs();
        lastError = 'No live Tor lane: network blocked (IP protection)';
        const ev: SystemBlockedEvent = { since_ms: blockingSince, reason: lastError };
        env.emit(SYSTEM_EVENTS.blocked, ev);
        logf('error', 'System mode: all lanes are down, traffic is blocked');
      }
    } else if (blockingSince !== null && alive() > 0) {
      blockingSince = null;
      lastError = null;
      logf('info', 'System mode: lanes are back, traffic resumed');
    }
  }

  function spawnLanes(total: number) {
    lanes = Array.from({ length: total }, (_, i) => newLane(i));
    nextUp = 0;
  }

  function tick(dtMs: number) {
    const dt = dtMs / 1000;
    if (phase === 'idle') {
      return;
    }
    if (phase === 'preparing') {
      phaseLeft -= dtMs;
      if (phaseLeft <= 0) {
        protectionOn = settings().ip_protection;
        phase = 'connecting';
        spawnLanes(settings().lanes);
        phaseLeft = LANE_UP_MS;
        logf('info', 'System mode: firewall rules installed, bringing lanes up');
      }
    } else if (phase === 'connecting') {
      phaseLeft -= dtMs;
      while (phaseLeft <= 0 && nextUp < lanes.length) {
        bringUp(lanes[nextUp]!);
        nextUp++;
        phaseLeft += LANE_UP_MS;
      }
      if (nextUp >= lanes.length) {
        phase = 'running';
        everConnected = true;
        logf('info', `System mode: connected (${lanes.length} lanes)`);
      }
    } else if (phase === 'disconnecting') {
      phaseLeft -= dtMs;
      if (phaseLeft <= 0) {
        phase = 'idle';
        lanes = [];
        if (!keepBlock) {
          protectionOn = false;
          blockingSince = null;
        }
        lastError = null;
        logf('info', 'System mode: disconnected');
      }
    } else {
      // running: churn, replacement, traffic counters
      for (const l of lanes) {
        if (isLive(l)) {
          if (rng() < LANE_DEATH_RATE * dt) killLane(l);
        } else if (l.state === 'recovering' || l.state === 'starting') {
          l.wait -= dtMs;
          if (l.wait <= 0) bringUp(l);
        }
      }
      reevaluate();
    }
    if (phase === 'running' || phase === 'connecting') {
      const up = lanes.filter(isLive);
      const blocked = phase === 'running' && blockingSince !== null;
      for (const l of up) {
        if (blocked) break;
        const busy = rng() < 0.7;
        l.active_flows = Math.max(0, l.active_flows + (rng() < 0.5 ? -1 : 1) * (busy ? 1 : 0));
        l.bytes_in += Math.round(busy ? rnd(0, 60_000) * dt : 0);
        l.bytes_out += Math.round(busy ? rnd(0, 9_000) * dt : 0);
        l.latency_ms = Math.max(30, Math.round((l.latency_ms ?? 150) + rnd(-12, 12)));
        l.last_ok = Math.floor(nowMs() / 1000);
      }
      // Applications keep sending UDP (QUIC, STUN...) that is blocked by design, also while blocked.
      if (protectionOn) blockedUdp += Math.round(rnd(0, 25) * dt * (blocked ? 0.3 : 1));
    }
    publish();
  }

  function requireActive() {
    if (!isSystemActive(state()) || phase === 'disconnecting') throw new SimError('not_connected', 'System mode is not connected.');
  }

  return {
    tick,
    status: (): SystemStatus => snapshot(),
    helperMissing: (): boolean => !!env.helperMissing,
    /** DEV: the "installed" helper (the real shell runs the bundled installer through the OS prompt). */
    setHelperInstalled(installed: boolean) {
      env.helperMissing = !installed;
    },

    connect(req?: ConnectMode): SystemStatus {
      const want = req ?? settings().mode;
      mode = want;
      if (want === 'proxy_pool') {
        // The pool is run by the engine, not by system mode: nothing to prepare here.
        env.setSettings({ ...settings(), mode: want });
        publish(true);
        return snapshot();
      }
      if (env.helperMissing) throw new SimError('helper_missing', 'The network helper is not installed (dev backend: ?helper=missing).');
      if (phase !== 'idle') return snapshot();
      env.setSettings({ ...settings(), mode: want });
      failedReason = null;
      lastError = null;
      blockedUdp = 0;
      everConnected = false;
      keepBlock = false;
      phase = 'preparing';
      phaseLeft = PREPARE_MS;
      lanes = [];
      logf('info', 'System mode: preparing (installing firewall rules and TUN)');
      publish(true);
      return snapshot();
    },

    disconnect(restoreNetwork = false): SystemStatus {
      if (phase === 'idle') {
        if (restoreNetwork) this.restore();
        return snapshot();
      }
      // Without restore, an active block stays in place (fail-closed): the user must restore explicitly.
      keepBlock = !restoreNetwork && blockingSince !== null;
      phase = 'disconnecting';
      phaseLeft = 500;
      publish(true);
      return snapshot();
    },

    restore(): SystemStatus {
      phase = 'idle';
      lanes = [];
      protectionOn = false;
      blockingSince = null;
      lastError = null;
      failedReason = null;
      keepBlock = false;
      logf('warn', 'System mode: network restored (firewall rules removed)');
      publish(true);
      return snapshot();
    },

    setProtection(enabled: boolean): SystemStatus {
      env.setSettings({ ...settings(), ip_protection: enabled });
      if (phase === 'running' || phase === 'connecting') {
        protectionOn = enabled;
        if (!enabled) blockingSince = null;
        else reevaluate();
      } else if (phase === 'idle' && !enabled && blockingSince !== null) {
        // Switching protection off lifts a leftover block.
        protectionOn = false;
        blockingSince = null;
      }
      publish(true);
      return snapshot();
    },

    refreshLanes(ids?: number[]): SystemStatus {
      requireActive();
      const targets = ids ? ids.map((id) => lanes.find((l) => l.id === id) ?? null) : lanes;
      if (targets.some((t) => t === null)) throw new SimError('invalid_config', 'unknown lane id');
      for (const l of targets as Lane[]) if (isLive(l)) killLane(l, 'identity refresh requested');
      reevaluate();
      publish(true);
      return snapshot();
    },

    /** Validates like the core, stores, and resizes live lanes. */
    applySettings(next: SystemSettings): SystemSettings {
      const errs = validateSystemSettings(next);
      if (errs[0]) throw new SimError('invalid_config', errs[0].message);
      const prevLanes = settings().lanes;
      env.setSettings(next);
      if ((phase === 'running' || phase === 'connecting') && next.lanes !== prevLanes) {
        if (next.lanes < lanes.length) lanes = lanes.slice(0, next.lanes);
        else for (let i = lanes.length; i < next.lanes; i++) lanes.push(newLane(i));
        if (phase === 'connecting') nextUp = Math.min(nextUp, lanes.length);
      }
      if (phase === 'running') protectionOn = next.ip_protection;
      reevaluate();
      publish(true);
      return next;
    },

    /** Test/dev hook: all lanes die at once (blocked state when protection is on). */
    killAllLanes() {
      for (const l of lanes) if (isLive(l)) killLane(l, 'all circuits lost (simulated)');
      reevaluate();
      publish(true);
    },
    /** Test/dev hook: kill one lane. */
    killLane(id: number) {
      const l = lanes.find((x) => x.id === id);
      if (l && isLive(l)) killLane(l, 'circuit closed by relay (simulated)');
      reevaluate();
      publish(true);
    },
    get everConnected() {
      return everConnected;
    },
    bounds: { min: LANES_MIN, max: LANES_MAX },
  };
}

export type SystemSim = ReturnType<typeof createSystemSim>;
