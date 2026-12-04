-- Rows as written by the v1 build of Cirquora (schema version 1: migration 0001 only).
-- Ports are substituted by the test. config_json deliberately lacks fields added later
-- (they must default), and the settings blob is partial (older build had fewer settings).
INSERT INTO groups(id, name, config_json, position, created_ms, updated_ms)
VALUES ('g-legacy', 'Legacy', '{"id":"g-legacy","name":"Legacy","defaults":{}}', 0, 1700000000000, 1700000000000);

INSERT INTO proxies(id, name, group_id, listen_ip, listen_port, config_json, position, created_ms, updated_ms)
VALUES ('11111111-1111-4111-8111-111111111111', 'legacy-auto', 'g-legacy', '127.0.0.1', {{PORT_A}},
  '{"id":"11111111-1111-4111-8111-111111111111","name":"legacy-auto","group":"g-legacy","listen_ip":"127.0.0.1","listen_port":{{PORT_A}},"protocol":"socks5","auto_start":true}',
  0, 1700000000000, 1700000000000);

INSERT INTO proxies(id, name, group_id, listen_ip, listen_port, config_json, position, created_ms, updated_ms)
VALUES ('22222222-2222-4222-8222-222222222222', 'legacy-manual', NULL, '127.0.0.1', {{PORT_B}},
  '{"id":"22222222-2222-4222-8222-222222222222","name":"legacy-manual","listen_ip":"127.0.0.1","listen_port":{{PORT_B}},"protocol":"socks5"}',
  1, 1700000000000, 1700000000000);

INSERT INTO settings(key, value_json, updated_ms)
VALUES ('app_settings', '{"language":"ru","theme":"dark","engine":"mock","limits":{"max_endpoints":200,"max_connections_per_endpoint":77}}', 1700000000000);

INSERT INTO activity_log(ts_ms, level, component, proxy_id, message)
VALUES (1700000000000, 2, 'manager', NULL, 'written by the v1 build');
