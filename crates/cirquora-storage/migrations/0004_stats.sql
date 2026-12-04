-- v4: local usage statistics. Aggregates only; NEVER destinations or clients.
-- Every column below is a measured fact about Tor exit IPs, byte counts, counters or timestamps.

-- One row per Tor exit IP ever observed by a probe (lifetime aggregates, bounded by retention + row cap).
CREATE TABLE exit_ip_stats (
    ip              TEXT PRIMARY KEY NOT NULL,
    country         TEXT,
    asn             INTEGER,
    asn_org         TEXT,
    city            TEXT,
    first_seen      INTEGER NOT NULL,
    last_seen       INTEGER NOT NULL,
    times_used      INTEGER NOT NULL DEFAULT 0,
    seconds_used    INTEGER NOT NULL DEFAULT 0,
    bytes_in        INTEGER NOT NULL DEFAULT 0,
    bytes_out       INTEGER NOT NULL DEFAULT 0,
    connections     INTEGER NOT NULL DEFAULT 0,
    last_latency_ms INTEGER
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_exit_ip_traffic    ON exit_ip_stats((bytes_in + bytes_out) DESC, ip);
CREATE INDEX idx_exit_ip_times      ON exit_ip_stats(times_used DESC, ip);
CREATE INDEX idx_exit_ip_seconds    ON exit_ip_stats(seconds_used DESC, ip);
CREATE INDEX idx_exit_ip_last_seen  ON exit_ip_stats(last_seen DESC, ip);
CREATE INDEX idx_exit_ip_country    ON exit_ip_stats(country, bytes_in, bytes_out, times_used);
CREATE INDEX idx_exit_ip_asn        ON exit_ip_stats(asn, bytes_in, bytes_out, times_used);

-- Lifetime rollups over exit_ip_stats, maintained by the writer so "all time" country/ASN charts and
-- distinct counts do not scan a million rows. Rebuilt from exit_ip_stats after pruning.
CREATE TABLE stats_country_totals (
    country    TEXT PRIMARY KEY NOT NULL,
    exit_ips   INTEGER NOT NULL DEFAULT 0,
    times_used INTEGER NOT NULL DEFAULT 0,
    bytes_in   INTEGER NOT NULL DEFAULT 0,
    bytes_out  INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;
CREATE TABLE stats_asn_totals (
    asn        INTEGER PRIMARY KEY NOT NULL,
    org        TEXT,
    exit_ips   INTEGER NOT NULL DEFAULT 0,
    times_used INTEGER NOT NULL DEFAULT 0,
    bytes_in   INTEGER NOT NULL DEFAULT 0,
    bytes_out  INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;

-- Per exit IP per hour (range-scoped top lists). Bounded: pruned by retention and by a row cap.
CREATE TABLE exit_ip_hourly (
    ip           TEXT NOT NULL,
    bucket_hour  INTEGER NOT NULL,
    bytes_in     INTEGER NOT NULL DEFAULT 0,
    bytes_out    INTEGER NOT NULL DEFAULT 0,
    connections  INTEGER NOT NULL DEFAULT 0,
    times_used   INTEGER NOT NULL DEFAULT 0,
    seconds_used INTEGER NOT NULL DEFAULT 0,
    -- Denormalised from exit_ip_stats at write time so range queries need no join.
    country      TEXT,
    asn          INTEGER,
    PRIMARY KEY (ip, bucket_hour)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_exit_hourly_bucket ON exit_ip_hourly(bucket_hour);

-- Global per hour (series, KPI sums, heatmap). Traffic here includes bytes that could not be attributed to an exit.
CREATE TABLE stats_hourly (
    bucket_hour          INTEGER PRIMARY KEY NOT NULL,
    bytes_in             INTEGER NOT NULL DEFAULT 0,
    bytes_out            INTEGER NOT NULL DEFAULT 0,
    connections          INTEGER NOT NULL DEFAULT 0,
    identity_changes     INTEGER NOT NULL DEFAULT 0,
    new_exit_ips         INTEGER NOT NULL DEFAULT 0,
    probes_ok            INTEGER NOT NULL DEFAULT 0,
    probes_failed        INTEGER NOT NULL DEFAULT 0,
    duplicate_unresolved INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;

-- Per endpoint/lane per hour. The display name is resolved at query time (proxies.name), falling back to
-- the snapshot below for endpoints that were deleted.
CREATE TABLE stats_endpoint_hourly (
    endpoint_id      TEXT NOT NULL,
    bucket_hour      INTEGER NOT NULL,
    bytes_in         INTEGER NOT NULL DEFAULT 0,
    bytes_out        INTEGER NOT NULL DEFAULT 0,
    connections      INTEGER NOT NULL DEFAULT 0,
    identity_changes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (endpoint_id, bucket_hour)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_stats_endpoint_bucket ON stats_endpoint_hourly(bucket_hour);

CREATE TABLE stats_endpoint_names (
    endpoint_id TEXT PRIMARY KEY NOT NULL,
    name        TEXT NOT NULL,
    updated     INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- Probe latency histogram per day: bin 0 = <=350 ms, 1 = <=800 ms, 2 = slower.
CREATE TABLE stats_latency_bins (
    bucket_day INTEGER NOT NULL,
    bin        INTEGER NOT NULL CHECK (bin BETWEEN 0 AND 2),
    count      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (bucket_day, bin)
) STRICT, WITHOUT ROWID;

-- Scalar facts: since, sessions, engine_uptime_secs, rotations, last_network_info,
-- unattributed_bytes_in / unattributed_bytes_out / unattributed_connections.
-- (The weekday x hour heatmap is derived at query time from stats_hourly with the caller's tz offset.)
CREATE TABLE stats_meta (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;
