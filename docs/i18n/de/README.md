> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

<div align="center">

<img src="../../assets/logo.svg" alt="Cirquora-Logo" width="120" height="120">

# Cirquora

**Ein Pool lokaler Tor-Proxys mit jeweils eigener Exit-IP, ein „New IP“ per Klick und Länderkontrolle pro Proxy-Endpunkt. Oder den ganzen Computer mit einem Kill Switch über Tor leiten (experimentell).**
Als Desktop-App oder als Headless-Dienst im Dauerbetrieb (24/7) nutzbar.

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Français](../fr/README.md) · **Deutsch** · [日本語](../ja/README.md) · [한국어](../ko/README.md)

</div>

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="Cirquora-Bildschirm „Proxies“ mit geöffnetem Inspector" width="900"><br>
  <sub>Der Bildschirm „Proxies“ mit Inspector. Screenshot der Oberfläche, die gegen das <b>Entwicklungs-Backend (Beispieldaten)</b> läuft, nicht gegen ein echtes Tor-Netzwerk. Aufgenommen am 2026-12-04.</sub>
</p>

> **Beta (erste öffentliche Version 0.9.8).** Der Proxy-Pool-Modus ist nur unter macOS (Apple Silicon) vollständig verifiziert; unter Linux wurden nur der Kommandozeilen-Daemon und die CLI ausgeführt (arm64 und x86_64 emuliert), mit echtem Tor in Debian-12-Containern. **Der Modus „Gesamtes System“ ist experimentell:** Sein Linux-Backend hat in Docker-Containern ein Leak-Labor mit Paketmitschnitt bestanden (nie auf einem echten Desktop oder mit echter Netzwerkkarte), die **Backends für macOS und Windows wurden nie auf einem echten System ausgeführt**, und unter Windows wurde hier überhaupt nichts getestet (nur Cross-Kompilierung). Release-Dateien erzeugt der Release-Workflow, wenn ein Versions-Tag gepusht wird (das erste ist `0.9.8`, ein Pre-Release mit unsignierten Installern; siehe [Schnellstart](#schnellstart)); zeigt die Releases-Seite dieses Repositorys noch kein Release, bauen Sie aus dem Quellcode. Schnittstellen können sich noch ändern. Details je Plattform und Funktion: [Status](#status-und-verifizierung).

> **Kein offizielles Produkt des Tor Project.** Cirquora ist ein unabhängiges Projekt und steht in keiner Verbindung zum Tor Project, wird weder von diesem unterstützt noch gesponsert. „Tor“ ist eine Marke des Tor Project, Inc.

## Was es ist

Viele Werkzeuge benötigen einen Proxy: Scraper, Test-Harnesses, Browser, Download-Manager, Bots, QA-Suites. Cirquora stellt Ihnen **einen Pool lokaler Proxy-Endpunkte** (proxy endpoints) bereit, die jeweils SOCKS5 oder HTTP CONNECT sprechen (Sie wählen pro Endpunkt), zum Beispiel `127.0.0.1:10801`, `127.0.0.1:10802`, ... Jeder Endpunkt leitet seinen Datenverkehr über Tor und ist von den anderen isoliert, sodass verschiedene Endpunkte verschiedene Circuits nutzen. Cirquora **misst anschließend die Exit-IP jedes Endpunkts**, und wenn zwei Endpunkte auf derselben Exit-IP landen, rotiert es einen davon, bis der Pool unterschiedliche Exit-IPs hat.

Damit können Sie:

- beliebige Software auf einen beliebigen Endpunkt richten (`socks5h://127.0.0.1:10801`) oder den gesamten Pool mit einem Klick als Liste exportieren;
- **New IP** drücken, um für einen Endpunkt, eine Auswahl oder den ganzen Pool eine neue Exit-IP zu erhalten, während die übrigen ihre behalten;
- einen Endpunkt auf Exit-Länder festlegen (Erlaubnisliste, Ausschlussliste, strikt oder nach bestem Bemühen);
- es unbeaufsichtigt als Daemon betreiben (eine systemd-Unit, ein Installer für einen macOS-LaunchAgent und ein Docker-Image werden mitgeliefert; die systemd-Unit wurde auf keinem echten Host ausgeführt) und über die CLI steuern oder die Desktop-Oberfläche verwenden.

Alle Endpunkte teilen sich einen Tor-Client (Tor client): Ein Pool aus 1000 Endpunkten sind 1000 lokale Listener, nicht 1000 Tor-Prozesse.

**Whole-system mode (experimentell).** Statt jedes Programm auf einen Endpunkt zu richten, leitet eine Schaltfläche auf dem Bildschirm **Home** den gesamten TCP-Verkehr des Computers über Tor, beantwortet DNS über Tor, blockiert UDP und IPv6 und trennt (mit **IP exposure protection**, standardmäßig an) das Netzwerk, statt jemals auf eine direkte Verbindung zurückzufallen. Er benötigt einen kleinen privilegierten Helper (helper, `cirquora-netd`) und betreibt 8 bis 22 Tor-Identitäten („Lanes“, lanes) parallel. Lesen Sie [system-mode.md](system-mode.md) und seine [Grenzen](system-mode.md#grenzen-was-nicht-geschützt-wird), bevor Sie ihn nutzen; er ist unter macOS und Windows **nicht** verifiziert.

## Funktionen

| | |
|---|---|
| **Pool mit eindeutigen Exits** | Gemessene Exit-IP pro Endpunkt, Erkennung von Duplikaten (Badge `dup`, Spalte `UNIQUE`), automatische Rotation des neueren von zwei kollidierenden Endpunkten. Nach bestem Bemühen, siehe [Wie die Eindeutigkeit funktioniert](#wie-die-eindeutigkeit-funktioniert-und-ihre-grenzen). |
| **New IP** | Pro Endpunkt, für eine Auswahl, eine Gruppe oder den ganzen Pool, über die Oberfläche; über die CLI (`cirquora rotate`); einzeln pro Endpunkt über die optionale HTTP-API. Die anderen Endpunkte behalten ihre Circuits. |
| **Automatische und „sticky“ Rotation** | New IP alle N Sekunden (mindestens 30) oder „sticky“, um eine IP so lange wie möglich zu behalten (ein Sticky-Endpunkt ist außerdem von der Eindeutigkeits-Rotation ausgenommen). |
| **Exit-Land pro Endpunkt** | Erlaubnis- und Ausschlusslisten, strikter Modus, der geschlossen fehlschlägt, statt die Vorgabe aufzuweichen. Gespeicherte Geo-Profile, Gruppenstandards mit Überschreibungen pro Endpunkt. |
| **Zwei Tor-Backends** | Arti (reines Rust, Standard) und die Tor-Binärdatei in C, hinter einer gemeinsamen `TorEngine`-Schnittstelle. Siehe [den Vergleich](#arti-vs-c-tor). |
| **SOCKS5 und HTTP CONNECT** | Standardmäßig Loopback; DNS wird am Exit-Relay aufgelöst. Kein stiller Rückfall auf eine direkte Verbindung. Loopback- und private Zieladressen werden abgewiesen. |
| **Health-Überwachung und Wiederherstellung** | Health-Zustandsautomat mit neun Zuständen, aktive Exit-Probes, begrenztes Backoff mit Circuit Breaker. **Auto-Recover** (standardmäßig aktiv, pro Proxy oder Gruppe) startet einen ausgefallenen Endpunkt in einem langsamen Takt neu, der nie aufgibt, und startet nie einen Endpunkt neu, den Sie selbst gestoppt haben. Ein ausfallender Endpunkt beeinträchtigt die anderen nicht. |
| **Desktop, Daemon, CLI** | Oberfläche mit Tauri 2 + React (dunkel, hell oder Systemdesign; Englisch und Russisch; Landesflaggen), Headless-`cirquora-daemon`, skriptbare `cirquora`-CLI mit `--json`. |
| **Lokales GeoIP** | Exit-Land und Netz (ASN) werden auf Ihrem Computer aus GeoLite-Daten aufgelöst (die Stadt ist ein Opt-in-Schalter, etwa 50 MB). Download beim ersten Start über Tor und automatische Aktualisierung; nichts wird an einen Abfragedienst gesendet. Siehe [design-notes.md](../../design-notes.md#geoip-database) (englisch). |
| **Export für andere Software** | Zeilen im Format `socks5://127.0.0.1:PORT` oder `host:port`; die Oberfläche kopiert fertige Snippets für curl, Firefox, Chrome, Python, Node und proxychains; Docker-Rezepte stehen im [Handbuch](using-with-other-software.md). |
| **Whole-system mode** (experimentell) | „Connect“ per Schaltfläche auf **Home**: der gesamte TCP-Verkehr des Computers über Tor, DNS über Tor beantwortet, UDP und IPv6 blockiert, optionale LAN-Ausnahme. Eigenes TUN-Gerät und Userspace-TCP-Stack, keine Einrichtung pro Anwendung. [Handbuch](system-mode.md). |
| **Lanes** | 8 bis 22 dauerhafte Tor-Identitäten mit eigenen Circuits; neue Verbindungen werden darauf verteilt (sticky oder round robin), tote Lanes werden ersetzt, doppelte Exit-IPs werden markiert. Bildschirm **Lanes** und `cirquora system lanes`. |
| **IP exposure protection** | Ein Kill Switch in der Betriebssystem-Firewall, im Whole-system mode standardmäßig an: Ist Tor nicht nutzbar, wird das Netzwerk blockiert, nicht durchgelassen. Der Zustand wird aus den echten Regeln gelesen. Das Ausschalten erfordert eine ausdrückliche Bestätigung. `cirquora system restore` bringt das Netzwerk zurück, auch ohne Daemon. |
| **Statistics** | Eine lokale, gemessene Aufzeichnung gefundener und genutzter Exit-IPs, des Verkehrs pro Stunde, Endpunkt und Exit, von Identitätswechseln und Probe-Ergebnissen, mit einer SVG-Diagrammbibliothek (Fläche, Balken, Donut, Heatmap, Histogramm) und JSON/CSV-Export. Nie Ziele oder Clients. [Einzelheiten](statistics.md). |
| **Sicher in der Grundeinstellung** | Lokaler Steuer-Socket nur für den Eigentümer, Listener nur auf Loopback, Zugangsdaten im Schlüsselbund des Betriebssystems (oder in einer Umgebungsvariable auf Headless-Hosts), keine Telemetrie. Siehe [Sicherheitsmodell](#sicherheitsmodell). |

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="Bildschirm „Home“ mit verbundenem Whole system"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Bildschirm „Lanes“"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: eine Schaltfläche, Moduswahl, IP exposure protection</sub></td>
    <td align="center"><sub>Lanes: die Tor-Identitäten des Whole-system mode</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Bildschirm „Statistics“"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Bildschirm „Overview“"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics (die Beispieldaten sind in der App als „Demo data“ gekennzeichnet)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Bildschirm „Settings“"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>Dunkles Design, aufgenommen am 2026-12-04 gegen das **Entwicklungs-Backend der Oberfläche (simulierte Daten und ein simulierter Helper)**, in der Titelleiste als „Dev backend“ gekennzeichnet. Die gezeigten IP-Adressen, Lanes und Zahlen sind Beispieldaten, kein echtes Tor-Netzwerk und keine echte Netzwerkänderung. Echte Läufe gegen Tor finden sich in der Kommandozeilen-Ausgabe weiter unten.</sub>

## Architektur

<p align="center">
  <img src="../../assets/architecture.svg" alt="Cirquora-Architektur: Ihre Software verbindet sich mit lokalen Proxy-Endpoints; die Endpoints öffnen Streams über eine gemeinsame TorEngine (Arti oder C Tor) ins Tor-Netzwerk und weiter zu Zielseiten; der Manager steuert Endpoints und Engine; Desktop-App, CLI und HTTP-API steuern den Manager per IPC" width="100%">
</p>

Ein Tor-Client, viele Endpunkte, ein Isolationsschlüssel (isolation key) pro Endpunkt. Mehr dazu in [architecture.md](architecture.md).

**Der Whole-system mode** ergänzt dieselbe Engine um ein zweites Front-End: Der Verkehr des Betriebssystems gelangt in ein TUN-Gerät, ein Userspace-TCP-Stack macht daraus Streams, und die Streams werden auf 8 bis 22 Lanes der gemeinsamen Engine verteilt. Der privilegierte Helper `cirquora-netd` (ein eigener Prozess) installiert den Firewall-Kill-Switch, das TUN-Gerät, die Routen und die DNS-Einstellungen; der Daemon selbst braucht keine Administratorrechte.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Whole-system mode: Alle Anwendungen gelangen in ein TUN-Gerät; ein Userspace-TCP-Stack im Cirquora-Daemon verteilt Streams auf Lanes der gemeinsamen TorEngine und weiter ins Tor-Netzwerk; der privilegierte Helper cirquora-netd erzeugt das TUN-Gerät und installiert den Firewall-Kill-Switch; cirquora-restore entfernt alles ohne den Daemon" width="100%">
</p>

Entwurf: [docs/system-mode-architecture.md](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md#whole-system-mode), Bedrohungsmodell [docs/system-mode-threat-model.md](../../system-mode-threat-model.md) (alle englisch).

## Wie die Eindeutigkeit funktioniert und ihre Grenzen

Tor wählt Exit-Relays nach Bandbreite gewichtet und **verspricht nicht**, dass zwei Circuits verschiedene Exits erhalten. Wächst der Pool (Geburtstagseffekt) oder lässt eine Länderrichtlinie nur wenige Exits zu, werden Kollisionen wahrscheinlich. Cirquora setzt Eindeutigkeit daher nicht voraus, sondern misst und erzwingt sie:

1. Sobald ein Endpunkt bereit ist, sendet Cirquora über den eigenen Isolationsschlüssel dieses Endpunkts eine kleine HTTP-Klartextanfrage und zeichnet die dabei beobachtete **Exit-IP** auf.
2. Es führt ein Register `Exit-IP -> Endpunkte` der *bedienenden* (serving) Endpunkte. Ist die neue Exit-IP bereits vergeben, erhält der neuere Endpunkt einen **neuen Isolationsschlüssel** (neue Circuits, andere Endpunkte bleiben unberührt) und wird erneut geprüft, höchstens 8 Versuche.
3. Gelingt keine eindeutige Exit-IP (zum Beispiel weil der Pool größer ist als die Zahl der für seine Länderrichtlinie verfügbaren Exits), bleibt der Endpunkt aktiv, wird aber mit einer ausdrücklichen Meldung als **degraded** markiert. Er täuscht nichts vor.
4. `exit_unique` im Status ist immer der **gemessene** Zustand: eindeutig, Duplikat oder unbekannt.

Wie gut das gelingt, hängt von der Poolgröße und der Länderrichtlinie ab: Eine strikte Richtlinie für ein Land mit wenigen Exit-Relays kann einem großen Pool keine verschiedenen IPs geben. Erwartete Kollisionsraten, Obergrenzen pro Land und Live-Prüfungen stehen in [docs/uniqueness.md](../../uniqueness.md) (englisch).

Was dies **nicht** leistet:

- Keine Garantie. Eindeutigkeit gilt nach bestem Bemühen und kann scheitern oder kurzzeitig entfallen (zum Beispiel wenn Tor einen abgelaufenen Circuit selbst ersetzt).
- Bestehende Verbindungen behalten bei der Rotation eines Endpunkts ihren alten Circuit; nur neue Verbindungen nutzen den neuen.
- Zwei verschiedene IPs können demselben Betreiber oder demselben /16-Netz gehören. „Verschiedene IP“ bedeutet nicht „verschiedener Betreiber“.
- Die vom Daemon gemeldete IP ist die, die die Probe gesehen hat, und die Probe ist eine einfache HTTP-Anfrage, sodass das Exit-Relay, das sie trägt, eine falsche IP melden könnte. In Live-Läufen trat eine `curl`-Anfrage über einen SOCKS5-Endpunkt manchmal von einer anderen IP aus als der letzten Probe (siehe den Mitschnitt unten; vermutlich ein Circuit-Austausch zwischen Probe und Anfrage). Behandeln Sie den gemeldeten Exit als Beobachtung. Die gemessenen Ergebnisse der Pool-Tests stehen in [docs/arti-backend-notes.md](../../arti-backend-notes.md) (englisch).
- Exit-Länder stammen aus GeoIP-Daten (der lokalen GeoLite-Datenbank oder, bis sie heruntergeladen ist, der eigenen Tabelle der Tor-Engine) und können falsch sein.
- Dieses Produkt enthält GeoLite-Daten, die von MaxMind erstellt wurden und unter <https://www.maxmind.com> erhältlich sind. Die Datenbanken werden zur Laufzeit heruntergeladen und sind nicht Teil dieses Repositorys.

## Schnellstart

> **Neu hier? Folgen Sie [INSTALL.md](INSTALL.md):** Schritt-für-Schritt-Anleitung zum Herunterladen eines Releases oder zum Bauen aus dem Quellcode unter macOS, Linux und Windows, mit einer Kontrolle, ob alles funktioniert. Die folgenden Abschnitte sind die Kurzfassung.

**Release-Pakete** (Desktop-Installationsprogramme für macOS, Linux und Windows sowie CLI- und Daemon-Archive) hängen am GitHub-Pre-Release jedes Versions-Tags, beginnend mit `0.9.8`; Dateinamen, Prüfsummenkontrolle und die Gatekeeper-/SmartScreen-Schritte für die nicht signierten Builds stehen in [docs/installing.md](installing.md). Gibt es noch kein Release, bauen Sie aus dem Quellcode: Rust stable (mindestens 1.94, das die gesperrten Abhängigkeiten benötigen) und, für die Desktop-App, Node.js 20.19+ oder 22 LTS sowie die [Tauri-2-Voraussetzungen](https://v2.tauri.app/start/prerequisites/). Einzelheiten: [docs/getting-started.md](getting-started.md) und [docs/building.md](../../building.md) (englisch).

### Desktop-App

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # oder: cargo tauri build
```

Legen Sie unter **Proxies -> New proxy** einen Proxy an, starten Sie die Engine (**Overview**), starten Sie den Proxy und kopieren Sie dessen Endpunkt; oder drücken Sie auf **Home** **Connect** mit gewähltem *Proxy pool*. Mit dem Entwicklungs-Backend (`npm run dev` in `apps/desktop/ui`) zeigt die Oberfläche nur Beispieldaten, und der Whole-system mode wird simuliert (gekennzeichnet als „Dev backend“).

### Whole-system mode (experimentell)

Installieren Sie den privilegierten Helper einmalig (die App bietet es beim ersten Connect an; Schritte auf der Kommandozeile stehen in [docs/system-mode-install.md](../../system-mode-install.md), englisch), dann drücken Sie auf **Home** **Connect** mit gewähltem *Whole system*, oder:

```sh
cirquora system connect            # 12 Lanes (die gespeicherte Anzahl), IP exposure protection AN
cirquora system status
cirquora system disconnect         # oder, falls etwas hängt:
cirquora system restore            # entfernt jede Regel, Route, jedes TUN-Gerät und jede DNS-Überschreibung; funktioniert ohne den Daemon
```

Lesen Sie zuerst [system-mode.md](system-mode.md). Das Linux-Backend wurde in einem Docker-Leak-Labor und in einer echten Debian-12-VM (arm64) mit systemd und echtem Tor verifiziert ([linux-verification.md](../../linux-verification.md), englisch); **verlassen Sie sich noch nicht auf macOS oder Windows** (nie auf einem echten System ausgeführt). Ein verpacktes Release gibt es noch nicht; das mit `scripts/build.sh` gebaute Desktop-Bundle enthält die Helper-Binärdateien, und die Schaltfläche **Install background service** installiert sie ([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources), englisch).

### Build-Skript

`scripts/build.sh` (macOS, Linux) und `scripts\build.bat` (Windows) bauen die Oberfläche, die Desktop-App, den Daemon und die CLI für eine oder mehrere Plattformen und schreiben Artefakte sowie `SHA256SUMS` nach `dist/<version>/<os>-<arch>/`:

```sh
scripts/build.sh                      # auf einem Terminal: interaktives Menü; sonst die Host-Plattform
scripts/build.sh --list               # welche Plattformen dieser Host nativ oder per Cross-Kompilierung baut
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, Tests, UI-Lint/Typprüfung/Tests
```

Desktop-Installer lassen sich nur nativ auf ihrem eigenen Betriebssystem bauen; für andere Plattformen entstehen die Kommandozeilen-Binärdateien per Cross-Kompilierung (macOS: Für Linux und Windows müssen zigbuild / xwin installiert sein). Cross-Builds der CLI und des Daemons für die fünf übrigen Ziele wurden unter macOS erzeugt, und die beiden Linux-Builds wurden in Containern ausgeführt; die für Windows und macOS x86_64 wurden nie ausgeführt. Nur der Build für macOS arm64 wurde von Anfang bis Ende ausgeführt; siehe [docs/building.md](../../building.md) und [docs/cross-compilation.md](../../cross-compilation.md) (englisch). Für das Desktop-Bundle stellt das Skript die Helper-Binärdateien (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`) mit `scripts/system/stage-helper-bins.sh` bereit (siehe [docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Daemon und CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # läuft im Vordergrund; für einen Dienst systemd oder Docker verwenden
target/release/cirquora status
```

### Docker (Headless-Daemon)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

Geprüft am 2026-12-03 (arm64, OrbStack): Das Image wird gebaut, der Daemon startet und die Arti-Engine beginnt mit dem Bootstrap; ohne `--tmpfs /tmp` kann ein `--read-only`-Container seinen Socket nicht binden. Endpunktverkehr durch einen Container wurde nicht getestet, ebenso wenig linux/amd64. Die Endpunkte lauschen auf Loopback **innerhalb** des Containers. Für den Zugriff vom Host ist das ausdrückliche Opt-in für externen Zugriff mit Authentifizierung nötig (siehe [getting-started.md](getting-started.md#docker) und [design-notes.md](../../design-notes.md#security-boundaries), englisch).

## CLI im Einsatz

Ein Pool aus drei Endpunkten im **echten Tor-Netzwerk** (Arti-Backend, macOS Apple Silicon, ein Lauf am 2026-12-03, Release-Build, frisches temporäres Datenverzeichnis; für den Mitschnitt wurden die Ports 45801-45803 verwendet). Die Ausgabe ist wörtlich, außer dass die gezeigte Ausgabe von `list` die etwa 25 Sekunden nach `start` aufgenommene ist:

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

Beachten Sie die erste `curl`-Zeile: Die Exit-IP (`171.25.193.132`) weicht für denselben Endpunkt von der der Probe (`192.42.116.19`) ab, wie oben beschrieben; der HTTP-CONNECT-Endpunkt (`pool-3`) stimmte mit seiner Probe überein. Unmittelbar nach `start` zeigt `list` die Endpunkte als `ready` noch ohne Exit; sie werden nach der ersten Exit-Probe `healthy`. Die Latenzspalte ist die Round-Trip-Zeit der Exit-Probe durch Tor, kein Geschwindigkeitstest.

Whole-system mode, ein Lauf am 2026-12-04 mit der **echten Arti-Engine im öffentlichen Tor-Netzwerk**, aber der Helper war der **Mock**-Helper (keine Änderung an Firewall, Routen oder DNS auf diesem Rechner), und das TUN-Gerät lag im Arbeitsspeicher ([docs/system-mode.md](system-mode.md#status-was-verifiziert-ist-und-was-nicht)). Er zeigt Lanes und Exits, keine geschützte Maschine:

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

Die oben verwendete Pool-Datei (`pool.json`) ist ein Profil (die Ports sind einfach freie); die vollständige CLI steht in [cli.md](cli.md):

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti vs. C Tor

Beide Backends stehen hinter demselben `TorEngine`-Vertrag und werden vom selben Manager verwendet. Wählen Sie eines unter **Settings -> Tor Engine** oder mit `cirquora config set engine arti|c_tor`.

| | **Arti** (Standard) | **C Tor** |
|---|---|---|
| Implementierung | Rust-Bibliothek, im selben Prozess | Die offizielle `tor`-Binärdatei, gestartet und über ihren Control-Port gesteuert (ein Prozess für die ganze Engine) |
| Installation | Nichts zusätzlich (zum Bauen ist Rust 1.94+ nötig) | `tor` >= 0.4.7 muss installiert sein (PATH oder `CIRQUORA_TOR_BIN`); nur mit 0.4.9.17 live verifiziert |
| Exit-Länder pro Endpunkt | Ein Land pro Stream; mehrere erlaubte Länder werden durch Auswahl eines einzelnen emuliert; Ausschlusslisten werden emuliert | Native Erlaubnis- und Ausschlusslisten; strikter Modus gegen das reale Exit-Land geprüft, Verstöße werden geschlossen |
| Neue Identität pro Endpunkt | Neues Isolations-Token | Neue SOCKS-Identität und ein vom Controller aufgebauter Circuit |
| Startaufwand bei vielen Endpunkten | Geringer | Der Circuit-Aufbau für jede neue Identität wird pro Engine serialisiert |
| Bridges, Pluggable Transports, Onion-Dienste | In diesem Build nicht aktiviert | In Tor möglich, in Cirquora **nicht angebunden** |
| Reife | Arti ist 0.x und seine API ändert sich monatlich | Ausgereiftes Tor, die Control-Integration ist hier aber neu |
| Verifiziert | Live-Läufe unter macOS (Pool aus 20, strikt DE, Rotation) | Ein Live-Lauf unter macOS (52 Exit-Länder, strikt DE, Rotation) plus Offline-Tests |

Details und Grenzen: [docs/arti-backend-notes.md](../../arti-backend-notes.md) und [docs/ctor-backend-notes.md](../../ctor-backend-notes.md) (beide englisch).

## Gemessene Werte

Gemessen wurde Folgendes, jeweils mit der angegebenen Methode:

- **Cirquoras eigener Overhead** (Mock-Backend, lokaler Echo-Server, Apple M3 Max, 5 Läufe pro Größe): 1000 Endpunkte starten in etwa 27 ms, belegen im Leerlauf etwa 48 MiB RSS und 1015 Dateideskriptoren, ohne Deskriptor- oder Task-Leck nach dem Herunterfahren. Diese Zahlen sagen **nichts** über die Tor-Geschwindigkeit aus. Methode, Tabelle und Einschränkungen: [docs/performance.md](../../performance.md) (englisch).
- **Live-Tor, Arti, Pool aus 20** (ein Lauf, macOS): 20 von 20 Endpunkten hatten nach 73 s verschiedene Exit-IPs (19 nach 14 s); „New IP“ auf einem Endpunkt dauerte 1,9 s; die automatische Rotation bei 30 s änderte die IP in jedem von 3 Zyklen; 10 Endpunkte mit strikt `DE` konvergierten nach 65 s auf 10 eindeutige IPs. 10 Endpunkte hielten 240 s Keep-Alive-Verkehr mit 0 Resets durch. Quelle und Einschränkungen: [docs/arti-backend-notes.md](../../arti-backend-notes.md) (englisch).
- **Kapazitätsrampe und Mini-Soak, live mit Arti** (eine Maschine, 12 bis 15 Minuten, **kein** 24-h-Ergebnis): 10 und 25 Endpunkte waren alle gesund mit verschiedenen Exits in 12 bis 18 s; bei 50 Endpunkten schlug einer mit einem Exit-Timeout fehl, und der Pool brauchte etwa 10 Minuten, um 49 von 50 verschiedenen Exits zu erreichen; etwa 96 bis 100 % der leichten Anfragen gelangen. Ein 24-Stunden-Lauf wurde nicht durchgeführt. Befunde und Einschränkungen: [docs/soak-results.md](../../soak-results.md) (englisch).
- **Erwartete doppelte Exits** ohne Erzwingung (Modell aus einem echten Consensus): etwa 52 % Wahrscheinlichkeit für mindestens ein Duplikat in einem Pool aus 25, 94 % bei 50. Tabelle, Obergrenzen pro Land und Live-Prüfungen: [docs/uniqueness.md](../../uniqueness.md) (englisch).
- Zahlen aus einem Lauf im öffentlichen Netz schwanken mit dem Consensus. Sie sind keine Garantien.

## Sicherheitsmodell

- **Standardmäßig nur lokal.** Listener binden an `127.0.0.1`. Ein Bind außerhalb von Loopback erfordert ein ausdrückliches Opt-in pro Endpunkt **und** Benutzername und Passwort.
- **Geschlossen fehlschlagen (fail closed).** Ist Tor nicht bereit oder lässt sich eine strikte Länderrichtlinie nicht erfüllen, schlagen Verbindungen fehl; es gibt keinen Rückfall auf eine direkte Verbindung. Hostnamen werden am Exit-Relay aufgelöst, nie lokal.
- **Whole-system mode** ergänzt einen privilegierten Helper (`cirquora-netd`), der der einzige Prozess ist, der Firewall, Routen, TUN und DNS ändern darf; er wird über einen lokalen Socket nur für den Eigentümer erreicht, validiert jeden Plan und weist Anfragen zurück, die die Reihenfolge „erst blockieren, dann tunneln“ verletzen würden. Der Kill Switch liegt im Kernel und übersteht Abstürze der App, des Daemons und des Helpers. Ehrliche Grenzen und ein Leak-Katalog: [system-mode-threat-model.md](../../system-mode-threat-model.md) (englisch).
- **Lokale Steuerung** erfolgt über einen Unix-Socket mit Berechtigungen nur für den Eigentümer (unter Windows eine Named Pipe mit eingeschränkter ACL, kompiliert, aber nie unter Windows ausgeführt). Die optionale HTTP-API liegt hinter dem Cargo-Feature `http-api` (nicht in Standard-Builds), ist zur Laufzeit standardmäßig aus, nur auf Loopback erreichbar und per Bearer-Token geschützt; siehe [docs/api.md](../../api.md) (englisch).
- **Geheimnisse** (Listener-Passwörter) liegen im Schlüsselbund des Betriebssystems oder auf Headless-Hosts in Umgebungsvariablen `CIRQUORA_SECRET_<REF>`; Exporte, Logs und Diagnosen enthalten keine. **Keine Telemetrie.** Die einzigen Anfragen, die Cirquora von sich aus stellt, sind der Download der GeoIP-Datenbank (standardmäßig über Tor) und in der Desktop-App die Update-Prüfung, die inaktiv ist (es wird keine Anfrage gestellt), bis ein Signaturschlüssel konfiguriert ist ([docs/updater.md](../../updater.md), englisch). Die Desktop-Oberfläche läuft unter einer strikten Content Security Policy ([docs/csp.md](../../csp.md), englisch). Statistiken bleiben auf Ihrem Computer und zeichnen nie Ziele oder Clients auf ([statistics.md](statistics.md)).
- CI-Workflows führen `cargo deny`, `cargo audit` und `npm audit` aus (nächtlich), aber **keiner der Workflows ist bisher auf GitHub gelaufen** ([docs/ci.md](../../ci.md), englisch).Schwachstellen melden Sie gemäß [SECURITY.md](../../../SECURITY.md).

**Was Cirquora nicht leistet:**

- Im **Proxy-pool-Modus** ist es kein VPN: Nur Software, die Sie auf einen Endpunkt richten, wird über Tor geleitet, alles andere nutzt Ihre normale Verbindung, und es gibt keinen Kill Switch. Der **Whole-system mode** ändert das, ist aber experimentell, nur in einem Linux-Container-Labor und einer Debian-12-VM verifiziert und **nicht der Tor Browser**: UDP (QUIC, VoIP) funktioniert nicht, IPv6 ist blockiert, Anwendungen behalten ihre Fingerabdrücke, und Konten identifizieren Sie unabhängig von der IP. Siehe seine [Grenzen](system-mode.md#grenzen-was-nicht-geschützt-wird).
- Es ist nicht der Tor Browser und bietet keinen Schutz vor Browser-Fingerprinting.
- Es garantiert keine eindeutigen oder stabilen Exit-IPs.
- Es schützt unverschlüsselten Datenverkehr nicht vor dem Exit-Relay, das ihn trägt, und verbirgt gegenüber Ihrem Internetanbieter nicht, dass Sie Tor nutzen (keine Bridges oder Pluggable Transports in Cirquora). Es authentifiziert die Exit-IP-Probe nicht (siehe oben).
- Im Proxy-pool-Modus hindert es Anwendungen, die ihre Proxy-Einstellung ignorieren, nicht am Durchsickern von Verkehr (Leak); der Whole-system mode mit eingeschaltetem Schutz ist darauf die Antwort, im Rahmen der obigen Grenzen.

Das vollständige Modell lesen Sie in [security.md](security.md).

## Verantwortungsvolle Nutzung

Tor ist eine gemeinsame öffentliche Ressource, die von Freiwilligen betrieben wird. Nutzen Sie Cirquora im Einklang mit den [Richtlinien des Tor Project](https://community.torproject.org/): Missbrauchen Sie keine Dienste Dritter, überlasten Sie keine Websites, sammeln oder scannen Sie keine IP-Adressen und beachten Sie die Nutzungsbedingungen der Dienste, mit denen Sie sich verbinden. Ein Pool aus vielen Circuits vervielfacht Ihre Last auf dem Netzwerk; halten Sie ihn so klein, wie Ihre Aufgabe es erfordert. Cirquora ist kein Werkzeug, um Beschränkungen zu umgehen, die ein Dienst Ihnen auferlegt hat, und Sie sind für Ihr Handeln selbst verantwortlich.

## Status und Verifizierung

„Verifiziert“ bedeutet: Es wurde hier ausgeführt, und die in der Zeile verlinkte Seite sagt, wie. Alles andere ist Code, der kompiliert und durch Tests abgedeckt ist, oder nur durch Überlegung gestützt. Nichts wurde veröffentlicht, signiert oder in der CI ausgeführt.

**Nach Plattform**

| Plattform | Proxy pool, Daemon, CLI | Desktop-App | Whole-system mode |
|---|---|---|---|
| macOS (Apple Silicon) | **Verifiziert** (Live-Tor, beide Engines) | DMG gebaut, gestartet, sauberes Beenden; ad hoc signiert ([macos-verification.md](../../macos-verification.md), englisch) | Backend kompiliert, nur Dry-Run- und Unit-Tests; Helper nie auf einem echten System installiert oder ausgeführt. **Unverifiziert** ([system-mode-macos.md](../../system-mode-macos.md), englisch) |
| Linux arm64 / x86_64 | Daemon und CLI in Debian-12-Containern mit Live-Arti ausgeführt (x86_64 unter Emulation); systemd-Unit mit `systemd-analyze` verifiziert, nie auf einem echten Host ausgeführt ([linux-verification.md](../../linux-verification.md), englisch) | deb, rpm, AppImage gebaut; die Binärdatei startete unter Xvfb; **keine echte Desktop-Sitzung** | **Labor und eine echte VM**: nftables-Kill-Switch, TUN, Routen und DNS in Docker-Containern mit einem Paketmitschnitt-Orakel verifiziert (siehe [system-mode-linux.md](../../system-mode-linux.md), englisch), und die vollständige installierte Kette (Helper, Gateway, Engine, 12 Lanes, echtes Tor, Kills, Neustart, Deinstallation) auf einer Debian-12-arm64-VM etwa eine Stunde lang; kein Dauertest, kein Suspend/Resume, kein NetworkManager, keine physische NIC |
| Windows | Nur cross-kompiliert und gelintet, **nie ausgeführt** ([windows-build-notes.md](../../windows-build-notes.md), englisch) | Hier nie gebaut | WFP- und Wintun-Backend kompiliert, nur Fixture- und Dry-Run-Tests. **Unverifiziert** ([system-mode-windows.md](../../system-mode-windows.md), englisch) |

**Nach Funktion**

| Funktion | Status |
|---|---|
| Kern, Engine-Abstraktion, Proxy-Listener, Health, Metriken, Speicherung | Implementiert und getestet |
| Arti-Backend | Live unter macOS und in Linux-Containern verifiziert |
| C-Tor-Backend | Live unter macOS mit Tor 0.4.9.17 verifiziert, ein Lauf. Bei eingeschaltetem Schutz des Whole-system mode wird es **verweigert**, weil seine Relay-Liste unvollständig ist ([relay-allowlist.md](../../relay-allowlist.md), englisch); Arti liefert eine exakte Liste |
| Pool mit eindeutigen Exits, New IP, automatische Rotation, Pool-Export | Implementiert; Mock-Tests plus Live-Läufe mit Arti |
| Kapazität und Soak, echtes Tor | 10, 25 und 50 Endpunkte, ein Mini-Soak von 12 bis 15 Minuten; **kein 24-h-Lauf** ([soak-results.md](../../soak-results.md), englisch) |
| Daemon, IPC, CLI, Schlüsselbund, `daemon stop` | Implementiert; unter macOS und in Linux-Containern getestet |
| Lokale GeoIP-Datenbank | Implementiert; Download über Tor, Country + ASN am 2026-12-03 live verifiziert |
| Statistics (`cirquora stats`, Bildschirm Statistics) | Implementiert; Daemon- und UI-Tests; die Oberfläche wurde nur gegen ihr Entwicklungs-Backend gesehen ([statistics.md](statistics.md)) |
| Whole-system mode: Orchestrierung, Lanes, DNS, TCP-Stack | Implementiert; getestet mit dem Mock-Helper, einem TUN im Arbeitsspeicher und einer Mock-Engine; ein Live-Lauf mit Arti und dem Mock-Helper (8 von 8 Lanes, ein HTTP 200 durch den Stack) |
| Privilegierter Helper `cirquora-netd`, `cirquora-restore` | Linux: Leak-Labor und eine echte VM. macOS, Windows: **nie ausgeführt** auf einem echten System. Die Verpackung des Helpers für ein Release ist nicht erledigt |
| Desktop-Oberfläche und Tauri-Shell | Neun Bildschirme (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings); strikte CSP ([csp.md](../../csp.md), englisch); Barrierefreiheitsprüfungen an der Chrome ([accessibility.md](../../accessibility.md), englisch); Abläufe durch Komponententests abgedeckt, nicht unter jedem Betriebssystem in einem echten Fenster durchgespielt |
| Updater | Code und Tests existieren; **inaktiv**, bis Signaturschlüssel und ein erstes Release vorliegen ([updater.md](../../updater.md), englisch) |
| Build-Skript (`scripts/build.sh`) | macOS arm64 von Anfang bis Ende; Cross-Builds von CLI und Daemon für fünf weitere Ziele unter macOS erzeugt; `build.bat` nie unter Windows ausgeführt |
| Optionale HTTP-API (Cargo-Feature `http-api`) | Teilweise (Status, Proxys, Gruppen, GeoIP, Statistiken, Status des Whole-system mode); siehe [docs/api.md](../../api.md) (englisch) |
| Docker-Image | Auf arm64 und amd64 gebaut und gestartet; `--read-only` erfordert `--tmpfs /tmp`; echter Tor-Verkehr durch das Image nicht getestet |
| Übersetzungen (8 Sprachen) | Können Fehler enthalten; maßgeblich ist die englische Fassung; Korrekturen willkommen |
| Releases, signierte Installer, CI auf einem gehosteten Runner | Noch keine |

Roadmap: [docs/roadmap.md](../../roadmap.md).

## Dokumentation

Vollständiger Index: [Dokumentationsindex](index.md).

| Dokument | Inhalt |
|---|---|
| [Installation Schritt für Schritt](INSTALL.md) | Herunterladen oder bauen, je Betriebssystem, für Einsteiger |
| [Erste Schritte](getting-started.md) | Installation, erster Pool, erste Anfrage |
| [Benutzerhandbuch](user-guide.md) | Jeder Bildschirm (Home, Lanes, Statistics, ...), eindeutige IP und Rotation, Geo-Profile, Whole-system mode, Wiederherstellung |
| [Whole-system mode](system-mode.md) | Handbuch, Schutz erklärt, Grenzen, Wiederherstellung; [Installation des Helpers](../../system-mode-install.md), [Bedrohungsmodell](../../system-mode-threat-model.md), [Architektur](../../system-mode-architecture.md) (die drei letzten englisch) |
| [Statistics](statistics.md) | Was aufgezeichnet wird, was nie, wie Verkehr zugeordnet wird |
| [Den Pool mit anderer Software nutzen](using-with-other-software.md) | curl, Browser, Python, Node, proxychains, Docker-Apps |
| [CLI-Referenz](cli.md) | Befehle (einschließlich `system` und `stats`), Flags, Exit-Codes |
| [HTTP-API](../../api.md) und [OpenAPI](../../openapi.yaml) (englisch) | Optionale lokale API |
| [Konfigurationsreferenz](configuration.md) | Jede Einstellung (einschließlich `system.*` und `stats.*`), jedes Endpunkt- und Gruppenfeld, Umgebungsvariablen |
| [Fehlerbehebung](troubleshooting.md) und [FAQ](faq.md) | Port belegt, Bootstrap, EMFILE, Schlüsselbund, Tray, Helper fehlt, blockiertes Netzwerk, Wiederherstellung |
| [Architektur](architecture.md) | Komponenten, Terminologie, Health-Zustandsautomat |
| [Sicherheitsmodell](security.md) | Grenzen, Härtungs-Checkliste |
| [Entwicklungsleitfaden](../../development.md) (englisch) | Build, Tests, Benchmarks, Live-Test-Skripte; [building.md](../../building.md) |
| [Release-Prozess](../../release-process.md) (englisch), [Installation](installing.md) | Tagging, CI, Verifizierungsmatrix |
| Belege: [Soak](../../soak-results.md), [Eindeutigkeit](../../uniqueness.md), [Performance](../../performance.md), [Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md), [Linux](../../linux-verification.md), [macOS](../../macos-verification.md) (englisch) | Gemessene Fakten und Grenzen |
| [Design-Notizen](../../design-notes.md) (englisch) | Was wir gewählt haben und warum |
| [CONTRIBUTING](../../../CONTRIBUTING.md), [SECURITY](../../../SECURITY.md), [CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md), [CHANGELOG](../../../CHANGELOG.md) | Projektrichtlinien |

## Lizenz

[MIT](../../../LICENSE). Bibliotheken Dritter, einschließlich Arti, behalten ihre eigenen Lizenzen. GeoLite-Daten werden von MaxMind erstellt und zur Laufzeit zu den Bedingungen von MaxMind heruntergeladen (siehe [design-notes.md](../../design-notes.md#geoip-database), englisch).

## Autor

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · E-Mail: darkzeit00@gmail.com

Drittanbieter-Hinweise: GeoLite-Daten von MaxMind, Länderflaggen aus flag-icons (MIT). Siehe [THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md).
