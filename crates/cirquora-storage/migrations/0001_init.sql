-- Cirquora storage schema v1. Never stores traffic contents or secrets.
CREATE TABLE schema_meta (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) STRICT;

CREATE TABLE groups (
    id          TEXT PRIMARY KEY NOT NULL,
    name        TEXT NOT NULL,
    config_json TEXT NOT NULL,
    position    INTEGER NOT NULL DEFAULT 0,
    created_ms  INTEGER NOT NULL,
    updated_ms  INTEGER NOT NULL
) STRICT;

CREATE TABLE proxies (
    id          TEXT PRIMARY KEY NOT NULL,
    name        TEXT NOT NULL,
    group_id    TEXT REFERENCES groups(id) ON DELETE SET NULL,
    listen_ip   TEXT NOT NULL,
    listen_port INTEGER NOT NULL CHECK (listen_port BETWEEN 1 AND 65535),
    config_json TEXT NOT NULL,
    position    INTEGER NOT NULL DEFAULT 0,
    created_ms  INTEGER NOT NULL,
    updated_ms  INTEGER NOT NULL,
    UNIQUE (listen_ip, listen_port)
) STRICT;
CREATE INDEX idx_proxies_group ON proxies(group_id);

CREATE TABLE geo_profiles (
    id          TEXT PRIMARY KEY NOT NULL,
    name        TEXT NOT NULL,
    config_json TEXT NOT NULL,
    position    INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
) STRICT;

-- Bounded by `log_retention_rows` (periodic trimming in code).
CREATE TABLE activity_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_ms     INTEGER NOT NULL,
    level     INTEGER NOT NULL,
    component TEXT NOT NULL,
    proxy_id  TEXT,
    message   TEXT NOT NULL
) STRICT;

-- Aggregated per endpoint per hour; never one row per network event.
CREATE TABLE traffic_stats (
    proxy_id    TEXT NOT NULL,
    bucket_hour INTEGER NOT NULL,
    bytes_in    INTEGER NOT NULL DEFAULT 0,
    bytes_out   INTEGER NOT NULL DEFAULT 0,
    connections INTEGER NOT NULL DEFAULT 0,
    errors      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (proxy_id, bucket_hour)
) STRICT, WITHOUT ROWID;

INSERT INTO schema_meta(key, value) VALUES ('created_by', 'cirquora-storage');
