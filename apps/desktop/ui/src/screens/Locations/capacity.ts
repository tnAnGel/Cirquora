/**
 * Pool capacity hint: how many endpoints with a strict single-country policy can reliably all get distinct
 * exit IPs. Source: `docs/uniqueness.md` section 4 (Monte Carlo on a real consensus, snapshot 2026-12-03):
 * the recommended maximum pool for a country (P(all unique) >= 95 %) is 25-42 % of its exit IPs, and about 240
 * for the whole network. The engine does not report per-country exit counts yet, so the estimate uses a live
 * count (`Country.exit_ips`) when the backend provides one and otherwise the snapshot below.
 *
 * It is ALWAYS an estimate (`estimate: true`, the UI labels it "Estimate") and deliberately conservative:
 *   max = clamp(floor(EXIT_SHARE * exit IPs), 1, COUNTRY_MAX)
 * EXIT_SHARE = 30 % is below every recommended-max / exit-IP ratio in the doc (US 25 % is held by the cap),
 * so the figure never exceeds the documented value for the countries it lists.
 */
export const EXIT_SHARE = 0.3;
/** Largest recommended pool for one country (US in the doc). */
export const COUNTRY_MAX = 120;
/** Recommended pool for the whole network (`ALL` row in the doc). */
export const NETWORK_MAX = 240;
/** Available country with unknown exit count: the doc's "<= 7 exits" row recommends 1-4. */
export const UNKNOWN_EXITS_MAX = 3;

/** Exit-IP counts from docs/uniqueness.md section 4 (snapshot; they move with the hourly consensus). */
export const REFERENCE_EXIT_IPS: Readonly<Record<string, number>> = {
  US: 474, DE: 224, NL: 172, SE: 36, RO: 25, CH: 22, AT: 18, FR: 18, LU: 16, NO: 13, CZ: 13, FI: 12, IS: 10,
};

export interface CapacityHint {
  /** Estimated max recommended unique endpoints for the country (0 = no exits). */
  max: number;
  /** Endpoints currently exiting there. */
  used: number;
  over: boolean;
  estimate: true;
}

/** `exitIps`: live count of the country's exit IPs when known. */
export function countryMax(available: boolean, code?: string, exitIps?: number | null): number {
  if (!available) return 0;
  const n = exitIps != null && exitIps > 0 ? exitIps : code ? REFERENCE_EXIT_IPS[code.toUpperCase()] : undefined;
  if (n == null) return UNKNOWN_EXITS_MAX;
  return Math.max(1, Math.min(COUNTRY_MAX, Math.floor(n * EXIT_SHARE)));
}

export function capacityHint(available: boolean, endpoints: number, code?: string, exitIps?: number | null): CapacityHint {
  const max = countryMax(available, code, exitIps);
  return { max, used: endpoints, over: endpoints > max, estimate: true };
}

/** Total estimated unique endpoints the whole pool can host: sum over available countries, bounded by the whole-network figure. */
export function poolCapacity(rows: Array<{ code?: string; available: boolean; exit_ips?: number | null }>): number {
  const sum = rows.reduce((a, r) => a + countryMax(r.available, r.code, r.exit_ips), 0);
  return Math.min(NETWORK_MAX, sum);
}
