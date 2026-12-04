> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Architektur

Status: Pre-Alpha. Der Proxy-Pool ist unter macOS (und headless in Linux-Containern) verifiziert; der Whole-system mode (Ganzsystemmodus) ist experimentell und nur in einem Linux-Container-Labor verifiziert ([system-mode.md](system-mode.md#status-was-verifiziert-ist-und-was-nicht)). Implementiert und getestet: Kern, Engine-Abstraktion, Arti-Backend (live verifiziert), C-Tor-Backend (einmal live mit Tor 0.4.9.17 verifiziert), Proxy-Listener, Health und Metriken, SQLite-Speicherung, Manager und Daemon, IPC (Unix-Socket; Windows-Pipe ungetestet), die CLI, der Pool mit eindeutigen Exits samt Rotation, die optionale HTTP-API (Cargo-Feature `http-api`, teilweise), der Secret-Resolver für den OS-Schlüsselbund sowie die Desktop-Oberfläche und die Tauri-Shell (einschließlich eines signierten Updaters, der inaktiv ist, bis Signaturschlüssel konfiguriert sind), Nutzungsstatistiken und der Whole-system mode (Lanes, TUN mit einem Userspace-TCP-Stack, DNS über Tor, der privilegierte Helper und der Kill Switch). Siehe [roadmap.md](../../roadmap.md), die Backend-Notizen ([Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md)) und die [Entwurfsnotizen](../../design-notes.md) (alle englisch).

## Inhalt

- [Komponenten](#komponenten)
- [Terminologie](#terminologie)
- [Datenfluss](#datenfluss)
- [Whole-system mode](#whole-system-mode)
- [Statistics](#statistics)
- [Health-Zustandsautomat](#health-zustandsautomat)
- [Prozessmodelle](#prozessmodelle)
- [Bedrohungsmodell und Sicherheitsgrenzen](#bedrohungsmodell-und-sicherheitsgrenzen)

## Komponenten

<p align="center">
  <img src="../../assets/components.svg" alt="Cirquora-Komponenten: Clients erreichen den Daemon per IPC oder die Desktop-App bettet den Manager ein; der Manager steuert Proxy-Listener, Health-Monitor und Metriken, mit SQLite-Speicher, lokaler GeoIP-Datenbank und cirquora-core; die Listener rufen das TorEngine-Trait (Arti, C Tor oder ein reiner Test-Mock) ins Tor-Netzwerk auf" width="100%">
</p>

Crate-Grenzen und Zusammenlegungen (z. B. der Pool innerhalb des Managers, Geodaten von der Engine) stehen in [design-notes.md](../../design-notes.md#workspace-layout) (englisch).

### Crates

| Crate | Rolle |
|---|---|
| `cirquora-core` | Domänenmodelle, Einstellungen, Validierung, Fehlercodes, Enums für Health- und Engine-Zustände |
| `cirquora-engine` | Das `TorEngine`-Trait, Stream-Optionen für Isolation und Geo-Richtlinie, Mock-Engine (nur Entwicklung) |
| `cirquora-engine-arti` | Arti-Backend |
| `cirquora-engine-ctor` | C-Tor-Backend (ein `tor`-Kindprozess, Control-Port-Attacher) |
| `cirquora-proxy` | SOCKS5- und HTTP-CONNECT-Listener, Relay, Verbindungslimits |
| `cirquora-health` | Health-Zustandsautomat pro Endpunkt und Supervisor |
| `cirquora-metrics` | Aggregierte Metriken und Status-Batches mit begrenzter Rate |
| `cirquora-storage` | SQLite-Speicherung, Migrationen, Profil-Import und -Export |
| `cirquora-geo` | Lokales GeoIP: im laufenden Betrieb austauschbarer GeoLite2-Reader (`maxminddb`), validierender atomarer Updater, selbstlaufender Update-Dienst ([design-notes.md](../../design-notes.md#geoip-database), englisch) |
| `cirquora-ipc` | Versioniertes zeilengetrenntes JSON-Protokoll, Transport über Unix-Socket / Named Pipe, Client und Server |
| `cirquora-lanes` | Whole-system mode: der Pool aus 8 bis 22 Lanes (dauerhafte Tor-Identitäten mit Probes, Ersetzung mit Backoff, Markierung doppelter Exits) und der Dispatcher (sticky oder round robin) |
| `cirquora-tunstack` | Whole-system mode: Userspace-TCP/IP-Stack über einem TUN-Gerät; jeder TCP-Flow geht an einen Flow-Handler (Lane plus Engine), DNS auf Port 53 an einen DNS-Handler, alles andere ist Richtlinie (UDP und IPv6 blockiert) |
| `cirquora-dns` | Whole-system mode: beantwortet rohe DNS-Nachrichten durch Auflösung über die Tor-Engine (`TorEngine::resolve`), nie über den System-Resolver; über UDP und TCP |
| `cirquora-netd` | Der privilegierte Helper `cirquora-netd`, das eigenständige `cirquora-restore`, die die Reihenfolge erzwingende Plan-Engine, das Wire-Protokoll, der Client und die Backends für Linux (nftables, Policy-Routing), macOS (pf, utun) und Windows (WFP, Wintun) |
| `cirquora-system` | Der Orchestrator des Whole-system mode (`SystemController`): Zustandsautomat, Connect-Reihenfolge, Umgang mit Tor-Ausfall, Schleife der Relay-Allowlist, Drift-Reparatur, Statistik-Hook |
| `cirquora-stats` | Gebündelte, datenschutzfreundliche Erfassung von Statistiken (stündliche und tägliche Aggregate) und begrenzte Berichtsabfragen |
| `cirquora-daemon` | Die Manager-Bibliothek und die Headless-Binärdatei `cirquora-daemon`; optionale HTTP-API auf Loopback (Feature `http-api`: Bearer-Token, `Host`-Prüfung, [api.md](../../api.md), englisch); Engine-Factory (`arti`, `ctor`, `mock` per Feature); Secret-Resolver für Schlüsselbund / Umgebung; Logik für eindeutige Exits und Rotation; Anbindung des GeoIP-Dienstes; Hosting des System-Controllers und des Statistik-Recorders |
| `cirquora-cli` | Der Befehl `cirquora` |
| `apps/desktop` | Tauri-2-Shell (`src-tauri`: eingebettetes oder Background-Daemon-Backend, Tray, Close to tray, Schlüsselbund-Schreiber, signierter Updater (inaktiv, bis Schlüssel existieren), Befehle für den Helper-Installer, Tray) und React-Oberfläche (`ui`: neun Bildschirme und eine SVG-Diagrammbibliothek) |

### GeoIP-Datenbank

Der Manager besitzt eine `GeoDb` (sperrfrei, im laufenden Betrieb austauschbar) und einen `GeoService`. Die an jeden Verbraucher gereichte Engine ist so umhüllt, dass jeder geprobte Exit lokal mit Land (nur wenn die Engine keines gemeldet hat), Stadt und ASN angereichert wird. Der Dienst lädt die GeoLite2-Dateien über den Tor-Client (Isolationsschlüssel `sys:geoip`) oder, als ausdrückliches Opt-in, direkt herunter und aktualisiert sie; Versionsprüfung, Validierung, atomares Ersetzen und Lizenzhinweise stehen in [design-notes.md](../../design-notes.md#geoip-database) (englisch).

## Terminologie

Diese Begriffe sind in Code, Oberfläche und Dokumentation nicht austauschbar.

| Begriff | Bedeutung in Cirquora | Zuständig |
|---|---|---|
| **Proxy-Endpunkt** (proxy endpoint) | Ein lokaler Listener (`ProxyConfig`: IP, Port, Protokoll), der SOCKS5- oder HTTP-CONNECT-Clients annimmt. Ein „logischer Endpunkt“. | `cirquora-proxy` / Manager |
| **Tor-Client** (Tor client) | Eine Engine-Instanz (`TorEngine`): führt den Bootstrap durch, hält Verzeichnis-/Guard-Zustand, baut Circuits auf. Wird von allen Endpunkten gemeinsam genutzt. | Engine-Backend |
| **Circuit** | Ein vom Client aufgebauter Pfad über Tor-Relays. Intern in der Engine; nicht pro Endpunkt sichtbar. | Engine-Backend |
| **Stream** | Eine weitergeleitete TCP-Verbindung, die über einen Circuit läuft. Geöffnet über `TorEngine::connect`. | Engine-Backend |
| **Isolationsschlüssel** (isolation key) | Wert pro Endpunkt; Streams mit verschiedenen Schlüsseln dürfen sich keinen Circuit teilen. | Manager / Engine |
| **Exit-Relay** (exit relay) | Das letzte Relay eines Circuits, das sich mit dem Ziel verbindet. | Tor-Netzwerk |
| **Exit-IP** (exit IP) | Die Adresse, die das Ziel sieht. Eine Beobachtung aus `probe_exit`; Tor verspricht sie nie als eindeutig oder stabil. Cirquora erzwingt Eindeutigkeit innerhalb des Pools nach bestem Bemühen (siehe unten), es setzt sie nicht voraus. | `ExitInfo` |

1000 logische Endpunkte sind nicht 1000 unabhängige Circuits oder 1000 eindeutige IPs.

### Eindeutige Exits und Rotation (nach bestem Bemühen)

Tor wählt Exits nach Bandbreite gewichtet und vermeidet nicht, zwei Isolationsschlüsseln denselben Exit zu geben; Kollisionen nehmen daher mit der Poolgröße (Geburtstagseffekt) und mit einer restriktiven Geo-Richtlinie zu. Der Manager führt deshalb ein begrenztes Register `Exit-IP -> Endpunkte` der *bedienenden* Endpunkte, das ausschließlich aus gemessenen Proben gefüllt wird (die Probe verwendet denselben Isolationsschlüssel wie der Verkehr des Endpunkts). Wird ein Endpunkt mit `unique_exit` bereit, wechselt den Exit oder ist der neuere von zwei Endpunkten mit demselben Exit, ruft der Manager `TorEngine::rotate_isolation(key)` auf (ein neues Isolations-Token nur für diesen Endpunkt; andere Endpunkte behalten ihre Circuits), prüft erneut und wiederholt das bis zu 8 Mal mit einer kleinen jitternden Verzögerung unter einer globalen Nebenläufigkeitsgrenze (4). Konvergiert er nicht, wird der Endpunkt mit einem klaren `last_error` als `Degraded` gehalten; `exit_unique` in `ProxyStatus` ist immer der gemessene Zustand. Sticky-Endpunkte weichen nie und werden nie automatisch rotiert; ein Timer rotiert Endpunkte mit `rotation.interval_secs` (mindestens 30 s).

## Datenfluss

<p align="center">
  <img src="../../assets/data-flow.svg" alt="Datenfluss in sieben Schritten: Anwendung, Proxy-Listener, TorEngine connect, Tor-Circuit und -Stream mit in beide Richtungen kopierten Bytes, danach Aktualisierung von Health, Metriken und Speicher; kein direkter Fallback" width="100%">
</p>

1. Eine Anwendung verbindet sich mit `127.0.0.1:<port>` und spricht SOCKS5 oder HTTP CONNECT.
2. Der Proxy-Listener prüft die Limits (Verbindungsobergrenzen pro Endpunkt und global) und parst dann die Anfrage. Domainnamen bleiben unaufgelöst.
3. Er ruft `engine.connect(target, StreamOptions { isolation, geo })` auf. Die Engine wählt oder baut einen Circuit, der zu Isolationsschlüssel und Geo-Richtlinie passt, oder schlägt fehl.
4. Bei Erfolg werden Bytes bidirektional kopiert; Byte- und Verbindungszähler speisen den Metrik-Aggregator. Bei einem Fehler erhält der Client einen protokollgerechten Fehler. Es gibt keinen Rückfall auf eine direkte Verbindung.
5. Passive Fehlerzähler und aktive Proben mit niedriger Rate (`probe_exit`) speisen den Health-Zustandsautomaten, der den Endpunkt-Zustand aktualisiert.
6. Der Metrik-Aggregator veröffentlicht Snapshots mit begrenzter Rate; Oberfläche/CLI/API erhalten nur Aggregate und Zustandsänderungen, nie Ereignisse pro Verbindung.
7. Die Speicherung erhält Konfigurationsänderungen, begrenzte Einträge des Aktivitätslogs und aggregierte Statistiken.

## Whole-system mode

Ein zweites Front-End für dieselbe `TorEngine`. Statt eines lokalen Listeners pro Endpunkt gelangt der Verkehr des Betriebssystems in ein TUN-Gerät; der Stack in `cirquora-tunstack` terminiert jeden TCP-Flow und übergibt ihn an eine Lane; DNS wird von `cirquora-dns` über Tor beantwortet; UDP und IPv6 werden blockiert. Der Daemon läuft ohne Administratorrechte: Der einzige privilegierte Prozess ist der Helper (helper) `cirquora-netd`, der zuerst den Kill Switch installiert, dann das TUN-Gerät, die Routen und den Resolver, und den TUN-Deskriptor über einen lokalen Socket an den Daemon übergibt. Die Reihenfolge „erst blockieren, dann tunneln“ wird von der Plan-Engine des Helpers erzwungen, nicht per Konvention.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Pfad des Whole-system mode: Anwendungen, TUN-Gerät, Userspace-TCP-Stack, Lanes, gemeinsame TorEngine, Tor-Netzwerk; der privilegierte Helper cirquora-netd erzeugt das TUN-Gerät und den Firewall-Kill-Switch; cirquora-restore entfernt alles ohne den Daemon" width="100%">
</p>

Einzelheiten: [system-mode-architecture.md](../../system-mode-architecture.md) (Zustandsautomat, Connect-Reihenfolge, Schleife der Relay-Allowlist, Drift-Reparatur, Invarianten), [system-mode-sequence.svg](../../assets/system-mode-sequence.svg) und [system-mode-states.svg](../../assets/system-mode-states.svg), die Entscheidung [design-notes.md](../../design-notes.md#whole-system-mode) und der Leak-Katalog [system-mode-threat-model.md](../../system-mode-threat-model.md) (alle englisch). Der Proxy pool und der Whole-system mode lassen sich auf **Home** wählen; es sind getrennte Modi (`system.mode`) über einer Engine. Verifizierung: nur Linux-Container-Labor; die Backends für macOS und Windows liefen nie auf einem echten System.

## Statistics

Der Daemon besitzt einen Recorder (`Manager::stats_recorder()`); Quellen sind Endpunkt-IDs und im Whole-system mode `lane:N`. Ereignisse (Exit gesehen, Identitätswechsel, Probe-Ergebnis, Verkehrszähler) werden in SQLite zu stündlichen und täglichen Aggregaten gebündelt, ohne den Verkehrspfad zu berühren, mit einem Aufbewahrungszeitraum und festen Obergrenzen für Zeilen. Für Ziele und Client-Adressen gibt es weder Spalte noch API. Berichte sind begrenzte Abfragen (`stats_report`, `stats_overview`, `stats_exit_ips`), die vom Bildschirm Statistics, von `cirquora stats` und von zwei schreibgeschützten HTTP-Routen genutzt werden. Siehe [statistics.md](statistics.md).

## Health-Zustandsautomat

Neun Zustände (`HealthState` in `cirquora-core`). Die Implementierung liegt in `cirquora-health` (`machine.rs`); das Diagramm zeigt die dort implementierten Übergänge, keine frühere Entwurfsskizze: `Recovering` kehrt mit dem Wiederherstellungs-Timer zu `Starting` zurück (oder zu `Failed`, wenn die Versuche erschöpft sind), `Failed` wird nur durch ein manuelles `start` verlassen, ein Engine-Ausfall versetzt Endpunkte in `Recovering`, ein fataler Fehler in `Failed`, und `stop` wird aus jedem laufenden Zustand akzeptiert.

<p align="center">
  <img src="../../assets/health-states.svg" alt="Gesundheits-Zustandsautomat eines Endpoints mit neun Zuständen: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping und die Übergänge zwischen ihnen" width="100%">
</p>

Von der Spezifikation geforderte Eigenschaften: begrenzte Wiederholungen, exponentielles Backoff mit Jitter, ein Circuit Breaker, der Neustart-Schleifen verhindert, eine Obergrenze für gleichzeitige Proben und Isolation (ein ausfallender Endpunkt darf andere nicht beeinträchtigen). `is_serving()` umfasst Ready, Healthy und Degraded; `is_problem()` umfasst Degraded, Recovering und Failed.

Hinweis: Der Engine-Zustand (`EngineState`: stopped, bootstrapping, ready, failed, stopping) ist vom `HealthState` pro Endpunkt getrennt.

## Prozessmodelle

| Modus | Wo der Manager läuft | Wenn die GUI schließt |
|---|---|---|
| Desktop | Eingebettet im Tauri-Prozess | Endpunkte stoppen |
| Background | `cirquora-daemon` | Endpunkte laufen weiter |
| Headless / CLI | `cirquora-daemon`, gesteuert über die CLI | entfällt |

Steuerkanal: Unix-Domain-Socket (unter macOS verifiziert) oder Windows Named Pipe (implementiert, nie unter Windows ausgeführt) mit Berechtigungen nur für den Eigentümer, zeilengetrennte JSON-Anfragen/-Antworten ([design-notes.md](../../design-notes.md#ipc-and-daemon-model), englisch). Der Befehl `shutdown` stoppt den Daemon geordnet (`cirquora daemon stop` und „Stop background service“ der Desktop-App).

Listener-Passwörter liegen im Schlüsselbund des Betriebssystems (Dienst `dev.cirquora.app`, Account = `secret_ref` des Endpunkts). Die Desktop-Shell schreibt sie; der eingebettete Manager und `cirquora-daemon` lesen sie (Daemon: Schlüsselbund, dann Umgebungsvariablen `CIRQUORA_SECRET_<REF>`). Die Einstellung des Betriebsmodus wirkt beim nächsten Start der App; sie wird nicht live umgeschaltet.

## Bedrohungsmodell und Sicherheitsgrenzen

Schutzgüter: die echte IP des Benutzers (gegenüber Zielen), Endpunkt-Konfigurationen, Listener-Zugangsdaten, der lokale Steuerkanal.

| Bedrohung | Gegenmaßnahme | Restrisiko |
|---|---|---|
| Andere Rechner erreichen einen lokalen Endpunkt | Standardmäßig Loopback-Bind; externer Bind erfordert Opt-in, Auth und Warnung | Falsch konfigurierte Firewall bei aktiviertem Opt-in |
| Andere lokale Benutzer steuern den Daemon | Socket/Pipe nur für den Eigentümer | Malware im selben Konto liegt außerhalb des Umfangs |
| Böse Webseite spricht mit dem lokalen Proxy oder der API | API standardmäßig aus, Loopback, Token-Auth; der Proxy verlangt einen ausdrücklichen Protokoll-Handshake; keine CORS-Freigabe | Browserbasierte Angriffe auf Loopback-Dienste sind eine bekannte Klasse; siehe [security.md](security.md) |
| Fehlerhafte Konfigurations-/IPC-Eingabe (Injection, Path Traversal) | Typisierte Validierung an jeder Grenze | Fehler; abgedeckt durch Sicherheits-Regressionstests (geplant) |
| Geheimnis-Leck | Schlüsselbund, geschwärzte Logs, keine Geheimnisse in Exporten | Verfügbarkeit des Schlüsselbunds variiert je nach Plattform |
| Stille direkte Verbindung | Vertrag von `TorEngine::connect`: fail closed | Anwendungen, die den Proxy umgehen, werden von Cirquora nicht verwaltet |
| Ressourcenerschöpfung | Limits für Endpunkte, Verbindungen, parallele Starts/Proben; begrenzte Warteschlangen | Reale Kapazität ungemessen |
| Verwundbare Abhängigkeiten | cargo-deny, cargo-audit, npm audit in der CI | Zero-Days |

Außerhalb des Umfangs im Modus Proxy pool (siehe [design-notes.md](../../design-notes.md#security-boundaries); der Whole-system mode löst die Punkte 1, 2 und 7 für sich teilweise ab, siehe [design-notes.md](../../design-notes.md#whole-system-mode) und sein [Bedrohungsmodell](../../system-mode-threat-model.md), alle englisch): systemweiter Leak-Schutz, Apps, die den Proxy ignorieren, Fingerprinting von Anwendungen, UDP, garantiert eindeutige Exits (Eindeutigkeit wird nur nach bestem Bemühen erzwungen), Schutz davor, dass das Exit-Relay unverschlüsselten Verkehr beobachtet.
