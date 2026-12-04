/**
 * DEV-ONLY demo backend for the Statistics screen. EVERYTHING here is fabricated and deterministic (seeded PRNG);
 * it is reached only through a guarded dynamic import in `../stats.ts` (`import.meta.env.DEV && !Tauri`), so it is
 * tree-shaken from production bundles, and the UI labels it as demo data.
 *
 * One consistent model: hourly records (hour x exit IP x endpoint) are generated once; every number the screen shows
 * (totals, series, countries, ASNs, top exits, table, heatmap, histogram, endpoints, uniqueness) is an aggregation
 * of those records, so all sums match.
 *
 * URL knobs (comma-separated, e.g. `?stats=slow,nonetwork`): empty | disabled | error | slow | nonetwork.
 */
import type {
  AsnStat,
  CountryStat,
  EndpointStat,
  ExitIpStat,
  ExitSort,
  Histogram,
  NetworkInfo,
  StatsExitIpsArgs,
  StatsExportFormat,
  StatsOverview,
  StatsRange,
  StatsReport,
  StatsSettings,
  StatsTotals,
  TimePoint,
} from '../stats';
import { STATS_EVENT, STATS_RETENTION_DEFAULT_DAYS, validateStatsSettings } from '../stats';

export { STATS_EVENT };
export const DEMO_DAYS = 64;
export const DEMO_EXIT_IPS = 800;
export const LATENCY_BOUNDS = [350, 800];

// ---------------------------------------------------------------- PRNG

export function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// ---------------------------------------------------------------- reference data (plausible, not authoritative)

const COUNTRY_WEIGHTS: Array<[string, number]> = [
  ['DE', 20], ['NL', 9], ['US', 8], ['FR', 7], ['SE', 5], ['CH', 5], ['RO', 4], ['GB', 4], ['AT', 3], ['FI', 3],
  ['CA', 3], ['LU', 3], ['PL', 3], ['MD', 2], ['IS', 2], ['NO', 2], ['CZ', 2], ['IT', 2], ['BG', 2], ['ES', 1.5],
  ['LT', 1.5], ['UA', 1.5], ['JP', 1.5], ['SG', 1.5], ['HK', 1], ['LV', 1], ['DK', 1], ['BE', 1], ['AU', 1], ['BR', 0.6],
];

const ASNS: Array<{ asn: number; org: string; countries: string[]; prefix: [number, number] }> = [
  { asn: 24940, org: 'Hetzner Online GmbH', countries: ['DE', 'FI'], prefix: [95, 216] },
  { asn: 16276, org: 'OVH SAS', countries: ['FR', 'DE', 'PL', 'CA', 'GB'], prefix: [51, 15] },
  { asn: 9009, org: 'M247 Europe SRL', countries: ['RO', 'GB', 'DE', 'NL', 'CH', 'SE', 'US', 'AT', 'PL'], prefix: [185, 156] },
  { asn: 60729, org: 'Zwiebelfreunde e.V.', countries: ['DE', 'NL'], prefix: [185, 220] },
  { asn: 197540, org: 'netcup GmbH', countries: ['DE', 'AT'], prefix: [46, 38] },
  { asn: 51396, org: 'Pfcloud UG', countries: ['DE', 'NL'], prefix: [195, 189] },
  { asn: 208294, org: 'Cloud Brokers Ltd', countries: ['NL', 'US', 'IS', 'LU'], prefix: [109, 70] },
  { asn: 14061, org: 'DigitalOcean, LLC', countries: ['US', 'NL', 'GB', 'DE', 'SG', 'CA'], prefix: [167, 99] },
  { asn: 53667, org: 'FranTech Solutions', countries: ['US', 'LU', 'CA'], prefix: [198, 98] },
  { asn: 43350, org: 'NForce Entertainment B.V.', countries: ['NL', 'US'], prefix: [193, 29] },
  { asn: 49981, org: 'WorldStream B.V.', countries: ['NL'], prefix: [31, 204] },
  { asn: 210083, org: 'Privex Inc.', countries: ['SE', 'US', 'NO', 'IS'], prefix: [185, 130] },
  { asn: 8100, org: 'QuadraNet Enterprises LLC', countries: ['US'], prefix: [104, 244] },
  { asn: 8473, org: 'Bahnhof AB', countries: ['SE'], prefix: [213, 164] },
  { asn: 8426, org: 'ClaraNET Ltd', countries: ['GB', 'FR'], prefix: [89, 234] },
  { asn: 59432, org: 'Flokinet Ltd', countries: ['RO', 'IS', 'BG', 'MD'], prefix: [185, 100] },
  { asn: 30823, org: 'Combahton GmbH', countries: ['DE', 'CZ', 'AT', 'IT', 'ES'], prefix: [77, 91] },
  { asn: 200651, org: 'FlokiNET Iceland', countries: ['IS', 'LT', 'LV', 'UA'], prefix: [82, 221] },
  { asn: 3303, org: 'Swisscom (Schweiz) AG', countries: ['CH', 'IT'], prefix: [178, 197] },
  { asn: 64428, org: 'Hostkey Ltd', countries: ['NL', 'JP', 'HK', 'AU', 'BR', 'DK', 'BE', 'NO'], prefix: [45, 66] },
];

const ENDPOINT_NAMES = ['Browser', 'Downloads', 'Scraper pool A', 'Scraper pool B', 'Messenger', 'CLI tools', 'Lane group 1', 'Lane group 2', 'Test bench', 'Mail client'];

// ---------------------------------------------------------------- model

export interface Rec {
  /** Unix seconds, hour-aligned. */
  ts: number;
  ip: number;
  ep: number;
  bin: number;
  bout: number;
  conns: number;
  used: number;
  secs: number;
  ok: number;
  failed: number;
  lat: [number, number, number];
  dup: number;
}
export interface HourInfo {
  ts: number;
  up: number;
}
export interface DemoModel {
  ips: Array<{ ip: string; country: string; asn: number; org: string; city: string | null }>;
  endpoints: Array<{ id: string; name: string }>;
  recs: Rec[];
  hours: HourInfo[];
  /** Unix seconds of the first record. */
  since: number;
}

function pickWeighted<T>(rnd: () => number, items: Array<[T, number]>): T {
  const total = items.reduce((s, [, w]) => s + w, 0);
  let r = rnd() * total;
  for (const [v, w] of items) {
    r -= w;
    if (r <= 0) return v;
  }
  return items[items.length - 1]![0];
}

const CITIES: Record<string, string[]> = {
  DE: ['Falkenstein', 'Nuremberg', 'Frankfurt', 'Berlin'], NL: ['Amsterdam', 'Rotterdam'], US: ['New York', 'Dallas', 'Seattle', 'Chicago'],
  FR: ['Roubaix', 'Paris', 'Gravelines'], SE: ['Stockholm'], CH: ['Zurich'], RO: ['Bucharest'], GB: ['London'], FI: ['Helsinki'],
};

/** Pure and deterministic for a given `(seed, endTs)`. `endTs` = unix seconds of the end of the data (hour-aligned). */
export function buildDemoModel(seed: number, endTs: number, days = DEMO_DAYS, nIps = DEMO_EXIT_IPS): DemoModel {
  const rnd = mulberry32(seed);
  const HOUR = 3600;
  const startTs = Math.floor(endTs / HOUR) * HOUR - days * 24 * HOUR;
  const totalHours = days * 24;

  // Exit IPs: unique addresses, country, ASN; discovery days follow a decaying curve (many early, fewer later).
  const used = new Set<string>();
  const ipsRaw = Array.from({ length: nIps }, () => {
    const country = pickWeighted(rnd, COUNTRY_WEIGHTS);
    const pool = ASNS.filter((a) => a.countries.includes(country));
    const a = (pool.length ? pool[Math.floor(rnd() * pool.length)] : ASNS[2])!;
    let ip: string;
    do {
      ip = `${a.prefix[0]}.${a.prefix[1]! + (rnd() < 0.5 ? 0 : 1)}.${Math.floor(rnd() * 256)}.${1 + Math.floor(rnd() * 254)}`;
    } while (used.has(ip));
    used.add(ip);
    const cities = CITIES[country];
    // Discovery hour: exponential decay with a floor so new exits keep appearing.
    const u = rnd();
    const day = rnd() < 0.22 ? Math.floor(rnd() * days) : Math.min(days - 1, Math.floor(-Math.log(1 - u * 0.97) * 14));
    const firstHour = Math.min(totalHours - 1, day * 24 + Math.floor(rnd() * 24));
    return { ip, country, asn: a.asn, org: a.org, city: cities ? (cities[Math.floor(rnd() * cities.length)] ?? null) : null, firstHour, w: 0 };
  });
  ipsRaw.sort((x, y) => x.firstHour - y.firstHour);
  // Popularity: Zipf-like over a random rank, independent of discovery time.
  const ranks = Array.from({ length: nIps }, (_, i) => i);
  for (let i = nIps - 1; i > 0; i--) {
    const j = Math.floor(rnd() * (i + 1));
    [ranks[i], ranks[j]] = [ranks[j]!, ranks[i]!];
  }
  ipsRaw.forEach((r, i) => (r.w = 1 / Math.pow(ranks[i]! + 3, 0.85)));
  const cum: number[] = [];
  ipsRaw.reduce((s, r, i) => (cum[i] = s + r.w), 0);

  const endpoints = ENDPOINT_NAMES.map((name, i) => ({ id: `ep-${i + 1}`, name }));
  const epWeights: Array<[number, number]> = endpoints.map((_, i) => [i, 1 / (i + 1.4)]);

  const recs: Rec[] = [];
  const hours: HourInfo[] = [];
  let avail = 0;
  for (let h = 0; h < totalHours; h++) {
    const ts = startTs + h * HOUR;
    while (avail < nIps && ipsRaw[avail]!.firstHour <= h) avail++;
    const hod = h % 24;
    const dow = (Math.floor(ts / 86400) + 3) % 7; // 0 = Monday (UTC)
    const dayPattern = hod >= 8 && hod <= 23 ? 0.5 + 0.5 * Math.sin(((hod - 8) / 16) * Math.PI) : 0.08;
    const weekend = dow >= 5 ? 0.6 : 1;
    // The client is offline some nights and for a stretch of one day: no records, no uptime.
    const day = Math.floor(h / 24);
    const offline = (hod < 6 && (day * 7 + hod) % 5 === 0) || day === Math.floor(days * 0.4);
    if (offline || avail === 0) {
      hours.push({ ts, up: 0 });
      continue;
    }
    hours.push({ ts, up: hod < 6 && rnd() < 0.5 ? Math.floor(1200 + rnd() * 2400) : HOUR });
    const intensity = dayPattern * weekend * (0.7 + rnd() * 0.6);
    const n = Math.max(0, Math.round(intensity * 7 + rnd() * 1.2));
    const chosen = new Set<number>();
    // Newly discovered exits always appear in their discovery hour (so first_seen is exact).
    for (let i = 0; i < avail && ipsRaw[i]!.firstHour === h; i++) chosen.add(i);
    for (let k = 0; k < n; k++) {
      const r = rnd() * cum[avail - 1]!;
      let lo = 0;
      let hi = avail - 1;
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (cum[mid]! < r) lo = mid + 1;
        else hi = mid;
      }
      chosen.add(lo);
    }
    for (const ip of chosen) {
      const ep = pickWeighted(rnd, epWeights);
      const mb = Math.exp(Math.log(9) + rnd() * 2.2 - 0.8) * (0.3 + dayPattern) * weekend;
      const bin = Math.round(mb * 1024 * 1024 * (0.8 + rnd() * 0.4));
      const bout = Math.round(bin * (0.05 + rnd() * 0.1));
      const conns = Math.max(1, Math.round(bin / (160_000 + rnd() * 900_000)));
      const usedN = 1 + (rnd() < 0.35 ? 1 : 0);
      const probes = 2 + Math.floor(rnd() * 5);
      const failed = rnd() < 0.05 ? 1 : 0;
      const lat: [number, number, number] = [0, 0, 0];
      for (let p = 0; p < probes - failed; p++) {
        const l = rnd();
        lat[l < 0.62 ? 0 : l < 0.9 ? 1 : 2]++;
      }
      recs.push({
        ts, ip, ep, bin, bout, conns, used: usedN,
        secs: Math.round(600 + rnd() * 3000),
        ok: probes - failed, failed, lat,
        dup: rnd() < 0.025 ? 1 : 0,
      });
    }
  }
  const ips = ipsRaw.map((r) => ({ ip: r.ip, country: r.country, asn: r.asn, org: r.org, city: r.city }));
  return { ips, endpoints, recs, hours, since: recs.length ? recs[0]!.ts : endTs };
}

// ---------------------------------------------------------------- aggregation

const RANGE_SECS: Record<StatsRange, number> = { day: 86400, week: 7 * 86400, month: 30 * 86400, year: 365 * 86400, all: Infinity };

export function bucketFor(range: StatsRange, spanSecs: number): number {
  if (range === 'day' || range === 'week') return 3600;
  if (range === 'all' && spanSecs > 400 * 86400) return 7 * 86400;
  return 86400;
}

export function emptyTotals(): StatsTotals {
  return { bytes_in: 0, bytes_out: 0, connections: 0, sessions: 0, engine_uptime_secs: 0, identity_changes: 0, probes_ok: 0, probes_failed: 0, exit_ips_seen: 0, countries_seen: 0, asns_seen: 0, duplicate_unresolved: 0 };
}

const SORT_KEY: Record<ExitSort, (r: ExitIpStat) => number> = {
  traffic: (r) => r.bytes_in + r.bytes_out,
  times_used: (r) => r.times_used,
  seconds_used: (r) => r.seconds_used,
  last_seen: (r) => r.last_seen,
};

/** Descending by the key; ties broken by IP so paging is stable. */
export function sortExits(rows: ExitIpStat[], sort: ExitSort): ExitIpStat[] {
  const k = SORT_KEY[sort];
  return [...rows].sort((a, b) => k(b) - k(a) || (a.ip < b.ip ? -1 : a.ip > b.ip ? 1 : 0));
}

/** Case-insensitive match on IP, country code, ASN number ("AS24940" / "24940"), organisation and city. */
export function matchesExit(r: ExitIpStat, q: string): boolean {
  const s = q.trim().toLowerCase();
  if (!s) return true;
  if (r.ip.toLowerCase().includes(s)) return true;
  if (r.country && r.country.toLowerCase() === s) return true;
  if (r.asn != null && (`as${r.asn}`.includes(s) || String(r.asn).includes(s))) return true;
  if (r.asn_org && r.asn_org.toLowerCase().includes(s)) return true;
  return !!r.city && r.city.toLowerCase().includes(s);
}

export interface DemoOptions {
  seed?: number;
  endTs?: number;
  days?: number;
  nIps?: number;
  settings?: StatsSettings;
  /** Start with no data ("collection just started"). */
  empty?: boolean;
  noNetwork?: boolean;
  failing?: boolean;
  slowMs?: number;
}

export function createStatsDemo(opts: DemoOptions = {}) {
  const endTs = opts.endTs ?? Math.floor(Date.now() / 3600_000) * 3600;
  let model = buildDemoModel(opts.seed ?? 20261204, endTs, opts.days, opts.nIps);
  let settings: StatsSettings = opts.settings ?? { enabled: true, retention_days: STATS_RETENTION_DEFAULT_DAYS };
  let since: number | null = opts.empty ? endTs - 95 : model.since;
  if (opts.empty) model = { ...model, recs: [], hours: [] };
  const listeners = new Set<() => void>();
  let tableCache: ExitIpStat[] | null = null;
  const emit = () => listeners.forEach((l) => l());

  const network = (): NetworkInfo =>
    opts.noNetwork
      ? { relays_known: null, exit_relays_known: null, exit_countries_known: null, taken_at: null }
      : { relays_known: 7412, exit_relays_known: 2086, exit_countries_known: 78, taken_at: endTs - 600 };

  /** All-time aggregate per exit IP (the table is not range-bound). */
  function allExits(): ExitIpStat[] {
    if (tableCache) return tableCache;
    const map = new Map<number, ExitIpStat>();
    for (const r of model.recs) {
      let e = map.get(r.ip);
      if (!e) {
        const m = model.ips[r.ip]!;
        e = { ip: m.ip, country: m.country, asn: m.asn, asn_org: m.org, city: m.city, first_seen: r.ts, last_seen: r.ts + 3599, times_used: 0, seconds_used: 0, bytes_in: 0, bytes_out: 0, connections: 0 };
        map.set(r.ip, e);
      }
      e.last_seen = Math.max(e.last_seen, r.ts + 3599);
      e.first_seen = Math.min(e.first_seen, r.ts);
      e.times_used += r.used;
      e.seconds_used += r.secs;
      e.bytes_in += r.bin;
      e.bytes_out += r.bout;
      e.connections += r.conns;
    }
    tableCache = [...map.values()];
    return tableCache;
  }

  function report(range: StatsRange, sort: ExitSort, limit: number, tzMin: number): StatsReport {
    const from = endTs - RANGE_SECS[range];
    const recs = model.recs.filter((r) => r.ts >= from);
    const hrs = model.hours.filter((h) => h.ts >= from);
    const span = recs.length ? endTs - recs[0]!.ts : 0;
    const bucket = bucketFor(range, span);

    const totals = emptyTotals();
    const ipSet = new Set<number>();
    const countrySet = new Set<string>();
    const asnSet = new Set<number>();
    const lat: [number, number, number] = [0, 0, 0];
    const heat = Array.from({ length: 7 }, () => new Array<number>(24).fill(0));
    const byBucket = new Map<number, TimePoint & { set: Set<number> }>();
    const byCountry = new Map<string, CountryStat & { set: Set<number> }>();
    const byAsn = new Map<number, AsnStat & { set: Set<number> }>();
    const byEp = new Map<number, EndpointStat>();
    const perIp = new Map<number, ExitIpStat>();

    const bucketStart = (ts: number) => Math.floor(ts / bucket) * bucket;
    const first = recs.length ? bucketStart(recs[0]!.ts) : bucketStart(endTs - 3600);
    for (let b = first; b <= bucketStart(endTs - 1); b += bucket) byBucket.set(b, { ts: b, bytes_in: 0, bytes_out: 0, connections: 0, identity_changes: 0, distinct_exits: 0, set: new Set() });

    for (const r of recs) {
      const m = model.ips[r.ip]!;
      totals.bytes_in += r.bin;
      totals.bytes_out += r.bout;
      totals.connections += r.conns;
      totals.identity_changes += r.used;
      totals.probes_ok += r.ok;
      totals.probes_failed += r.failed;
      totals.duplicate_unresolved += r.dup;
      ipSet.add(r.ip);
      countrySet.add(m.country);
      asnSet.add(m.asn);
      lat[0] += r.lat[0];
      lat[1] += r.lat[1];
      lat[2] += r.lat[2];
      const local = r.ts + tzMin * 60;
      const wd = (Math.floor(local / 86400) + 3) % 7;
      heat[wd]![Math.floor((local % 86400) / 3600)]! += r.bin + r.bout;
      const p = byBucket.get(bucketStart(r.ts))!;
      p.bytes_in += r.bin;
      p.bytes_out += r.bout;
      p.connections += r.conns;
      p.identity_changes += r.used;
      p.set.add(r.ip);
      let c = byCountry.get(m.country);
      if (!c) byCountry.set(m.country, (c = { country: m.country, exit_ips: 0, times_used: 0, bytes_in: 0, bytes_out: 0, set: new Set() }));
      c.set.add(r.ip);
      c.times_used += r.used;
      c.bytes_in += r.bin;
      c.bytes_out += r.bout;
      let a = byAsn.get(m.asn);
      if (!a) byAsn.set(m.asn, (a = { asn: m.asn, org: m.org, exit_ips: 0, times_used: 0, bytes_in: 0, bytes_out: 0, set: new Set() }));
      a.set.add(r.ip);
      a.times_used += r.used;
      a.bytes_in += r.bin;
      a.bytes_out += r.bout;
      let e = byEp.get(r.ep);
      if (!e) byEp.set(r.ep, (e = { id: model.endpoints[r.ep]!.id, name: model.endpoints[r.ep]!.name, bytes_in: 0, bytes_out: 0, connections: 0, identity_changes: 0 }));
      e.bytes_in += r.bin;
      e.bytes_out += r.bout;
      e.connections += r.conns;
      e.identity_changes += r.used;
      let x = perIp.get(r.ip);
      if (!x) perIp.set(r.ip, (x = { ip: m.ip, country: m.country, asn: m.asn, asn_org: m.org, city: m.city, first_seen: r.ts, last_seen: r.ts + 3599, times_used: 0, seconds_used: 0, bytes_in: 0, bytes_out: 0, connections: 0 }));
      x.last_seen = Math.max(x.last_seen, r.ts + 3599);
      x.times_used += r.used;
      x.seconds_used += r.secs;
      x.bytes_in += r.bin;
      x.bytes_out += r.bout;
      x.connections += r.conns;
    }
    let prevUp = 0;
    for (const h of hrs) {
      totals.engine_uptime_secs += h.up;
      if (h.up > 0 && prevUp === 0) totals.sessions++;
      prevUp = h.up;
    }
    totals.exit_ips_seen = ipSet.size;
    totals.countries_seen = countrySet.size;
    totals.asns_seen = asnSet.size;

    const points: TimePoint[] = [...byBucket.values()].map(({ set, ...p }) => ({ ...p, distinct_exits: set.size }));
    const countries = [...byCountry.values()].map(({ set, ...c }) => ({ ...c, exit_ips: set.size })).sort((a, b) => b.bytes_in + b.bytes_out - (a.bytes_in + a.bytes_out));
    const asns = [...byAsn.values()].map(({ set, ...c }) => ({ ...c, exit_ips: set.size })).sort((a, b) => b.bytes_in + b.bytes_out - (a.bytes_in + a.bytes_out)).slice(0, 50);
    const endpoints = [...byEp.values()].sort((a, b) => b.bytes_in + b.bytes_out - (a.bytes_in + a.bytes_out)).slice(0, 10);
    const latency: Histogram = { bounds: [...LATENCY_BOUNDS], counts: lat };
    const overview: StatsOverview = {
      collecting: settings.enabled,
      since,
      totals,
      network: network(),
      live_exit_ips: settings.enabled && model.recs.length ? 9 : 0,
    };
    return {
      range,
      overview,
      series: { range, bucket_secs: bucket, points },
      top_exits: sortExits([...perIp.values()], sort).slice(0, limit),
      countries,
      asns,
      latency,
      heatmap: { bytes: heat },
      top_endpoints: endpoints,
      uniqueness_success_rate: totals.identity_changes > 0 ? 1 - totals.duplicate_unresolved / totals.identity_changes : null,
    };
  }

  function exitIps(a: StatsExitIpsArgs): ExitIpStat[] {
    const rows = sortExits(allExits().filter((r) => matchesExit(r, a.search)), a.sort);
    return rows.slice(a.offset, a.offset + a.limit);
  }

  function exportText(format: StatsExportFormat): string {
    const rows = sortExits(allExits(), 'traffic');
    if (format === 'json') {
      return JSON.stringify({ demo: true, generated_at: endTs, since, settings, exit_ips: rows }, null, 2);
    }
    const q = (v: string | number | null) => (v == null ? '' : `"${String(v).replace(/"/g, '""')}"`);
    const head = 'ip,country,asn,asn_org,city,first_seen,last_seen,times_used,seconds_used,bytes_in,bytes_out,connections';
    return [head, ...rows.map((r) => [r.ip, r.country, r.asn, r.asn_org, r.city, r.first_seen, r.last_seen, r.times_used, r.seconds_used, r.bytes_in, r.bytes_out, r.connections].map(q).join(','))].join('\n');
  }

  function reset() {
    model = { ...model, recs: [], hours: [] };
    tableCache = null;
    since = endTs;
    emit();
  }

  function applySettings(s: StatsSettings) {
    if (validateStatsSettings(s).length) throw { code: 'invalid_config', message: 'stats retention_days must be 7-3650' };
    settings = { ...s };
    const cutoff = endTs - s.retention_days * 86400;
    if (model.recs.some((r) => r.ts < cutoff)) {
      model = { ...model, recs: model.recs.filter((r) => r.ts >= cutoff), hours: model.hours.filter((h) => h.ts >= cutoff) };
      tableCache = null;
      since = model.recs.length ? model.recs[0]!.ts : since;
    }
    emit();
  }

  return {
    report, exitIps, exportText, reset, applySettings,
    overview: () => report('all', 'traffic', 1, 0).overview,
    get settings() { return settings; },
    get model() { return model; },
    onUpdate: (cb: () => void) => { listeners.add(cb); return () => { listeners.delete(cb); }; },
    opts,
  };
}

// ---------------------------------------------------------------- dev dispatch (used by ../stats.ts)

function knobs(): Set<string> {
  try {
    return new Set((new URLSearchParams(globalThis.location?.search ?? '').get('stats') ?? '').split(',').filter(Boolean));
  } catch {
    return new Set();
  }
}

let demo: ReturnType<typeof createStatsDemo> | null = null;
function get() {
  if (!demo) {
    const k = knobs();
    demo = createStatsDemo({
      empty: k.has('empty'),
      noNetwork: k.has('nonetwork'),
      failing: k.has('error'),
      slowMs: k.has('slow') ? 1800 : 120,
      settings: { enabled: !k.has('disabled'), retention_days: STATS_RETENTION_DEFAULT_DAYS },
    });
  }
  return demo;
}

/** For tests: forget the singleton so URL knobs are re-read. */
export function resetStatsDemoForTests() {
  demo = null;
}

const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export async function devStatsInvoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  const d = get();
  await wait(d.opts.slowMs ?? 120);
  if (d.opts.failing && cmd !== 'stats_apply_settings') throw { code: 'stats_unavailable', message: 'Demo: the statistics store could not be opened (simulated error).' };
  switch (cmd) {
    case 'stats_report':
      return d.report((args.range as StatsRange) ?? 'week', (args.exit_sort as ExitSort) ?? 'traffic', Number(args.limit ?? 20), Number(args.tz_offset_minutes ?? 0));
    case 'stats_overview':
      return d.overview();
    case 'stats_exit_ips':
      return d.exitIps({ sort: (args.sort as ExitSort) ?? 'traffic', limit: Number(args.limit ?? 100), offset: Number(args.offset ?? 0), search: String(args.search ?? '') });
    case 'stats_export':
      return d.exportText(args.format === 'csv' ? 'csv' : 'json');
    case 'stats_reset':
      d.reset();
      return undefined;
    case 'stats_apply_settings':
      d.applySettings({ enabled: Boolean(args.enabled), retention_days: Number(args.retention_days) });
      return undefined;
    default:
      throw { code: 'unknown_command', message: `Unknown stats command: ${cmd}` };
  }
}

export function devStatsListen(cb: () => void): () => void {
  return get().onUpdate(cb);
}
