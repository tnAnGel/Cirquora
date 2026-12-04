> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Konfigurationsreferenz

Alles, was sich konfigurieren lässt: Anwendungseinstellungen, Endpunkt- und Gruppenfelder, Profile, Umgebungsvariablen und Daemon-Flags. Die Feldnamen sind die JSON-/TOML-Namen, die in Profilen, in `cirquora config get|set` und in den IPC- und HTTP-Schnittstellen verwendet werden.

## Inhalt

- [Wo die Konfiguration gespeichert wird](#wo-die-konfiguration-gespeichert-wird)
- [Anwendungseinstellungen](#anwendungseinstellungen)
- [Einstellungen des Whole-system mode](#einstellungen-des-whole-system-mode)
- [Statistik-Einstellungen](#statistik-einstellungen)
- [GeoIP-Datenbank](#geoip-datenbank)
- [Ressourcenlimits](#ressourcenlimits)
- [Endpunktfelder](#endpunktfelder)
- [Gruppenstandards und Vererbung](#gruppenstandards-und-vererbung)
- [Geo-Richtlinie und Geo-Profile](#geo-richtlinie-und-geo-profile)
- [Rotationsrichtlinie](#rotationsrichtlinie)
- [Wiederherstellungseinstellungen](#wiederherstellungseinstellungen)
- [Profile](#profile)
- [Updates (Desktop-App)](#updates-desktop-app)
- [Geheimnisse](#geheimnisse)
- [Umgebungsvariablen](#umgebungsvariablen)
- [Daemon-Flags](#daemon-flags)
- [Validierungsregeln](#validierungsregeln)

## Wo die Konfiguration gespeichert wird

Einstellungen, Endpunkte, Gruppen und Geo-Profile liegen in der SQLite-Datenbank `cirquora.db` im Datenverzeichnis ([Speicherorte](getting-started.md#wo-die-daten-liegen)). Es gibt keine von Hand bearbeitete Konfigurationsdatei: Ändern Sie sie in der Oberfläche, mit `cirquora config set` oder durch den Import eines Profils. Die Desktop-Shell hält zusätzlich reine Shell-Präferenzen im selben Verzeichnis: `shell.json` (`{"close_to_tray": false}`; **Close to tray**, standardmäßig aus) und `update.json` (Update-Präferenzen, siehe [Updates](#updates-desktop-app)). Sie gehören nicht zur Einstellungstabelle unten und werden nicht mit Profilen exportiert.

## Anwendungseinstellungen

`cirquora config get [key]` gibt sie aus; `config set <key> <value>` ändert eine (verschachtelte Schlüssel mit Punkt, z. B. `limits.max_endpoints`). Die Standardwerte sind die einer frischen Installation.

| Schlüssel | Typ | Standard | Bedeutung |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | Sprache der Oberfläche. |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | Design der Oberfläche. |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop: Die App hostet den Manager, und ihr Schließen stoppt die Endpunkte. Background: Die App startet und nutzt `cirquora-daemon`; Endpunkte überleben das Schließen des Fensters. Gilt ab dem nächsten Start der App. |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Tor-Backend. `c_tor` benötigt ein separat installiertes `tor` (>= 0.4.7). `mock` ist eine Schein-Engine für die Entwicklung und nur in Builds verfügbar, die mit dem Feature `mock-engine` kompiliert wurden. Wirkt, wenn die Engine (neu) gestartet wird. |
| `default_exit_country` | ISO 3166-1 alpha-2 oder `null` | `null` | Hat ein **neuer** Endpunkt weder eine eigene Geo-Richtlinie noch einen Geo-Standard der Gruppe, wird dieses Land als nicht strikte Erlaubnisliste gesetzt. |
| `unique_exit_default` | bool | `true` | Standardwert von `unique_exit` für neue Endpunkte. |
| `auto_reconnect` | bool | `true` | Wird gespeichert und in Settings -> Health Monitoring angezeigt. Die Wiederherstellung von Endpunkten wird tatsächlich von den [Wiederherstellungseinstellungen](#wiederherstellungseinstellungen) bestimmt; dieses Flag hat im aktuellen Code keine eigene Wirkung. |
| `dns_via_tor` | bool | `true` | Zur Transparenz ausgewiesen. Proxy-Endpunkte lösen Namen immer am Exit-Relay auf; es gibt keinen Codepfad, der lokal auflöst. Schalten Sie es nicht aus. |
| `health_interval_secs` | integer | `60` | Sekunden zwischen aktiven Exit-Probes jedes Endpunkts. Gültig 5-86400 (die Oberfläche bietet 5-3600). |
| `notifications` | bool | `true` | Desktop-Benachrichtigungen bei Fehlern von Engine und Endpunkten. |
| `start_minimized` | bool | `false` | Die Desktop-App startet ausgeblendet (Tray/Taskleiste). |
| `limits` | object | siehe unten | [Ressourcenlimits](#ressourcenlimits). |
| `api_enabled` | bool | `false` | Die optionale [HTTP-API](../../api.md) starten (nur in einem Daemon, der mit dem Feature `http-api` gebaut wurde). |
| `api_port` | integer | `17650` | Loopback-Port der HTTP-API; mindestens 1024. |
| `telemetry` | bool | `false` | Immer false; `true` wird abgelehnt. Cirquora hat keine Telemetrie. |
| `geoip_auto_update` | bool | `true` | Die [GeoIP-Datenbank](#geoip-datenbank) automatisch aktuell halten (Prüfung beim Start, danach täglich). |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | Download-Weg der GeoIP-Datenbank. `direct` verrät GitHub Ihre IP-Adresse; wird nie aus einem importierten Profil übernommen. |
| `geoip_asn` | bool | `true` | Auch die ASN-Datenbank vorhalten (etwa 9 MB). |
| `geoip_city` | bool | `false` | Auch die City-Datenbank vorhalten (etwa 50 MB). |
| `system` | object | siehe unten | [Einstellungen des Whole-system mode](#einstellungen-des-whole-system-mode) (`system.mode`, `system.lanes`, ...). |
| `stats` | object | siehe unten | [Statistik-Einstellungen](#statistik-einstellungen) (`stats.enabled`, `stats.retention_days`). |

`config set` speichert einen Wert als JSON, wenn er sich als JSON parsen lässt; `config set unique_exit_default false` ist also ein Boolean und `config set engine c_tor` ein String.

## Einstellungen des Whole-system mode

Der Block `system` der Einstellungen ([Handbuch](system-mode.md)). Ausgeben mit `cirquora config get system`, ein Feld ändern mit `cirquora config set system.<field> <value>` oder über Settings -> Whole-system mode. Importierte Profile ändern diese nie (der Importer ignoriert den ganzen Block). Alles wird in der Oberfläche, der CLI, im IPC und in der Desktop-Shell identisch validiert; ein Wert außerhalb seines Bereichs wird mit `invalid_config` abgelehnt, und nichts wird gespeichert.

| Schlüssel | Typ | Standard | Gültig | Bedeutung |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | Der zuletzt verbundene Modus. Die Schaltfläche auf Home, `auto_connect` und `system_connect` ohne Modus verwenden ihn wieder. `cirquora system connect` speichert ihn. |
| `system.ip_protection` | bool | `true` | | Der Kill Switch. Schalten Sie ihn mit `cirquora system protection off` aus (erfordert Bestätigung), nicht durch Bearbeiten der Einstellung im verbundenen Zustand (wird abgelehnt). Bei ausgeschaltetem Schutz ist Ihre echte IP immer dann exponiert, wenn Tor ausfällt. |
| `system.lanes` | integer | `12` | **8-22** | Anzahl der Lanes (Tor-Identitäten). Live im verbundenen Zustand angewendet (ein neuer Pool wird ohne Lücke eingewechselt). `connect --lanes N` speichert sie. |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | Wie neue TCP-Verbindungen eine Lane wählen (sticky: dasselbe Ziel behält seine Lane). Live. |
| `system.lane_rotation_secs` | integer oder `null` | `null` | mindestens 60 | Die Identität jeder Lane in diesem Abstand ersetzen. Live. |
| `system.lan_exempt` | bool | `true` | | Private Adressbereiche umgehen Tor und die Blockade (Drucker, NAS, der Router). Beim nächsten Connect. |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | IPv6 wird blockiert oder in den Tunnel geleitet. Beim nächsten Connect. `route` wurde auf keiner Plattform live ausgeführt. |
| `system.udp` | `"block"` | `"block"` | nur `block` | Tor kann kein UDP transportieren; es wird verworfen und gezählt. |
| `system.exit_countries` | Liste von ISO-Codes | `[]` | höchstens 64 | Erlaubnisliste von Exit-Ländern für jede Lane. Beim nächsten Connect. |
| `system.auto_connect` | bool | `false` | | Den Whole-system mode beim Start des Daemons wieder verbinden, wenn er zuletzt der verbundene Modus war. Nutzt nie `--accept-incomplete-relay-list`. |

Ort des Helpers: `CIRQUORA_NETD_SOCKET` (Umgebungsvariable) überschreibt den Standard-Socket des Helpers (`/run/cirquora-netd/netd.sock` unter Linux, `/var/run/cirquora-netd/netd.sock` unter macOS, `\\.\pipe\cirquora-netd` unter Windows); `CIRQUORA_NETD_STATE_DIR` überschreibt das Zustandsverzeichnis des Helpers (Linux, Standard `/var/lib/cirquora-netd`). Der Helper liest seine eigene, Root gehörende Datei `netd.json` (von den Installern geschrieben: `reconcile_secs`, `engine_uids`, ...); sie ist nicht Teil der Anwendungseinstellungen und wird nicht exportiert ([system-mode-install.md](../../system-mode-install.md), englisch).

## Statistik-Einstellungen

Der Block `stats` ([Statistik](statistics.md)). Änderungen wirken sofort.

| Schlüssel | Typ | Standard | Gültig | Bedeutung |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | Statistiken lokal aufzeichnen. Das Ausschalten beendet die Aufzeichnung sofort; vorhandene Daten bleiben, bis Sie sie löschen (`cirquora stats reset --yes` oder der Einstellungsblock am unteren Rand des Bildschirms Statistics). |
| `stats.retention_days` | integer | `365` | 7-3650 | Wie lange Daten aufbewahrt werden. Ältere Zeilen werden beim Start, einmal täglich und sofort gelöscht, wenn Sie den Zeitraum verkürzen. |

Statistiken liegen in derselben `cirquora.db`. Sie enthalten nie Ziele, Ports oder Client-Adressen.

## GeoIP-Datenbank

Exit-IPs werden **lokal** mit den MaxMind-GeoLite2-Datenbanken zu Land, Netz (ASN) und Stadt aufgelöst; es wird kein Abfragedienst kontaktiert. Sie müssen sich nicht darum kümmern: Sie werden beim ersten Start heruntergeladen und automatisch aktualisiert ([design-notes.md](../../design-notes.md#geoip-database), englisch).

* Ort: `<data dir>/geoip/` mit `GeoLite2-Country.mmdb`, optional `GeoLite2-ASN.mmdb` und `GeoLite2-City.mmdb`, einer `.prev`-Kopie der jeweils vorherigen Datei (Fallback) und `meta.json` (ETag je Datei, Build-Daten, letzte Prüfung, letzte Aktualisierung, Quelle). Löschen Sie das Verzeichnis, um einen sauberen Neu-Download zu erzwingen.
* Quelle: `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>` (ein Mirror von MaxMind GeoLite2). Die Versionsprüfung ist eine bedingte Anfrage (`If-None-Match` mit dem gespeicherten ETag); ein `304` kostet wenige hundert Byte.
* Zeitplan: erste Prüfung etwa 5 Sekunden nach dem Start (wartet, bis der Tor-Client bereit ist; der Client wird bei Bedarf gestartet, sofern Sie ihn nicht gestoppt haben), danach alle 24 Stunden mit Jitter; Fehler werden mit Backoff wiederholt (5 Minuten bis 6 Stunden). `cirquora geoip update` oder **Check now** in den Einstellungen prüft sofort.
* Weg: standardmäßig über den Tor-Client (Isolationsschlüssel `sys:geoip`). `geoip_update_via: direct` lädt von diesem Computer herunter und zeigt GitHub Ihre IP-Adresse.
* Sicherheit: Jede Datei ist größenbegrenzt, wird validiert (echte mmdb, richtige Edition, plausibles Build-Datum, vollständiger Integritätsdurchlauf, nicht älter als die installierte) und atomar eingetauscht; ein fehlerhafter Download ersetzt nie eine gute Datenbank.
* Namensnennung: Dieses Produkt enthält GeoLite2-Daten, die von MaxMind erstellt wurden und unter <https://www.maxmind.com> erhältlich sind (GeoLite2-EULA, CC BY-SA 4.0). Die Datenbanken sind nicht gebündelt; sie werden zur Laufzeit heruntergeladen.

## Ressourcenlimits

Von Manager und Proxy-Schicht durchgesetzt. `cirquora config set limits.<name> <n>`.

| Schlüssel | Standard | Gültig | Bedeutung |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | Das Anlegen weiterer schlägt mit `limit_exceeded` fehl. |
| `max_connections_total` | 8192 | >= 1 | Gleichzeitige Client-Verbindungen über alle Endpunkte; darüber werden neue Verbindungen abgewiesen. |
| `max_connections_per_endpoint` | 512 | >= 1 | Gleichzeitige Verbindungen pro Endpunkt. |
| `max_parallel_health_checks` | 4 | >= 1 | Gleichzeitige Exit-Probes. |
| `max_parallel_starts` | 16 | >= 1 | Gleichzeitig startende Endpunkte (`start --all`). |
| `event_queue_capacity` | 1024 | 16-1000000 | Begrenzte Ereigniswarteschlange; ein Überlauf wird den Abonnenten als „lagged“-Ereignis gemeldet. |
| `log_retention_rows` | 10000 | 100-1000000 | In der Datenbank aufbewahrte Zeilen des Aktivitätslogs. |

Auch das Limit offener Dateien des Betriebssystems begrenzt den Pool, siehe [Fehlerbehebung](troubleshooting.md#zu-viele-offene-dateien-emfile-bei-großen-pools).

## Endpunktfelder

Ein Eintrag von `proxies` in einem Profil (`ProxyConfig`).

| Feld | Typ | Standard | Bedeutung |
|---|---|---|---|
| `id` | string | (in Profilen erforderlich) | Stabiler Bezeichner; beliebiger eindeutiger String (die Oberfläche erzeugt UUIDs). CLI-Befehle akzeptieren eine ID, ein eindeutiges ID-Präfix oder den Namen. |
| `name` | string | (erforderlich) | 1-64 druckbare Zeichen, keine Steuerzeichen. |
| `group` | Gruppen-ID oder `null` | `null` | Gruppe, zu der der Endpunkt gehört. |
| `listen_ip` | IP-Adresse | `127.0.0.1` in der Oberfläche | Listen-Adresse. Loopback, außer bei `allow_external`. |
| `listen_port` | integer | (erforderlich) | 1024-65535. Muss pro Adresse eindeutig sein; eine Wildcard-Adresse kollidiert mit jeder Adresse auf diesem Port. |
| `protocol` | `"socks5"` \| `"http_connect"` | (erforderlich) | SOCKS5 (nur CONNECT; kein UDP, kein BIND) oder HTTP CONNECT. |
| `overrides` | object | `{}` | Überschreibungen der Gruppenstandards pro Endpunkt: `geo`, `recovery`, `rotation`, `unique_exit`. Siehe [Vererbung](#gruppenstandards-und-vererbung). |
| `allow_external` | bool | `false` | Ausdrückliches Opt-in für ein `listen_ip` außerhalb von Loopback. Erfordert `auth`. |
| `auth` | `{username, secret_ref}` oder `null` | `null` | Benutzername/Passwort für den Listener. Gespeichert wird nur eine **Referenz** auf das Passwort, siehe [Geheimnisse](#geheimnisse). |
| `auto_start` | bool | `false` | Zusammen mit der Engine starten. |
| `unique_exit` | bool | `true` | Eindeutige Exit-IPs für diesen Endpunkt nach bestem Bemühen durchsetzen. |
| `rotation` | Rotationsrichtlinie oder `null` | `null` | Automatische oder Sticky-Rotation; `null` erbt den Gruppenstandard (sonst nur auf Anforderung). |

## Gruppenstandards und Vererbung

Eine Gruppe (`groups` in einem Profil) hat `id`, `name` (1-64 Zeichen) und `defaults`: `geo`, `recovery`, `rotation`, `unique_exit`. Der wirksame Wert eines Endpunkts ist: der eigene Wert des Endpunkts, falls gesetzt, sonst der der Gruppe, sonst der Anwendungsstandard (keine Geo-Beschränkung, Standard-Wiederherstellungseinstellungen, Rotation nur auf Anforderung). `unique_exit` einer Gruppe ist nur ein **Vorschlag**, mit dem neue Endpunkte in der Oberfläche vorbelegt werden; maßgeblich ist das Flag an jedem einzelnen Endpunkt. `cirquora inspect` zeigt die aufgelösten Werte.

## Geo-Richtlinie und Geo-Profile

| Feld | Bedeutung |
|---|---|
| `allow` | Erlaubte Exit-Länder (ISO alpha-2, in Großbuchstaben gespeichert). Leer = beliebig. |
| `exclude` | Ausgeschlossene Exit-Länder. |
| `strict` | `true`: Fehlschlag (`no_exit_for_policy`), wenn kein Exit passt; nie aufweichen. `false`: Die Engine darf einen anderen Exit verwenden und protokolliert eine Warnung. |

Ein Land kann nicht in beiden Listen stehen. Ein **Geo-Profil** (`geo_profiles` in einem Profil) ist `{id, name, policy}`: eine gespeicherte Richtlinie, die die Oberfläche auf Endpunkte oder Gruppen kopiert. Die Unterstützung durch die Backends unterscheidet sich ([Vergleich](README.md#arti-vs-c-tor) im README).

## Rotationsrichtlinie

| Feld | Bedeutung |
|---|---|
| `interval_secs` | Automatisch alle N Sekunden eine neue IP; 30-604800; `null` = auf Anforderung. |
| `sticky` | Nie automatisch rotieren und bei einem Eindeutigkeitskonflikt nie weichen. Nicht mit `interval_secs` kombinierbar. |

## Wiederherstellungseinstellungen

| Feld | Standard | Bedeutung |
|---|---|---|
| `enabled` | `true` | Automatische Wiederherstellung eines degraded oder failed Endpunkts. |
| `max_attempts` | 5 | Aufeinanderfolgende Versuche, bevor der Endpunkt `failed` bleibt (Circuit Breaker). Oberfläche: 1-100. |
| `base_backoff_ms` | 1000 | Anfängliches exponentielles Backoff (mit Jitter). Oberfläche: mindestens 100. |
| `max_backoff_ms` | 60000 | Obergrenze des Backoffs; mindestens der Anfangswert. |

## Profile

Ein Profil ist das portable, versionierte Dokument für Backup und Massenanlage. Formate: JSON oder TOML.

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version` ist erforderlich; ältere Versionen werden beim Import migriert.
- Export: `cirquora config export [--format json|toml] [-o file]` oder Settings -> Advanced. Exporte enthalten **keine Geheimnisse**.
- Import: `cirquora config validate <file>`, `config import <file> [--dry-run] [--replace]` oder Settings -> Advanced -> Import (Limit 8 MB in der Oberfläche). Die Validierung erfasst jeden Eintrag; ist etwas ungültig, wird nichts angewendet. Beim Zusammenführen werden ID-Konflikte gemeldet; `--replace` ersetzt alle Endpunkte, Gruppen und Geo-Profile.
- Sicherheitsrelevante **Einstellungen** in einer importierten Datei (`engine`, `api_enabled`, `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `system`) werden nie angewendet; der Importer listet sie auf. Importierte Endpunkte, die außerhalb von Loopback binden oder automatisch starten, erzeugen Warnungen.
- `settings` im Beispiel ist ein Platzhalter: Lassen Sie den Schlüssel weg oder geben Sie ein vollständiges Settings-Objekt an (`cirquora config export` zeigt die Struktur). Endpunkte und Gruppen der gezeigten Form wurden durch Import in einen laufenden Daemon verifiziert.

## Updates (Desktop-App)

Die Desktop-Shell enthält einen signierten Updater (Settings -> About -> Updates: aktuelle Version, **Check now**, **Check for updates automatically**, **Update channel** Stable oder Beta). Die Präferenzen liegen in `update.json` (`auto_check`, Standard `true`; `channel`, Standard `stable`). Er prüft 45 Sekunden nach dem Start und danach alle 24 Stunden, bietet nur strikt neuere Versionen an (der Kanal Stable bietet nie Vorabversionen), prüft eine minisign-Signatur gegen den in die App eingebauten öffentlichen Schlüssel und installiert erst, nachdem Sie **Install update** gedrückt haben (die Datenbank wird zuvor als `cirquora.db.pre-update-<version>` gesichert). **Status:** Der Code ist im Baum, aber der Signaturschlüssel und das erste Release existieren noch nicht, sodass ein Build ohne echten öffentlichen Schlüssel „Updates are not available in this build“ meldet und keine Netzwerkanfrage stellt; er ist inaktiv, bis Signaturschlüssel konfiguriert sind, geplant mit dem ersten Release ([updater.md](../../updater.md), englisch). Der Daemon und die CLI prüfen nie auf Updates.

## Geheimnisse

Endpunkt-Passwörter (für `auth`) werden nie in die Datenbank, in Profile, Logs oder Diagnosen geschrieben. `auth.secret_ref` ist ein Name, über den das Passwort nachgeschlagen wird:

1. **Schlüsselbund des Betriebssystems**, Dienstname `dev.cirquora.app`, Account = `secret_ref` (macOS Keychain, Windows Credential Manager, Secret Service unter Linux). Die Desktop-App schreibt es, wenn Sie einen Endpunkt mit Zugangsdaten speichern.
2. **Umgebungsvariable** `CIRQUORA_SECRET_<REF>` für Headless-Daemons: `<REF>` ist `secret_ref` in Großbuchstaben, wobei jedes nicht alphanumerische Zeichen durch `_` ersetzt wird (`pool-1` wird zu `CIRQUORA_SECRET_POOL_1`). Der Daemon versucht zuerst den Schlüsselbund, dann die Umgebung.

Unter Linux ohne Secret Service (Headless-Server, minimale Desktops) ist der Schlüsselbund nicht verfügbar; verwenden Sie die Umgebungsvariable. Siehe [Fehlerbehebung](troubleshooting.md#schlüsselbund-fehler-unter-linux).

## Umgebungsvariablen

| Variable | Verwendet von | Bedeutung |
|---|---|---|
| `CIRQUORA_DATA_DIR` | Daemon, CLI, Desktop | Datenverzeichnis (Standard je Betriebssystem). |
| `CIRQUORA_SOCKET` | Daemon, CLI, Desktop (Flag `--socket` hat Vorrang) | Pfad des IPC-Sockets oder Name der Windows-Pipe. Das Verzeichnis muss Ihnen gehören und den Modus 0700 haben; der Pfad muss kürzer sein als das Pfadlimit für Sockets des Betriebssystems (etwa 104 Zeichen unter macOS, 108 unter Linux). |
| `CIRQUORA_ENGINE` | Desktop-Shell | Überschreibung für die Entwicklung: `arti`, `ctor` oder `mock` (`mock` erfordert einen Build mit dem Feature `mock-engine`). |
| `CIRQUORA_TRAY` | Desktop-Shell | `1` oder `0` erzwingt die Annahme „Tray-Symbol ist sichtbar“, die **Close to tray** unter Linux verwendet (sonst aus `XDG_CURRENT_DESKTOP` geraten). |
| `CIRQUORA_DAEMON_BIN` | Desktop-Shell | Pfad der Binärdatei `cirquora-daemon`, die im Background-Modus gestartet wird. |
| `CIRQUORA_TOR_BIN` | C-Tor-Backend | Pfad der `tor`-Binärdatei (sonst `PATH`). Muss ein absoluter Pfad zu einer nicht weltbeschreibbaren ausführbaren Datei sein. |
| `CIRQUORA_API_TOKEN` | Daemon mit `http-api` | Bearer-Token (mindestens 16 Zeichen) anstelle von `<data_dir>/api-token`. Ein kürzerer Wert wird stillschweigend ignoriert, und die Token-Datei wird verwendet. |
| `CIRQUORA_UPDATE_ENDPOINT` | Desktop-Shell | Überschreibt die URL des Update-Manifests (nur https); siehe [Updates](#updates-desktop-app). |
| `CIRQUORA_NETD_SOCKET` | Daemon, CLI, Desktop-Shell | Socket (Windows: Pipe) des privilegierten Helpers `cirquora-netd`; siehe [Einstellungen des Whole-system mode](#einstellungen-des-whole-system-mode). |
| `CIRQUORA_NETD_STATE_DIR` | Helper (Linux) | Zustandsverzeichnis des Helpers (Plan, Epoche, Marker). |
| `CIRQUORA_SECRET_<REF>` | Daemon | Listener-Passwort, siehe [Geheimnisse](#geheimnisse). |
| `RUST_LOG` | Daemon | Log-Filter (überschreibt `--log`). |
| `NO_COLOR` | CLI | Farben deaktivieren. |

## Daemon-Flags

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]` (`--log` erwartet RUST_LOG-Syntax, Standard `info`). Ohne `--engine` verwendet der Daemon die Engine aus den gespeicherten Einstellungen. Beachten Sie die Schreibweise: Der Flag-Wert ist `ctor`, der gespeicherte Einstellungswert dagegen `c_tor`. `--engine mock` gibt es nur in Builds mit dem Feature `mock-engine`. `--tor-bin` (oder `CIRQUORA_TOR_BIN`, dann `PATH`) benennt die `tor`-Binärdatei für C Tor; es ist bewusst keine gespeicherte Einstellung. Der Daemon läuft im Vordergrund; beenden Sie ihn mit `cirquora daemon stop`, SIGTERM oder Ctrl-C. Unter Unix hebt er beim Start sein weiches Limit offener Dateien in Richtung des harten Limits an (gedeckelt bei 65535) und verweigert den Start mit einer klaren Meldung, wenn `limits.max_endpoints` nicht hineinpasst.

## Validierungsregeln

An jeder Grenze (Oberfläche, CLI, IPC, Import, API) identisch angewendet:

- Name: 1-64 druckbare Zeichen.
- Port: 1024-65535 (privilegierte Ports werden abgelehnt), keine zwei Endpunkte auf derselben Adresse und demselben Port.
- Ein `listen_ip` außerhalb von Loopback erfordert `allow_external: true` und `auth`.
- Rotationsintervall 30-604800 s, nicht zusammen mit `sticky`.
- Ländercodes bestehen aus zwei ASCII-Buchstaben; ein Land kann nicht zugleich erlaubt und ausgeschlossen sein.
- Einstellungen des Whole-system mode: Lanes 8-22, Rotation mindestens 60 s, höchstens 64 Exit-Länder, `udp` nur `block`.
- Statistik: `stats.retention_days` 7-3650.
- Einstellungen: `language` ist `en` oder `ru`; `health_interval_secs` 5-86400; `api_port` >= 1024; `telemetry` muss false sein; Limits innerhalb der obigen Bereiche.
