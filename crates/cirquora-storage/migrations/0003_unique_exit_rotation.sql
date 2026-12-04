-- v3: per-endpoint `unique_exit` (best-effort exit-IP uniqueness) and `rotation` policy.
-- Both live inside proxies.config_json (serde-defaulted, so old rows already load); this migration
-- makes the stored documents explicit: existing endpoints keep the new default (unique_exit = true,
-- no automatic rotation) and are written with the keys present.
UPDATE proxies
   SET config_json = json_set(config_json, '$.unique_exit', json('true'))
 WHERE json_valid(config_json)
   AND json_extract(config_json, '$.unique_exit') IS NULL;
