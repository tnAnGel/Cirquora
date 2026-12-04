-- v5: `auto_recover` inside recovery settings (per-endpoint override and group default).
-- The field is serde-defaulted to true, so old documents already load with auto-recover on; this
-- migration makes the stored documents explicit for every recovery block that exists, so the value
-- is visible in the stored JSON and unaffected by future default changes. Documents without a
-- recovery block keep inheriting (group, then the built-in default = on).
UPDATE proxies
   SET config_json = json_set(config_json, '$.overrides.recovery.auto_recover', json('true'))
 WHERE json_valid(config_json)
   AND json_type(config_json, '$.overrides.recovery') = 'object'
   AND json_extract(config_json, '$.overrides.recovery.auto_recover') IS NULL;
UPDATE groups
   SET config_json = json_set(config_json, '$.defaults.recovery.auto_recover', json('true'))
 WHERE json_valid(config_json)
   AND json_type(config_json, '$.defaults.recovery') = 'object'
   AND json_extract(config_json, '$.defaults.recovery.auto_recover') IS NULL;
