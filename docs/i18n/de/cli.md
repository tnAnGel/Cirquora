> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# CLI-Referenz

Binärdatei: `cirquora` (`crates/cirquora-cli`). Status: implementiert und durch Integrationstests gegen die Daemon-Bibliothek und -Binärdatei unter Unix abgedeckt (die Testsuite ist auf Unix beschränkt; unter macOS verifiziert). Jeder unten genannte Befehl wurde zudem von Hand gegen einen echten Daemon ausgeführt, der mit der Mock-Engine gebaut war (Fake-Exit-IPs); das weiter unten gezeigte Beispiel für `rotate` stammt aus dem Live-Tor. Der Named-Pipe-Transport für Windows ist ungetestet. Flags und Ausgabe können sich vor dem ersten Release noch ändern.

Die CLI ist ein schlanker Client des Daemons über lokales IPC ([design-notes.md](../../design-notes.md#ipc-and-daemon-model), englisch); die Desktop-App verwendet dieselben Befehle. Sie startet **keinen** Daemon: Starten Sie zuerst `cirquora-daemon` (Exit-Code 3 bedeutet, dass keiner erreichbar ist).

## Inhalt

- [Globale Flags](#globale-flags) und [Exit-Codes](#exit-codes)
- [Befehle](#befehle): status, list, start, stop, rotate, inspect, config, groups, logs, geoip, stats, system, daemon stop, version
- [Beispiele](#beispiele)
- [Sicherheitsverhalten](#sicherheitsverhalten)

Das Anlegen oder Löschen einzelner Endpunkte ist kein CLI-Befehl: Legen Sie Endpunkte in der Desktop-Oberfläche an (einzeln oder N auf einmal mit **New group of proxies...**) oder mit `cirquora config import` (siehe [Konfiguration](configuration.md#profile) und [Einen Pool anlegen](user-guide.md#einen-pool-anlegen)).

## Globale Flags

| Flag | Bedeutung |
|---|---|
| `--json` | Maschinenlesbare Ausgabe auf stdout (ein JSON-Dokument pro Befehl). Fehler gehen, wenn gesetzt, als JSON nach stderr. |
| `--socket <path>` | Pfad des Daemon-Sockets/der Pipe überschreiben. Standard: benutzerspezifischer Laufzeitort. Wird auch aus der Umgebungsvariable `CIRQUORA_SOCKET` gelesen. |
| `--timeout <secs>` | Request-Timeout (Standard 10; 240 für `start`, 120 für `rotate`; `geoip update` und `daemon stop` haben eigene, längere Standardwerte, siehe unten). |
| `--no-color` | ANSI-Farben deaktivieren. Beachtet auch `NO_COLOR`. |
| `-q, --quiet` | Nicht wesentliche Ausgaben unterdrücken. |
| `-v, --verbose` | Ausführlichkeit der clientseitigen Logs erhöhen (wiederholbar). |

## Exit-Codes

| Code | Bedeutung |
|---|---|
| 0 | Erfolg |
| 1 | Allgemeiner Fehler |
| 2 | Aufruffehler (ungültige Argumente) |
| 3 | Daemon läuft nicht / Verbindung nicht möglich |
| 4 | Nicht gefunden (Proxy, Gruppe) |
| 5 | Ungültige Konfiguration |
| 6 | Port-Konflikt |
| 7 | Limit überschritten |
| 8 | Kein Exit für die Geo-Richtlinie verfügbar |
| 9 | Timeout |
| 10 | Vorgang teilweise abgeschlossen (Batch-Befehle; Details in der Ausgabe) |
| 11 | `helper_missing`: der privilegierte Netzwerk-Helper ist nicht installiert oder nicht erreichbar (Whole-system mode; nichts wurde verändert) |
| 12 | `protection_unavailable`: der Helper kann den Kill Switch auf diesem Rechner nicht installieren oder verifizieren |
| 13 | `wrong_state`: der Befehl passt nicht zum aktuellen Zustand (Connect im verbundenen Zustand, Refresh im getrennten Zustand, ...) |
| 14 | `unsupported`: der Whole-system mode ist in diesen Daemon nicht einkompiliert |

Die Codes 4 bis 9 entsprechen den Werten von `CirquoraError::code()` (`not_found`, `invalid_config`, `port_in_use`, `limit_exceeded`, `no_exit_for_policy`, `timeout`).

## Befehle

### `cirquora status`
Zeigt Daemon- und Engine-Zustand: Engine-Art, Engine-Zustand (Bootstrap-Prozentwert), Zahl der Endpunkte nach Health-Zustand, aktive Verbindungen, aggregierter Durchsatz.
Exit 0, wenn der Daemon antwortet (auch wenn die Engine fehlgeschlagen ist); sonst 3. Die Textansicht nennt die C-Tor-Engine `c-tor`; JSON und Einstellungen verwenden `c_tor`. `--json` liefert ein Objekt mit `daemon_version`, `engine` (`kind`, `state` als Objekt wie `{"state":"ready"}`), `endpoints` (Zähler pro Health-Zustand plus `total`), `connections`, `traffic`.

### `cirquora list`
Listet Proxy-Endpunkte auf.
Flags: `--group <name|id>`, `--state <state>` (einer der neun Health-Zustände; ein unbekannter Wert beendet mit 2), `--country <cc>`, `--sort <field>` (`id`, `name` (Standard), `status`, `group`, `port`, `country`, `latency`, `uptime`), `--no-header`.
Spalten: id, status, name, group, local endpoint, exit country, exit IP, UNIQUE, latency, uptime. Unbekannte Werte werden als `-` ausgegeben, nie als Platzhalterwert. Ein gestoppter Endpunkt zeigt weiter seinen zuletzt beobachteten Exit, bis er erneut geprobt wird, mit UNIQUE `-`.
`UNIQUE` ist **gemessen**: `unique`, wenn derzeit kein anderer bedienender Endpunkt dieselbe Exit-IP hat, `DUP` (auf einem Terminal rot), wenn mindestens einer sie hat, `-`, wenn unbekannt. Ein Hinweis auf stderr zählt die Duplikate. Die `--json`-Ausgabe enthält pro Endpunkt `status.exit_unique` und `status.ip_changed_at`.

### `cirquora start <target...>`
Startet Endpunkte nach ID, eindeutigem ID-Präfix oder Name, oder mit `--group <g>` oder `--all`; ohne eines davon beendet der Befehl mit 2. Ist die Engine gestoppt, wird sie zuerst gestartet (so kommt ein Headless-Daemon in Gang). Wartet, bis der Endpunkt Starting/Bootstrapping verlässt, es sei denn `--no-wait`. Die Ausgabe ist eine Zeile pro Endpunkt (`ok    pool-1 (127.0.0.1:10801) -> ready`). Exit 10, wenn einige fehlgeschlagen sind.

### `cirquora stop <target...>`
Stoppt Endpunkte (gleiche Selektoren). Standardmäßig geordnet; `--force` schließt aktive Verbindungen sofort (das Leerlaufen wird vom Daemon in jedem Fall begrenzt). `--all` fragt nach einer Bestätigung; ohne Terminal erfordert es `-y/--yes` oder beendet mit 2.

### `cirquora rotate <target...>`
Neue Identität: liefert für die angegebenen Endpunkte (IDs, Namen, `--group <g>` oder `--all`) eine neue Exit-IP, während jeder andere Endpunkt seine Circuits behält. Jeder Endpunkt erhält eine frische Isolationsidentität, und sein Exit wird erneut geprüft; hat der Endpunkt `unique_exit` (Standard) und teilt ein anderer bedienender Endpunkt die neue IP, wird erneut rotiert, bis zu 8 Versuche. Die neue IP soll sich außerdem von der alten unterscheiden (nach bestem Bemühen). Bestehende Verbindungen behalten ihren alten Circuit; neue Verbindungen nutzen den neuen.
Bei `--all` / `--group` werden nur bedienende Endpunkte rotiert; einen gestoppten Endpunkt zu benennen ist ein Fehler. Flag: `--no-wait` (die Rotation läuft im Daemon weiter; Ergebnisse werden als `pending` gemeldet).
Ausgabe: `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))` pro Endpunkt (`..    <name>: rotating in the background` mit `--no-wait`, `FAIL  <name>: <error>` bei einem Fehler); `--json` gibt `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}` aus. Exit 10, wenn einige Endpunkte fehlgeschlagen sind; ein einzelner fehlschlagender Endpunkt beendet mit 1 und seinem Fehler, zum Beispiel `could not obtain a unique exit IP (pool larger than available exits for policy?)`.
Eindeutigkeit wird von Cirquora nach bestem Bemühen erzwungen; Tor garantiert keine verschiedenen Exits (siehe [arti-backend-notes.md](../../arti-backend-notes.md), englisch).

### `cirquora inspect <target>`
Zeigt einen Endpunkt im Detail: Konfiguration (mit Gruppenvererbung aufgelöst), Zustand, letzter Fehler, Zeitpunkt der letzten Prüfung, Verbindungen, Verkehr, beobachtete Exit-Informationen (als Beobachtung gekennzeichnet), ob dieser Exit im Pool eindeutig ist, wann sich die IP zuletzt geändert hat, die wirksame Rotationsrichtlinie, jüngste Ereignisse.
Flag: `--events <n>` (Standard 10).

### `cirquora config`
Unterbefehle:
- `config get [key]` / `config set <key> <value>`: Anwendungseinstellungen. Die Schlüssel sind die Namen der [Einstellungen](configuration.md#anwendungseinstellungen), verschachtelt mit Punkt (`limits.max_endpoints`). Der Wert wird, wenn möglich, als JSON geparst, sonst als String übernommen; Engine-Werte sind `arti`, `c_tor`, `mock`. Änderungen an Engine und Listenern wirken nach einem Neustart von Engine oder Daemon.
- `config export [--format json|toml] [-o file]`: versionierter Profil-Export (keine Geheimnisse).
- `config import <file> [--dry-run] [--replace]`: validiert und wendet an, sofern nicht `--dry-run`; migriert ältere `schema_version`s. Führt standardmäßig zusammen (Einträge mit vorhandener ID werden als Konflikte gemeldet, nichts wird geändert, und der Exit-Code ist 5); `--replace` ersetzt alle Endpunkte, Gruppen und Geo-Profile. Sicherheitsrelevante Einstellungen in einer importierten Datei werden nicht angewendet und auf stderr aufgelistet; für Endpunkte außerhalb von Loopback oder mit Autostart werden Warnungen ausgegeben.
- `config path`: gibt Daten- und Konfigurationsverzeichnisse sowie den Socket-Pfad aus, den die CLI verwenden würde.
- `config validate <file>`.
Ungültige Eingaben beenden mit 5 und geben die Validierungsfehler aus.

### `cirquora groups`
- `groups list` (id, name, endpoints, serving)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]` (das Löschen behält die Endpunkte, ohne Gruppe; ohne Terminal ist `--yes` erforderlich)
- `groups start <group>` / `groups stop <group>` (`nothing to start` / `nothing to stop`, wenn die Gruppe keine passenden Endpunkte hat)

### `cirquora logs`
Zeigt das begrenzte Aktivitätslog.
Flags: `--level <error|warn|info|debug>`, `--component <name>`, `--since <duration|timestamp>`, `-n, --lines <n>` (Standard 50), `-f, --follow`, `--grep <text>` (ohne Beachtung der Groß-/Kleinschreibung). `--since` akzeptiert `30s`, `10m`, `2h`, `1d`, Unix-Sekunden oder einen RFC-3339-UTC-Zeitstempel.
Logs enthalten nie Nutzerverkehr, Ziele oder Geheimnisse; `--follow` läuft bis zur Unterbrechung.

### `cirquora geoip`
Lokale GeoIP-Datenbank (siehe [Konfiguration](configuration.md#geoip-datenbank)).
- `geoip status`: Zustand (`missing`, `downloading`, `ready`, `updating`, `error`), Build-Datum, letzte Prüfung und letzte Aktualisierung, Quelle (`tor` oder `direct`), installierte Editionen, letzter Fehler. `--json` gibt das Objekt `GeoipStatus` aus.
- `geoip update [--no-wait]`: prüft sofort auf eine neuere Datenbank und wartet auf das Ergebnis (begrenzt durch `--timeout`, Standard 600 s); `--no-wait` löst nur die Prüfung aus. Wird das Warten durch `--timeout` abgebrochen, beendet der Befehl mit 1 („timed out waiting for the GeoIP check“), während der Daemon weiterläuft. Die App tut das von selbst; verwenden Sie es, um eine Prüfung zu erzwingen oder in Skripten. Die Mock-Engine hat kein Netzwerk, daher bleibt der Zustand dort `missing`.

### `cirquora stats`
Lokale Nutzungsstatistiken (nur Gemessenes, nie Ziele oder Clients; siehe [Statistik](statistics.md)).
- `stats [--range day|week|month|year|all] [--json]`: Zusammenfassung des Bereichs (Standard `week`): Verkehr ein/aus, Verbindungen, gesehene und derzeit lebende verschiedene Exit-IPs, Länder und Netze, Identitätswechsel, Probe-Erfolg, Eindeutigkeitsquote, Sitzungen und Bereitschaftszeit des Tor-Clients, Fakten zum Tor-Netzwerk (oder „no data from the engine“), die Top 10 der Exit-IPs nach Verkehr und die Länder. `--json` gibt den vollständigen `StatsReport` aus.
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`: Tabelle der Exit-IPs (IP, Land, Netz, Nutzungshäufigkeit, Haltedauer, ein, aus, zuletzt gesehen). `--limit` 1-1000 (Standard 20); `--search` passt auf ein IP-Präfix, einen Ländercode, eine ASN oder eine Organisation. `--json` gibt `{"rows": [...], "total": n}` aus.
- `stats export [--format json|csv] [--out FILE]`: die Tabelle der Exit-IPs als JSON oder CSV auf stdout oder in `FILE` (Modus 0600). Der Daemon verweigert Exporte über 48 MiB (verwenden Sie `stats exits --limit/--offset`).
- `stats reset [--yes]`: löscht alle Statistiken. Fragt auf einem Terminal nach einer Bestätigung; ohne Terminal ist `--yes` erforderlich (Exit 2). Die Erfassung läuft weiter, wenn sie aktiviert ist.

Erfassung und Aufbewahrung sind Einstellungen: `cirquora config set stats.enabled false`, `cirquora config set stats.retention_days 90` (7-3650); Änderungen wirken sofort.

### `cirquora system`
Whole-system mode: der gesamte TCP-Verkehr dieses Computers über Tor mit der IP-Exposure-Protection (Kill Switch). Handbuch: [system-mode.md](system-mode.md). Benötigt für alles außer `status`, `lanes` und `restore --dry-run` den privilegierten Helper `cirquora-netd`; ohne ihn beendet `connect` mit 11 und ändert nichts.

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`: verbindet den Modus (Standard `whole-system`; der gewählte Modus wird als `system.mode` gespeichert, den die eine Schaltfläche der Desktop-App und `auto_connect` wiederverwenden). `--lanes` muss 8-22 sein (ein Wert außerhalb des Bereichs oder keine Zahl beendet mit 2, bevor eine Anfrage gestellt wird; der Daemon validiert erneut, Exit 5). `--no-protection` verbindet ohne den Kill Switch: Ihre echte IP ist exponiert, wenn Tor ausfällt; es erfordert eine Bestätigung (`--yes`, oder Exit 2, wenn nicht interaktiv) und wird bis `system protection on` gespeichert. `--lanes` und `--no-protection` werden in den Einstellungen gespeichert. `--accept-incomplete-relay-list` SCHWÄCHT den Kill Switch (erfordert eine Bestätigung wie `--no-protection`): Die C-Tor-Engine kann nicht jedes Relay auflisten, zu dem sie verbinden wird, daher wird ein geschützter Connect damit standardmäßig verweigert (`relay_list_incomplete`); das Flag akzeptiert für genau diesen Connect eine Firewall-Erlaubnis nach bestem Bemühen für Tors Verbindungen (nie gespeichert). Bei `whole-system` wartet der Befehl (bis zu `--timeout`, Standard 180 s), bis der Zustand `connected` oder `degraded` ist, und gibt den Fortschritt auf stderr aus; `--no-wait` kehrt zurück, sobald die Regeln und das TUN installiert und gemessen sind. Exit 0 connected/degraded, 9 beim Timeout noch im Verbindungsaufbau (das Netzwerk bleibt geschützt), 11/12/13 siehe die Tabelle oben, 1 fehlgeschlagen. `--mode proxy-pool` startet die Engine und jeden konfigurierten Endpunkt (kein Helper beteiligt).
- `system disconnect [--restore-network]`: blockieren, abbauen, entschärfen (umgekehrte Reihenfolge). `--restore-network` führt zusätzlich die zustandslose Notfall-Wiederherstellung aus. Proxy-Endpunkte werden nicht angetastet (nutzen Sie `stop --all`).
- `system status [--json]`: Modus, Zustand (`connected (12/12 lanes)`, `BLOCKED`, ...), Schutz (gemessen: `on (armed)`, `on (BLOCKING since ...)`, `OFF`, `UNAVAILABLE`), lebende Lanes, Exit-Länder, mediane Latenz, Flows, Verkehr, blockierte UDP-Pakete, letzter Fehler. `--json` gibt das Objekt `SystemStatus` aus. Exit 0, sobald der Daemon antwortet.
- `system lanes [--json]`: eine Zeile pro Lane (LANE, STATE, EXIT IP, CC, LATENCY, FLOWS, IN, OUT, IP AGE, DUP). Jeder Wert ist gemessen; `-`, wenn unbekannt; `DUP` markiert eine Exit-IP, die mit einer anderen lebenden Lane geteilt wird. `--json` gibt das Array der Lane-Objekte aus. Leer (mit einem Hinweis), wenn nicht verbunden.
- `system refresh [<lane-id>...]`: neue Identität für die angegebenen Lanes, für alle Lanes, wenn keine angegeben sind. Exit 13, wenn nicht verbunden.
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`: Notfall-Wiederherstellung, entfernt jede Regel, Route, jedes TUN-Gerät und jede DNS-Überschreibung; idempotent. Fragt nach einer Bestätigung (nicht interaktiv ohne `--yes`: Exit 2). **Funktioniert ohne den Daemon**: Läuft der Daemon nicht (oder erreicht er seinen Helper nicht), führt der Befehl denselben Code wie die Binärdatei `cirquora-restore` direkt aus und sagt das auf stderr (erfordert Administratorrechte). `--dry-run` kontaktiert den Daemon nie und ändert nichts; es gibt die Befehle aus, die laufen würden (`--platform` zeigt die einer anderen Plattform; nur mit `--dry-run`).
- `system protection on|off [--yes]`: den Kill Switch zur Laufzeit umschalten. `off` erfordert stets eine Bestätigung (`--yes`, oder Exit 2, wenn nicht interaktiv) und wird verweigert, solange das Netzwerk blockiert ist, weil Tor nicht gesund ist (Exit 13; nutzen Sie `system restore`, wenn Sie das Netzwerk zurück brauchen).

### `cirquora daemon stop`
Bittet den Daemon, geordnet zu stoppen (IPC-Befehl `shutdown`): Er stoppt alle Endpunkte und die Engine, gibt Ports frei und entfernt den Socket. Die CLI wartet, bis der Socket keine Verbindungen mehr annimmt (begrenzt durch `--timeout`, Standard 30 s). Exit 3, wenn kein Daemon läuft, 9, wenn der Daemon die Anfrage angenommen hat, aber weiterläuft. Die Autorisierung ist die Berechtigung des Sockets nur für den Eigentümer, wie bei jedem anderen Befehl. `--json` gibt `{"stopped": true}` aus.

### `cirquora version`
Gibt Client-Version, Daemon-Version (falls erreichbar), Engine-Backend und -Version sowie das Build-Ziel aus. `--json` wird unterstützt. Funktioniert ohne Daemon (Exit 0; Daemon-Felder fehlen).

## Beispiele

Die unten gezeigte Ausgabe von `rotate` ist echt, von einem Pool im Live-Tor-Netzwerk (Arti). Die übrigen Ausgaben stammen von einem Daemon mit der Mock-Engine (Fake-Exits `198.18.x.x`), weshalb die Latenz `0ms` beträgt:

```console
$ cirquora status
Engine:       mock (ready)
Endpoints:    3 total, 3 serving, 0 with problems
              healthy 3
...
$ cirquora list --country DE
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP         UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:10801  DE    198.18.63.108   unique  0ms      7s
$ cirquora rotate pool-1
ok    pool-1: 204.8.96.81 -> 147.90.235.20 (unique, 1 attempt(s))
$ cirquora rotate --all --no-wait
..    pool-1: rotating in the background
$ cirquora inspect pool-1 --events 5
$ cirquora logs -f --level warn
$ cirquora --json list | jq '.[].status.exit'
{ "country": "DE", "ip": "198.18.96.38" }
$ cirquora config export --format toml -o backup.toml
exported to backup.toml
$ cirquora config set unique_exit_default false
unique_exit_default updated
$ cirquora config import pool.json --dry-run
would apply: 3 added, 0 updated, 0 removed
$ cirquora daemon stop
daemon stopped
```

Whole-system mode (Daemon mit der Mock-Engine und dem Mock-Helper, wie in den Tests; Fake-Exits `198.18.x.x`):

```console
$ cirquora system connect --lanes 8
connecting (0/8 lanes up)
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
$ cirquora system lanes
LANE  STATE    EXIT IP        CC  LATENCY  FLOWS  IN      OUT     IP AGE  DUP
0     healthy  198.18.40.17   DE  0 ms     0      0 B     0 B     -       -
...
$ cirquora system restore --dry-run --platform linux
DRY RUN: nothing was changed. Commands that would run:
...
```

Skripting: Mit `--json` trägt der Exit-Code weiterhin die Fehlerklasse, sodass `cirquora rotate p1 || echo "rc=$?"` funktioniert (das Rotieren eines gestoppten Endpunkts beendet mit 1 und `endpoint is not running`, ein unbekannter Name beendet mit 4). Der Start vieler Endpunkte liefert Exit 10, wenn nur einige davon gestartet sind. Objekte von `--json list` haben die Form `{config, effective, status}`; der Listen-Port ist `.config.listen_port`.

## Sicherheitsverhalten

- Destruktive Befehle fragen nach, sofern nicht `--yes` gesetzt ist; im nicht interaktiven Modus ohne `--yes` schlagen sie mit Exit 2 fehl.
- Das Aktivieren des Lauschens außerhalb von Loopback ist nicht über ein einzelnes Flag möglich; es erfordert das ausdrückliche Opt-in und die in der Konfiguration definierten Auth-Felder und gibt eine Warnung aus.
