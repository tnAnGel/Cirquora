/**
 * DEV-ONLY in-memory backend. It exists so the UI can be developed and screenshotted in a plain
 * browser. It is imported exclusively behind `import.meta.env.DEV` in `../transport.ts`, so the
 * production bundle contains none of it. All data here is fabricated and the UI shows a visible
 * "dev backend" badge while it is active.
 *
 * URL knobs: ?proxies=N (default 24, 0 = empty), ?engine=stopped|failed
 */
import { EVENTS } from '../types';
import { defaultSystemSettings, normalizeSystemSettings } from '../system';
import type { ConnectMode, SystemSettings } from '../system';
import { SimError, createSystemSim } from './systemSim';
import type {
  ActivityEvent,
  ActivityQuery,
  AppSettings,
  Country,
  EngineState,
  GeoProfile,
  GeoipStatus,
  GroupConfig,
  LogLevel,
  ProxyConfig,
  ProxyEntry,
  ProxyStatus,
  RotateResult,
} from '../types';
import { findPortConflict, validateName, validatePort } from '../../lib/validation';

type Listener = (payload: unknown) => void;
const listeners = new Map<string, Set<Listener>>();
const emit = (event: string, payload: unknown) => listeners.get(event)?.forEach((l) => l(payload));

const fail = (code: string, message: string): never => {
  throw { code, message };
};

const COUNTRIES: Country[] = [
  ['AT', 'Austria'], ['AU', 'Australia'], ['BE', 'Belgium'], ['BR', 'Brazil'], ['CA', 'Canada'], ['CH', 'Switzerland'],
  ['CZ', 'Czechia'], ['DE', 'Germany'], ['DK', 'Denmark'], ['ES', 'Spain'], ['FI', 'Finland'], ['FR', 'France'],
  ['GB', 'United Kingdom'], ['IS', 'Iceland'], ['IT', 'Italy'], ['JP', 'Japan'], ['LU', 'Luxembourg'], ['NL', 'Netherlands'],
  ['NO', 'Norway'], ['PL', 'Poland'], ['RO', 'Romania'], ['SE', 'Sweden'], ['SG', 'Singapore'], ['US', 'United States'],
].map(([code, name]) => ({ code: code!, name: name!, available: !['IS', 'LU'].includes(code!) }));

const qs = typeof location !== 'undefined' ? new URLSearchParams(location.search) : new URLSearchParams();
const LOG_COUNT = Math.max(0, Math.min(20000, Number(qs.get('log') ?? 400) || 0));
/** ?countries=none -> engine reports no available exits; ?countries=error -> exit list unknown. */
const COUNTRIES_MODE = qs.get('countries');
const SEED_COUNT = Math.max(0, Math.min(1000, Number(qs.get('proxies') ?? 24) || 0));

let seq = 0;
const uid = (p: string) => `${p}-${(++seq).toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
const rnd = (a: number, b: number) => a + Math.random() * (b - a);
const pick = <T,>(xs: T[]): T => xs[Math.floor(Math.random() * xs.length)]!;
const fakeIp = () => `${Math.floor(rnd(30, 200))}.${Math.floor(rnd(0, 255))}.${Math.floor(rnd(0, 255))}.${Math.floor(rnd(1, 254))}`;

const defaultSettings = (): AppSettings => ({
  language: 'en', theme: 'system', run_mode: 'desktop', engine: 'arti', default_exit_country: null, unique_exit_default: true,
  auto_reconnect: true, dns_via_tor: true, health_interval_secs: 60, notifications: true, start_minimized: false,
  limits: {
    max_endpoints: 1000, max_connections_total: 8192, max_connections_per_endpoint: 512, max_parallel_health_checks: 4,
    max_parallel_starts: 16, event_queue_capacity: 1024, log_retention_rows: 10000,
  },
  api_enabled: false, api_port: 17650, telemetry: false,
  geoip_auto_update: true, geoip_update_via: 'tor', geoip_asn: true, geoip_city: false,
  system: defaultSystemSettings(),
});

/** ?geoip=downloading|error|missing -> first-run states; default: installed. */
const GEOIP_MODE = qs.get('geoip');
const geoipReady = (): GeoipStatus => ({
  state: 'ready', version: '2026-12-01', build_epoch: 1796083200, source: 'tor', last_checked: Math.floor(Date.now() / 1000) - 3600,
  last_updated: Math.floor(Date.now() / 1000) - 86400, error: null, waiting_for_tor: false,
  editions: [{ edition: 'GeoLite2-Country', build_epoch: 1796083200, size: 3434397 }, { edition: 'GeoLite2-ASN', build_epoch: 1796083200, size: 9092426 }],
});
const geoipInitial = (): GeoipStatus =>
  GEOIP_MODE === 'downloading' ? { ...geoipReady(), state: 'downloading', version: null, build_epoch: null, last_checked: null, last_updated: null, editions: [] }
    : GEOIP_MODE === 'error' ? { ...geoipReady(), state: 'error', version: null, build_epoch: null, editions: [], error: 'dev backend: simulated download failure' }
      : GEOIP_MODE === 'missing' ? { ...geoipReady(), state: 'missing', version: null, build_epoch: null, last_checked: null, last_updated: null, editions: [], waiting_for_tor: true }
        : geoipReady();

const db = {
  settings: defaultSettings(),
  geoip: geoipInitial(),
  engine: (qs.get('engine') === 'stopped'
    ? { state: 'stopped' }
    : qs.get('engine') === 'failed'
      ? { state: 'failed', reason: 'dev backend: simulated bootstrap failure' }
      : { state: 'ready' }) as EngineState,
  groups: [] as GroupConfig[],
  geoProfiles: [] as GeoProfile[],
  configs: new Map<string, ProxyConfig>(),
  statuses: new Map<string, ProxyStatus>(),
  secrets: new Set<string>(),
  shellPrefs: { close_to_tray: false },
  log: [] as ActivityEvent[],
  rateIn: 0,
  rateOut: 0,
};

/** Whole-system mode simulation (DEV only; see ./systemSim.ts). ?helper=missing -> connect fails with `helper_missing`. */
const sim = createSystemSim({
  emit: (e, p) => emit(e, p),
  getSettings: () => db.settings.system,
  setSettings: (system) => { db.settings = { ...db.settings, system }; },
  helperMissing: qs.get('helper') === 'missing',
  log: (level, message) => log(level, 'system', message),
});
// Handy in the browser console while developing: __cirquoraSystemSim.killAllLanes()
(globalThis as Record<string, unknown>).__cirquoraSystemSim = sim;
const devHelperStatus = () => {
  const up = !sim.helperMissing();
  return { platform: 'linux', socket: '/run/cirquora-netd/netd.sock', installed: up, reachable: up, protocol: up ? 1 : null, backend: up ? 'dev' : null, installer_ready: true, installer_problem: null, service_installed: up, service_reachable: up, needs_machine_install: false, installer_detail: null, manual_command: null };
};
const simGuard = <T,>(f: () => T): T => {
  try {
    return f();
  } catch (e) {
    if (e instanceof SimError) throw { code: e.code, message: e.message };
    throw e;
  }
};

function log(level: LogLevel, component: string, message: string, proxy: string | null = null) {
  const e: ActivityEvent = { ts_ms: Date.now(), level, component, proxy, message };
  db.log.unshift(e);
  if (db.log.length > Math.max(1000, LOG_COUNT + 200)) db.log.length = Math.max(1000, LOG_COUNT + 200);
  emit(EVENTS.activity, e);
}

function emptyStatus(id: string): ProxyStatus {
  return { id, state: 'stopped', exit: null, latency_ms: null, uptime_secs: 0, active_connections: 0, bytes_in: 0, bytes_out: 0, last_error: null, last_check: null, ip_changed_at: null, exit_unique: null };
}

const SERVING = ['ready', 'healthy', 'degraded'];

/** Measured uniqueness among serving endpoints (same rule as the daemon: shared IP => duplicate). */
function recomputeUnique() {
  const count = new Map<string, number>();
  for (const s of db.statuses.values()) if (SERVING.includes(s.state) && s.exit?.ip) count.set(s.exit.ip, (count.get(s.exit.ip) ?? 0) + 1);
  const batch: ProxyStatus[] = [];
  for (const [id, s] of db.statuses) {
    const want = SERVING.includes(s.state) && s.exit?.ip ? count.get(s.exit.ip) === 1 : null;
    if ((s.exit_unique ?? null) !== want) {
      const n = { ...s, exit_unique: want };
      db.statuses.set(id, n);
      batch.push(n);
    }
  }
  if (batch.length) emit(EVENTS.statusBatch, batch);
}

/** A fresh fake exit IP that no other serving endpoint uses (when the config asks for unique exits). */
function freshIp(cfg: ProxyConfig, avoid: string | null): string {
  const taken = new Set([...db.statuses.values()].filter((s) => SERVING.includes(s.state) && s.exit?.ip).map((s) => s.exit!.ip!));
  for (let i = 0; i < 8; i++) {
    const ip = fakeIp();
    if (ip !== avoid && (!cfg.unique_exit || !taken.has(ip))) return ip;
  }
  return fakeIp();
}

function pickExit(cfg: ProxyConfig): { ok: true; country: string } | { ok: false; reason: string } {
  const geo = cfg.overrides.geo ?? db.groups.find((g) => g.id === cfg.group)?.defaults.geo ?? null;
  const avail = COUNTRIES.filter((c) => c.available).map((c) => c.code);
  let pool = avail.filter((c) => !geo?.exclude.includes(c));
  if (geo && geo.allow.length) {
    const allowed = pool.filter((c) => geo.allow.includes(c));
    if (allowed.length === 0 && geo.strict) {
      return { ok: false, reason: `No exit relay available for policy (${geo.allow.join(', ')})` };
    }
    if (allowed.length) pool = allowed;
  }
  return { ok: true, country: pick(pool.length ? pool : avail) };
}

function setState(id: string, patch: Partial<ProxyStatus>) {
  const cur = db.statuses.get(id);
  if (!cur) return;
  const next = { ...cur, ...patch };
  db.statuses.set(id, next);
  emit(EVENTS.statusBatch, [next]);
}

const timers = new Set<ReturnType<typeof setTimeout>>();
function later(ms: number, fn: () => void) {
  const t = setTimeout(() => { timers.delete(t); fn(); }, ms);
  timers.add(t);
}

function bringUp(id: string) {
  const cfg = db.configs.get(id);
  if (!cfg) return;
  setState(id, { state: 'starting', last_error: null, uptime_secs: 0, latency_ms: null, exit: null });
  later(300 + Math.random() * 500, () => setState(id, { state: 'bootstrapping' }));
  later(900 + Math.random() * 900, () => {
    if (db.statuses.get(id)?.state !== 'bootstrapping') return;
    const x = pickExit(cfg);
    if (!x.ok) {
      setState(id, { state: 'failed', last_error: x.reason });
      log('error', 'proxy', `${cfg.name}: ${x.reason}`, id);
      return;
    }
    setState(id, { state: 'healthy', exit: { ip: freshIp(cfg, null), country: x.country }, latency_ms: Math.round(rnd(60, 260)), last_check: Math.floor(Date.now() / 1000), ip_changed_at: Math.floor(Date.now() / 1000) });
    recomputeUnique();
    log('info', 'proxy', `${cfg.name} is healthy (exit ${x.country})`, id);
  });
}

function seedLog() {
  const comps = ['engine', 'proxy', 'health', 'geo', 'storage', 'api'];
  const msgs: Array<[LogLevel, string]> = [
    ['debug', 'circuit pool refilled (4 ready)'], ['info', 'bootstrap step: building circuits'], ['info', 'listener bound'],
    ['warn', 'probe latency above threshold'], ['error', 'circuit build timed out after 3 attempts'], ['info', 'exit country resolved'],
    ['debug', 'health probe scheduled'], ['info', 'settings saved'], ['warn', 'no exit relay for strict policy, endpoint stays failed'],
    ['info', 'profile migrated from schema v0 to v1'], ['debug', 'event queue depth 3/1024'],
  ];
  const now = Date.now();
  for (let i = LOG_COUNT; i > 0; i--) {
    const [level, message] = pick(msgs);
    db.log.push({ ts_ms: now - i * 4200 - Math.floor(rnd(0, 3000)), level, component: pick(comps), proxy: null, message: `${message}${Math.random() < 0.15 ? ' ' + 'x'.repeat(Math.floor(rnd(40, 160))) : ''}` });
  }
  db.log.sort((a, b) => b.ts_ms - a.ts_ms);
  // Deliberately leaky line: the UI must redact it (defence in depth, see lib/activity.ts).
  db.log.unshift({ ts_ms: now - 500, level: 'info', component: 'api', proxy: null, message: 'listener credential password=hunter2 was rejected' });
}

function seed() {
  const names = ['Development', 'Privacy', 'Scraping'];
  db.groups = names.map((name) => ({ id: uid('grp'), name, defaults: {} }));
  db.groups[1]!.defaults = { geo: { allow: ['CH', 'NL', 'SE'], exclude: [], strict: false } };
  db.groups[0]!.defaults = { recovery: { enabled: true, max_attempts: 3, base_backoff_ms: 500, max_backoff_ms: 30000, auto_recover: true } };
  db.geoProfiles = [
    { id: uid('geo'), name: 'EU privacy', policy: { allow: ['CH', 'NL', 'SE', 'DE'], exclude: [], strict: true } },
    { id: uid('geo'), name: 'Not US / UK', policy: { allow: [], exclude: ['US', 'GB'], strict: false } },
    { id: uid('geo'), name: 'Iceland only', policy: { allow: ['IS'], exclude: [], strict: true } },
  ];
  const avail = COUNTRIES.filter((c) => c.available);
  for (let i = 0; i < SEED_COUNT; i++) {
    const id = uid('px');
    const port = 9050 + i;
    const cfg: ProxyConfig = {
      id, name: `Proxy #${i + 1}`, group: i % 4 === 3 ? null : db.groups[i % 3]!.id, listen_ip: '127.0.0.1', listen_port: port,
      protocol: i % 5 === 4 ? 'http_connect' : 'socks5', overrides: {}, allow_external: false, auth: null, auto_start: true,
      unique_exit: true, rotation: i % 6 === 2 ? { interval_secs: 300, sticky: false } : i % 6 === 4 ? { interval_secs: null, sticky: true } : null,
    };
    db.configs.set(id, cfg);
    const r = i % 17;
    const st = emptyStatus(id);
    if (db.engine.state === 'ready' && r !== 5 && r !== 11) {
      const c = pick(avail).code;
      st.state = r === 3 ? 'degraded' : r === 8 && i > 10 ? 'failed' : 'healthy';
      st.exit = { ip: fakeIp(), country: c };
      st.latency_ms = st.state === 'failed' ? null : Math.round(rnd(55, r === 3 ? 520 : 240));
      st.uptime_secs = Math.round(rnd(60, 86400 * 3));
      st.active_connections = Math.floor(rnd(0, 12));
      st.bytes_in = Math.floor(rnd(1e5, 5e8));
      st.bytes_out = Math.floor(rnd(1e4, 5e7));
      st.last_check = Math.floor(Date.now() / 1000) - Math.floor(rnd(1, 50));
      st.ip_changed_at = Math.floor(Date.now() / 1000) - Math.floor(rnd(30, 3000));
      if (st.state === 'failed') { st.last_error = 'Circuit build timed out after 3 attempts'; st.active_connections = 0; st.uptime_secs = 0; st.next_retry_at = Math.floor(Date.now() / 1000) + 45; }
      if (st.state === 'degraded') st.last_error = 'Active probe slower than threshold';
    }
    db.statuses.set(id, st);
  }
  // Demo of a measured duplicate: two serving endpoints that share an exit IP.
  const serving = [...db.statuses.values()].filter((s) => SERVING.includes(s.state) && s.exit?.ip);
  if (serving.length > 6) {
    const a = serving[1]!;
    const b = serving[5]!;
    db.statuses.set(b.id, { ...b, exit: { ...b.exit!, ip: a.exit!.ip } });
  }
  recomputeUnique();
  seedLog();
  log('info', 'engine', 'Dev backend started (fabricated data)');
  if (SEED_COUNT) log('warn', 'health', 'Proxy #4: probe latency above threshold', [...db.configs.keys()][3] ?? null);
}
seed();

const entry = (id: string): ProxyEntry => ({ config: db.configs.get(id)!, status: db.statuses.get(id)! });
const allEntries = () => [...db.configs.keys()].map(entry);

function requireEngineReady() {
  if (db.engine.state !== 'ready') fail('engine', 'Tor engine is not ready. Start the engine first.');
}

function checkConfig(c: ProxyConfig, isNew: boolean) {
  const n = validateName(c.name);
  if (n) fail('invalid_config', 'name must be 1-64 printable characters');
  const p = validatePort(c.listen_port);
  if (p) fail('invalid_config', p === 'portPrivileged' ? 'privileged ports (<1024) are not allowed' : 'listen port must be 1-65535');
  if (isNew && db.configs.size >= db.settings.limits.max_endpoints) fail('limit_exceeded', 'endpoint limit reached');
  const others = [...db.configs.values()];
  const conflict = findPortConflict(c, others);
  if (conflict) fail('port_in_use', `${conflict} already uses port ${c.listen_port}`);
  const loop = c.listen_ip === '::1' || c.listen_ip.startsWith('127.');
  if (!loop && !c.allow_external) fail('invalid_config', 'non-loopback listen address requires explicit external access opt-in');
  if (!loop && !c.auth) fail('invalid_config', 'external access requires authentication');
}

function ids(args?: Record<string, unknown>): string[] {
  return ((args?.ids as string[] | undefined) ?? []).filter((i) => db.configs.has(i));
}

/** Minimal TOML writer for the profile shape (objects, arrays of tables, scalars, scalar arrays). */
function toToml(root: Record<string, unknown>): string {
  const out: string[] = [];
  const scalar = (v: unknown): string => (typeof v === 'string' ? JSON.stringify(v) : Array.isArray(v) ? `[${v.map(scalar).join(', ')}]` : String(v));
  const isTable = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
  const isTables = (v: unknown): v is Record<string, unknown>[] => Array.isArray(v) && v.length > 0 && v.every(isTable);
  const emit = (path: string[], obj: Record<string, unknown>, array: boolean) => {
    if (path.length) out.push('', array ? `[[${path.join('.')}]]` : `[${path.join('.')}]`);
    const entries = Object.entries(obj).filter(([, v]) => v !== null && v !== undefined);
    for (const [k, v] of entries) if (!isTable(v) && !isTables(v)) out.push(`${k} = ${scalar(v)}`);
    for (const [k, v] of entries) {
      if (isTable(v)) emit([...path, k], v, false);
      else if (isTables(v)) v.forEach((row) => emit([...path, k], row, true));
    }
  };
  emit([], root, false);
  return out.join('\n') + '\n';
}

const delay = <T,>(v: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(v), ms));

export async function devInvoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  switch (cmd) {
    case 'engine_status':
      return delay(db.engine);
    case 'engine_start': {
      if (db.engine.state === 'ready') return delay(undefined);
      let pct = 0;
      const step = () => {
        pct += 20;
        if (pct >= 100) {
          db.engine = { state: 'ready' };
          emit(EVENTS.engine, db.engine);
          log('info', 'engine', 'Engine ready');
          for (const [id, c] of db.configs) if (c.auto_start) bringUp(id);
          return;
        }
        db.engine = { state: 'bootstrapping', percent: pct, note: pct < 60 ? 'Loading directory' : 'Building circuits' };
        emit(EVENTS.engine, db.engine);
        later(450, step);
      };
      step();
      return delay(undefined);
    }
    case 'engine_stop': {
      db.engine = { state: 'stopped' };
      emit(EVENTS.engine, db.engine);
      const batch: ProxyStatus[] = [];
      for (const [id, s] of db.statuses) {
        const n = { ...emptyStatus(id), bytes_in: s.bytes_in, bytes_out: s.bytes_out };
        db.statuses.set(id, n);
        batch.push(n);
      }
      emit(EVENTS.statusBatch, batch);
      recomputeUnique();
      log('info', 'engine', 'Engine stopped');
      return delay(undefined);
    }
    case 'engine_refresh_circuits':
      requireEngineReady();
      log('info', 'engine', 'Circuits refreshed');
      return delay(undefined, 400);
    case 'overview': {
      const st = [...db.statuses.values()];
      return delay({
        engine: db.engine,
        running: st.filter((s) => ['ready', 'healthy', 'degraded'].includes(s.state)).length,
        problem: st.filter((s) => ['degraded', 'recovering', 'failed'].includes(s.state)).length,
        total: st.length,
        active_connections: st.reduce((a, s) => a + s.active_connections, 0),
        rate_in_bps: Math.round(db.rateIn),
        rate_out_bps: Math.round(db.rateOut),
      }, 20);
    }
    case 'list_proxies':
      return delay(allEntries(), 80);
    case 'create_proxy': {
      const c = args.config as ProxyConfig;
      checkConfig(c, true);
      const id = uid('px');
      const cfg = { ...c, id };
      db.configs.set(id, cfg);
      db.statuses.set(id, emptyStatus(id));
      log('info', 'proxy', `Created ${cfg.name} on ${cfg.listen_ip}:${cfg.listen_port}`, id);
      return delay(entry(id));
    }
    case 'update_proxy': {
      const c = args.config as ProxyConfig;
      if (!db.configs.has(c.id)) fail('not_found', 'proxy not found');
      checkConfig(c, false);
      db.configs.set(c.id, c);
      log('info', 'proxy', `Updated ${c.name}`, c.id);
      return delay(entry(c.id));
    }
    case 'delete_proxies':
      for (const id of ids(args)) { db.configs.delete(id); db.statuses.delete(id); }
      log('info', 'proxy', `Deleted ${ids(args).length} proxies`);
      return delay(undefined);
    case 'start_proxies':
      requireEngineReady();
      for (const id of ids(args)) if (['stopped', 'failed'].includes(db.statuses.get(id)!.state)) bringUp(id);
      return delay(undefined);
    case 'stop_proxies':
      for (const id of ids(args)) {
        const s = db.statuses.get(id)!;
        setState(id, { ...emptyStatus(id), bytes_in: s.bytes_in, bytes_out: s.bytes_out, state: 'stopping' });
        later(250, () => setState(id, { state: 'stopped' }));
      }
      recomputeUnique();
      return delay(undefined);
    case 'restart_proxies':
      requireEngineReady();
      for (const id of ids(args)) bringUp(id);
      return delay(undefined);
    case 'rotate_ip':
    case 'rotate_ip_all': {
      requireEngineReady();
      const target = cmd === 'rotate_ip_all' ? [...db.configs.keys()] : ids(args);
      const out: RotateResult[] = [];
      for (const id of target) {
        const s = db.statuses.get(id)!;
        if (!SERVING.includes(s.state)) {
          if (cmd === 'rotate_ip') out.push({ id, ok: false, old_ip: null, new_ip: null, attempts: 0, unique: null, pending: false, error: 'endpoint is not running' });
          continue;
        }
        const cfg = db.configs.get(id)!;
        const old = s.exit?.ip ?? null;
        const ip = freshIp(cfg, old);
        db.statuses.set(id, { ...s, exit: { ip, country: s.exit?.country ?? null }, ip_changed_at: Math.floor(Date.now() / 1000), last_check: Math.floor(Date.now() / 1000) });
        log('info', 'rotation', `${cfg.name}: new IP: ${old ?? '?'} -> ${ip} (1 attempt(s))`, id);
        out.push({ id, ok: true, old_ip: old, new_ip: ip, attempts: 1, unique: null, pending: false, error: null });
      }
      recomputeUnique();
      for (const r of out) if (r.ok) r.unique = db.statuses.get(r.id)?.exit_unique ?? null;
      emit(EVENTS.statusBatch, out.filter((r) => r.ok).map((r) => db.statuses.get(r.id)!));
      return delay(out, 350);
    }
    case 'suggest_port': {
      const used = new Set([...db.configs.values()].map((c) => c.listen_port));
      let p = 9050;
      while (used.has(p)) p++;
      return delay(p, 30);
    }
    case 'set_proxy_secret':
      db.secrets.add(String(args.secret_ref));
      return delay(undefined);
    case 'list_groups':
      return delay(db.groups.slice());
    case 'upsert_group': {
      const g = args.group as GroupConfig;
      const n = validateName(g.name);
      if (n) fail('invalid_config', 'group name must be 1-64 printable characters');
      if (db.groups.some((x) => x.id !== g.id && x.name.trim().toLowerCase() === g.name.trim().toLowerCase())) fail('invalid_config', `group name "${g.name}" is already used`);
      const i = db.groups.findIndex((x) => x.id === g.id);
      if (i >= 0) db.groups[i] = g; else db.groups.push(g);
      return delay(g);
    }
    case 'delete_group': {
      db.groups = db.groups.filter((g) => g.id !== args.id);
      for (const [id, c] of db.configs) if (c.group === args.id) db.configs.set(id, { ...c, group: null });
      log('info', 'proxy', 'Group deleted; members are now ungrouped');
      return delay(undefined);
    }
    case 'list_countries':
      // Like the Arti backend: the exit list comes from the live directory, so it is unknown until the engine is ready.
      if (db.engine.state !== 'ready' || COUNTRIES_MODE === 'error') fail('engine', 'The Tor directory is not available yet, so exit countries are unknown.');
      return delay(COUNTRIES_MODE === 'none' ? COUNTRIES.map((c) => ({ ...c, available: false })) : COUNTRIES);
    case 'list_geo_profiles':
      return delay(db.geoProfiles.slice());
    case 'upsert_geo_profile': {
      const p = args.profile as GeoProfile;
      if (validateName(p.name)) fail('invalid_config', 'profile name must be 1-64 printable characters');
      if (p.policy.allow.some((c) => p.policy.exclude.includes(c))) fail('invalid_config', 'a country cannot be both allowed and excluded');
      if (db.geoProfiles.some((x) => x.id !== p.id && x.name.trim().toLowerCase() === p.name.trim().toLowerCase())) fail('invalid_config', `profile name "${p.name}" is already used`);
      const i = db.geoProfiles.findIndex((x) => x.id === p.id);
      if (i >= 0) db.geoProfiles[i] = p; else db.geoProfiles.push(p);
      return delay(p);
    }
    case 'delete_geo_profile':
      db.geoProfiles = db.geoProfiles.filter((p) => p.id !== args.id);
      return delay(undefined);
    case 'geoip_status':
      return delay(db.geoip);
    case 'geoip_check_now': {
      // Simulated check: "updating" for a moment, then a newer build is announced (toast).
      const wasMissing = !db.geoip.version;
      db.geoip = { ...db.geoip, state: wasMissing ? 'downloading' : 'updating', error: null, waiting_for_tor: false };
      emit(EVENTS.geoip, db.geoip);
      setTimeout(() => {
        db.geoip = { ...geoipReady(), last_checked: Math.floor(Date.now() / 1000), last_updated: Math.floor(Date.now() / 1000) };
        emit(EVENTS.geoip, db.geoip);
        emit(EVENTS.geoipUpdated, { version: db.geoip.version, build_epoch: db.geoip.build_epoch });
        log('info', 'geoip', `GeoIP database updated automatically (build ${db.geoip.version})`);
      }, 1500);
      return delay(db.geoip);
    }
    case 'system_status':
      return delay(sim.status());
    case 'system_connect':
      return delay(simGuard(() => sim.connect(args.mode as ConnectMode | undefined)));
    case 'system_disconnect':
      return delay(sim.disconnect(Boolean(args.restore_network)));
    case 'system_restore':
      return delay(sim.restore());
    case 'system_set_protection':
      return delay(sim.setProtection(Boolean(args.enabled)));
    case 'system_refresh_lanes':
      return delay(simGuard(() => sim.refreshLanes(args.ids as number[] | undefined)));
    case 'system_helper_status':
      return delay(devHelperStatus());
    case 'system_install_helper':
    case 'system_uninstall_helper': {
      const op = cmd === 'system_install_helper' ? 'install' : 'uninstall';
      emit('cirquora://helper-install', { op, phase: 'authorizing', message: null, code: null });
      setTimeout(() => {
        sim.setHelperInstalled(op === 'install');
        emit('cirquora://helper-install', { op, phase: 'done', message: null, code: null });
      }, 600);
      return new Promise((r) => setTimeout(() => r(devHelperStatus()), 650));
    }
    case 'system_settings_get':
      return delay(db.settings.system);
    case 'system_settings_set':
      return delay(simGuard(() => sim.applySettings(normalizeSystemSettings(args.settings as Partial<SystemSettings>))));
    case 'get_settings':
      return delay(db.settings);
    case 'set_settings': {
      const next = args.settings as AppSettings;
      if (next.health_interval_secs < 5 || next.health_interval_secs > 3600) fail('invalid_config', 'health_interval_secs must be 5-3600');
      if (next.api_port < 1024 || next.api_port > 65535) fail('invalid_config', 'api_port must be 1024-65535');
      if (Object.values(next.limits).some((v) => !Number.isInteger(v) || v < 1)) fail('invalid_config', 'limits must be positive integers');
      db.settings = { ...next, telemetry: false, system: db.settings.system };
      simGuard(() => sim.applySettings(normalizeSystemSettings(next.system)));
      log('info', 'storage', 'Settings saved');
      return delay(db.settings);
    }
    case 'shell_info':
      return delay({ backend: 'embedded', version: 'dev', note: null, tray_available: true });
    case 'open_external': {
      const url = String(args.url ?? '');
      if (!/^https:\/\//.test(url)) fail('invalid_config', 'this link is not allowed');
      window.open(url, '_blank', 'noopener,noreferrer');
      return delay(undefined);
    }
    case 'get_shell_prefs':
      return delay(db.shellPrefs);
    case 'set_shell_prefs':
      db.shellPrefs = { close_to_tray: Boolean((args.prefs as { close_to_tray?: unknown } | undefined)?.close_to_tray) };
      return delay(db.shellPrefs);
    case 'stop_background_service':
      return fail('unsupported', 'No background service in the dev backend.');
    case 'activity_query': {
      const q = args as unknown as ActivityQuery;
      const rank: Record<LogLevel, number> = { debug: 0, info: 1, warn: 2, error: 3 };
      const s = q.search?.toLowerCase();
      return delay(
        db.log
          .filter((e) => (!q.level || rank[e.level] >= rank[q.level]) && (!q.component || e.component === q.component) && (!s || e.message.toLowerCase().includes(s)))
          .slice(0, q.limit),
      );
    }
    case 'export_diagnostics':
      return delay(JSON.stringify({
        app: 'cirquora', dev_backend: true, generated_at: new Date().toISOString(), engine: db.engine,
        counts: { proxies: db.configs.size, groups: db.groups.length, geo_profiles: db.geoProfiles.length },
        settings: { ...db.settings }, limits: db.settings.limits,
        recent_events: db.log.slice(0, 50).map((e) => ({ ...e, message: e.message.replace(/(password|secret|token)\s*[=:]\s*\S+/gi, '$1=[redacted]') })),
      }, null, 2));
    case 'export_profile': {
      const profile = { schema_version: 1, settings: db.settings, groups: db.groups, proxies: [...db.configs.values()], geo_profiles: db.geoProfiles };
      return delay(args.format === 'toml' ? toToml(profile) : JSON.stringify(profile, null, 2));
    }
    case 'import_profile': {
      const text = String(args.text ?? '').trim();
      if (!text.startsWith('{')) fail('invalid_config', 'The dev backend imports JSON profiles only; TOML is handled by the real core.');
      let doc: Record<string, unknown>;
      try { doc = JSON.parse(text) as Record<string, unknown>; } catch { return fail('invalid_config', 'profile is not valid JSON'); }
      const ver = doc.schema_version;
      if (typeof ver !== 'number') return fail('invalid_config', 'schema_version must be a non-negative integer');
      if (ver > 1) fail('invalid_config', `profile schema_version ${ver} is newer than this build supports (1)`);
      for (const g of (doc.groups as GroupConfig[] | undefined) ?? []) if (!db.groups.some((x) => x.id === g.id)) db.groups.push(g);
      for (const g of (doc.geo_profiles as GeoProfile[] | undefined) ?? []) if (!db.geoProfiles.some((x) => x.id === g.id)) db.geoProfiles.push(g);
      for (const c of (doc.proxies as ProxyConfig[] | undefined) ?? []) {
        if (db.configs.has(c.id)) continue;
        checkConfig(c, true);
        db.configs.set(c.id, c);
        db.statuses.set(c.id, emptyStatus(c.id));
      }
      if (doc.settings) db.settings = { ...(doc.settings as AppSettings), telemetry: false, system: normalizeSystemSettings((doc.settings as Partial<AppSettings>).system) };
      log('info', 'storage', 'Profile imported');
      return delay(undefined, 150);
    }
    default:
      return fail('unknown_command', `Unknown command: ${cmd}`);
  }
}

export function devListen(event: string, cb: Listener): () => void {
  let set = listeners.get(event);
  if (!set) listeners.set(event, (set = new Set()));
  set.add(cb);
  return () => set.delete(cb);
}

setInterval(() => sim.tick(250), 250);

// ~4 Hz simulation of live counters; coalesced into a single batch like the real shell does.
let last = Date.now();
setInterval(() => {
  const now = Date.now();
  const dt = (now - last) / 1000;
  last = now;
  const batch: ProxyStatus[] = [];
  let rin = 0;
  let rout = 0;
  for (const [id, s] of db.statuses) {
    if (s.state !== 'healthy' && s.state !== 'degraded') continue;
    const busy = s.active_connections > 0;
    const dIn = busy ? rnd(0, 80_000) * dt : 0;
    const dOut = busy ? rnd(0, 12_000) * dt : 0;
    rin += dIn / dt;
    rout += dOut / dt;
    if (Math.random() < 0.18) {
      const lat = Math.max(20, Math.round((s.latency_ms ?? 120) + rnd(-18, 18)));
      const next: ProxyStatus = {
        ...s,
        latency_ms: lat,
        uptime_secs: s.uptime_secs + Math.round(dt),
        active_connections: Math.max(0, s.active_connections + (Math.random() < 0.5 ? -1 : 1)),
        bytes_in: s.bytes_in + Math.round(dIn),
        bytes_out: s.bytes_out + Math.round(dOut),
        last_check: Math.floor(now / 1000),
      };
      db.statuses.set(id, next);
      batch.push(next);
    }
  }
  db.rateIn = rin;
  db.rateOut = rout;
  if (batch.length) emit(EVENTS.statusBatch, batch);
}, 250);

// Occasional simulated events so the live Activity feed has something to show.
setInterval(() => {
  if (db.engine.state !== 'ready' || db.configs.size === 0) return;
  const cfg = pick([...db.configs.values()]);
  const r = Math.random();
  if (r < 0.6) log('debug', 'health', `${cfg.name}: probe ok (${Math.round(rnd(60, 300))} ms)`, cfg.id);
  else if (r < 0.9) log('info', 'proxy', `${cfg.name}: circuit rotated`, cfg.id);
  else log('warn', 'health', `${cfg.name}: probe latency above threshold`, cfg.id);
}, 3500);
