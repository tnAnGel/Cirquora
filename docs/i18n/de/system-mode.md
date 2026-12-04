> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Whole-system mode (Benutzerhandbuch)

Der Whole-system mode (Ganzsystemmodus, „whole-system mode“) leitet **den gesamten TCP-Verkehr dieses Computers** über Tor, beantwortet DNS über Tor und blockiert bei eingeschalteter
**IP-Exposure-Protection** (IP-Expositionsschutz, „IP exposure protection“) das Netzwerk, statt jemals auf eine direkte Verbindung zurückzufallen.
Er steht neben dem älteren Modus **Proxy pool** (lokale Proxy-Endpunkte, für die sich Anwendungen selbst entscheiden).

Entwurf: [system-mode-architecture.md](../../system-mode-architecture.md) (englisch).
Was weiterhin durchsickern kann: [system-mode-threat-model.md](../../system-mode-threat-model.md) (englisch). Installation des Helpers (helper):
[system-mode-install.md](../../system-mode-install.md) (englisch).

## Inhalt

- [Status: was verifiziert ist und was nicht](#status-was-verifiziert-ist-und-was-nicht)
- [Wie es funktioniert](#wie-es-funktioniert)
- [Aktivieren](#aktivieren)
- [IP-Exposure-Protection erklärt](#ip-exposure-protection-erklärt)
- [Lanes](#lanes)
- [Einstellungen](#einstellungen)
- [Kommandozeile und API](#kommandozeile-und-api)
- [Grenzen: was nicht geschützt wird](#grenzen-was-nicht-geschützt-wird)
- [Fehlerbehebung](#fehlerbehebung)
- [Wiederherstellung: das Netzwerk zurückbekommen](#wiederherstellung-das-netzwerk-zurückbekommen)

## Status: was verifiziert ist und was nicht

| Teil | Durch Ausführung verifiziert | Nicht verifiziert |
|---|---|---|
| Daemon, IPC, CLI-Integration (connect, lanes, Statistiken mit `lane:N`-Quellen, Blockiert/Wiederherstellung, restore, Prüfung der Einstellungen, `helper_missing`, Herunterfahren, auto-connect) | Ja: Daemon-Tests mit dem **Mock**-Helper-Backend, einem TUN im Arbeitsspeicher und einer Mock-Tor-Engine (keine echte Netzwerkänderung) | - |
| Live-Tor (Arti) über den Orchestrator mit dem Mock-Helper und einem TUN im Arbeitsspeicher | Ja, ein vorsichtiger Lauf (siehe die Entwicklungsnotizen) | Ein Langzeittest (soak) |
| Linux-Firewall/Routing/DNS (nftables, Policy-Routing) | Ja, in einem Container-Labor (siehe [system-mode-linux.md](../../system-mode-linux.md), englisch) | Paketmitschnitt-Nachweis für jeden Leak-Pfad; Races beim Booten/Aktualisieren |
| Backends für macOS (pf, utun, `networksetup`) und Windows (WFP, Wintun) | Nur kompiliert, Dry-Run- und Unit-Tests | **Nie gegen ein echtes System ausgeführt**. Verlassen Sie sich noch nicht darauf |
| Übergabe des TUN-Geräts vom Helper an den Daemon | Ja (unix): Daemon-Tests nutzen den echten `NetdClient` über einen echten Unix-Socket gegen den Helper-Server mit dem Mock-Backend: der Deskriptor trifft als `SCM_RIGHTS` ein, wird übernommen und erneut geholt, nachdem der Helper das TUN neu erzeugt hat | Ein Daemon mit dem echten privilegierten Helper auf einem echten Rechner (nie ausgeführt); der Windows-Datenpipe-Provider (`HelperPipeProvider`) kompiliert, wurde aber nie ausgeführt |

Ein Live-Lauf (RUN, 2026-12-04): die echte Arti-Engine im öffentlichen Tor-Netzwerk, der **Mock**-Helper von netd (keine Änderung an Firewall, Routen oder DNS
auf dem Rechner), ein TUN im Arbeitsspeicher, die `cirquora`-CLI gegen den Daemon im selben Prozess
(`cargo run -p cirquora-daemon --example live_system_cli`). Alle acht Lanes waren etwa 16 s nach dem Connect-Befehl aktiv, der
Zustand ging von `degraded (2/8)` auf `connected`, eine über TUN -> Stack -> Lane -> Tor abgerufene HTTP-Anfrage antwortete `HTTP/1.1 200 OK`,
und der Mock-Helper war nach `disconnect` sauber. Ausgabe der CLI am Ende des Laufs (die Exit-IPs sind echte Tor-Exits):

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

„Unterstützt“ heißt: Ein Testbericht belegt es. Zum Zeitpunkt der Erstellung ist keine Plattform für den täglichen Gebrauch nachgewiesen. Behandeln Sie den
Whole-system mode als **experimentell**.

## Wie es funktioniert

```
 Anwendungen ──TCP──▶ TUN-Gerät ──▶ Userspace-TCP-Stack ──▶ Lane (eine von 8-22 Tor-Identitäten) ──▶ Tor ──▶ Exit
      │                                   │
      └──DNS (Port 53)─────────────────▶ von Cirquora über Tor beantwortet (der Exit löst Namen auf)
```

* Der **Daemon** läuft ohne Administratorrechte. Jede Netzwerkänderung (Firewall-Regeln, TUN, Routen, Resolver)
  nimmt der kleine privilegierte **Helper** (helper) `cirquora-netd` vor, der einzige Prozess, der das kann. Der Daemon erreicht ihn über
  einen lokalen Socket (Standard `/run/cirquora-netd/netd.sock` unter Linux, `/var/run/cirquora-netd/netd.sock` unter macOS,
  `\\.\pipe\cirquora-netd` unter Windows; mit der Umgebungsvariable `CIRQUORA_NETD_SOCKET` überschreibbar).
* **Die Reihenfolge ist eine Invariante**: Zuerst werden die Blockierregeln installiert, dann TUN und Routen, und erst danach
  fließt Verkehr über Tor. Das Trennen läuft in umgekehrter Reihenfolge. Es gibt keinen Zeitpunkt dazwischen, zu dem direkter Verkehr
  erlaubt wäre.
* UDP kann von Tor nicht transportiert werden und wird blockiert (der Zähler „Blocked UDP“ im Status zeigt, wie viel). IPv6 ist
  standardmäßig blockiert.
* Der Exit sieht Namen, keine IP-Adressen: Hat eine Anwendung einen Namen über Cirquora aufgelöst, wird die Verbindung
  am Exit zum **Namen** aufgebaut.

## Aktivieren

1. **Installieren Sie den Helper einmalig** (erfordert Administratorrechte; die App erklärt das beim ersten Connect). Siehe
   [system-mode-install.md](../../system-mode-install.md) (englisch). Ohne ihn schlägt jeder System-Befehl mit dem Fehler
   `helper_missing` fehl und **nichts wird verändert**.
2. Starten Sie den Daemon (`cirquora-daemon` oder die Desktop-App, die ihn einbettet).
3. Verbinden:

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect` kehrt zurück, wenn die Regeln und das TUN installiert **und gemessen** sind, und wartet dann auf die Lanes. Der Home-
   Bildschirm der Desktop-App tut dasselbe mit seiner einen großen Schaltfläche.
4. Optional: `auto_connect` (Einstellung `system.auto_connect`) stellt den Whole-system mode beim Start des Daemons wieder her, wenn
   zuletzt der Whole-system mode verbunden war.

Der gespeicherte Modus (`system.mode`) ist der zuletzt verbundene Modus (die Desktop-Schaltfläche und `auto_connect` verwenden ihn wieder; der IPC-Befehl `system_connect` ohne Modus ebenfalls); `cirquora system connect --mode proxy-pool` startet stattdessen die
Engine und alle konfigurierten Proxy-Endpunkte (kein Helper nötig).

## IP-Exposure-Protection erklärt

Der Schutz ist ein **Kill Switch** in der Firewall des Betriebssystems. Solange der Whole-system mode aktiv ist und der
Schutz **eingeschaltet** ist (Standard):

* darf direkt nur Folgendes die Maschine verlassen: Loopback, das TUN-Gerät, das lokale Netz (wenn
  `lan_exempt`) und Cirquoras eigene Verbindungen zu Tor-Relays;
* blockiert der Helper, wenn Tor nicht nutzbar ist (Start, Absturz, alle Lanes tot), **auch den Tunnel**. Ihre Anwendungen
  haben dann schlicht kein Netzwerk („Blocked“). Das ist der Schutz bei der Arbeit, kein Fehler. Ihre echte IP-Adresse wird
  niemandem gezeigt;
* wird der Zustand aus den echten Regeln **gemessen**, nie angenommen. Lassen sich die Regeln nicht installieren oder verifizieren, schlägt das Verbinden
  fehl und meldet keinen Erfolg;
* liegen die Regeln im Kernel des Betriebssystems. Sie **überstehen einen Absturz der App, des Daemons oder des Helpers** und (gewollt)
  ein normales Herunterfahren des Daemons im verbundenen Zustand: Die Maschine bleibt blockiert, bis Sie erneut verbinden, trennen oder
  `cirquora system restore` ausführen. Der Daemon protokolliert dies beim Beenden, und der Status zeigt den Schutz als `blocking`.

Bei **ausgeschaltetem** Schutz: Tor-Ausfälle blockieren nichts; Sie sehen eine Warnung, und nach einer Karenzzeit wird der Tunnel
abgebaut, sodass direkter Verkehr funktioniert. **Ihre echte IP-Adresse ist dann immer exponiert, wenn Tor ausfällt.** Das Ausschalten
erfordert stets eine ausdrückliche Bestätigung (`--yes` in der CLI, ein Dialog in der App) und wird verweigert, solange das Netzwerk
blockiert ist, weil Tor nicht gesund ist (stellen Sie stattdessen das Netzwerk wieder her).

Änderungen im verbundenen Zustand werden ohne Lücke angewendet: Beim Einschalten des Schutzes werden zuerst die Regeln scharfgestellt; beim Ausschalten werden
sie entfernt, während der Tunnel weiter Verkehr trägt.

## Lanes

Eine **Lane** (lane) ist eine dauerhafte Tor-Identität dieses Modus: mit eigenen Circuits und, soweit Tor es zulässt, eigener Exit-IP. Sie wählen
**8 bis 22** Lanes (Standard 12); Werte außerhalb des Bereichs werden überall abgelehnt (Einstellungen, IPC, CLI, UI). Neue TCP-
Verbindungen werden auf die lebenden Lanes verteilt (`sticky`: dasselbe Ziel behält dieselbe Lane; oder `round_robin`). Eine tote
Lane wird mit exponentieller Pause durch eine neue Identität ersetzt. Lanes werden durch aktive Probes überwacht; jedes angezeigte Feld
(Exit-IP, Land, Latenz) ist gemessen.

Zustand: **Connected** = alle Lanes aktiv, **Degraded** = einige aktiv, **Blocked** = keine aktiv (der Schutz blockiert).
`cirquora system refresh [lane...]` („New IP“) gibt ausgewählten oder allen Lanes eine neue Identität; zwei Lanes können trotzdem
dieselbe Exit-IP erhalten, was mit `DUP` markiert wird (Tor entscheidet über Exits; Eindeutigkeit gilt nach bestem Bemühen).

## Einstellungen

`cirquora config get system` / `cirquora config set system.<field> <value>` (oder der Bildschirm Settings). Importierte Profile
ändern sie nie.

| Feld | Standard | Bedeutung |
|---|---|---|
| `mode` | `proxy_pool` | Zuletzt gewählter Modus |
| `ip_protection` | `true` | Der Kill Switch |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` oder `round_robin` |
| `lane_rotation_secs` | keiner | Die Identität jeder Lane in diesem Abstand ersetzen (mindestens 60) |
| `lan_exempt` | `true` | Private Bereiche umgehen Tor und die Blockade |
| `ipv6` | `block` | `block` oder `route` |
| `udp` | `block` | Nur `block` |
| `exit_countries` | leer | Erlaubnisliste von Exit-Ländern für jede Lane |
| `auto_connect` | `false` | Beim Start des Daemons verbinden |

**Live** im verbundenen Zustand angewendet: `lanes`, `dispatch`, `lane_rotation_secs` (ein neuer Pool wird gestartet und eingewechselt, sobald er
bedient; keine Lücke). Beim **nächsten Connect** angewendet: `ipv6`, `udp`, `lan_exempt`, `exit_countries`. `ip_protection` ändert sich
über `system protection on|off` (Einstellungsänderungen, die ihn im verbundenen Zustand ausschalten würden, werden abgelehnt).

### Sonstige Netzwerknutzung des Daemons

Alles andere, was der Daemon im Netzwerk tut, läuft in diesem Modus ebenfalls über Tor. Die einzige Ausnahme ist die Aktualisierung der GeoIP-Datenbank,
wenn Sie `geoip_update_via` selbst auf `direct` setzen: Sie würde **direkt** verbinden (der Helper erlaubt den eigenen
Verkehr des Daemons) und Ihre echte IP dem GeoIP-Host zeigen. Bei **eingeschaltetem** Schutz **verweigert** der Daemon das daher: `connect` schlägt mit
`direct_egress_feature` fehl (nichts wird installiert), eine Änderung der Einstellung im verbundenen Zustand zeigt denselben Fehler im Status, und der
eigene Verbindungsaufbau des Updaters wird verweigert. Bei **ausgeschaltetem** Schutz warnt er nur im Aktivitätsprotokoll bei jedem Connect und jeder solchen
Aktualisierung. Belassen Sie es beim Standard `tor`.

### Tor-Engines mit unvollständiger Relay-Liste (C Tor)

Der Kill Switch erlaubt Tors eigene Verbindungen anhand der Prozessidentität und einer Liste von Relay-Adressen, die die Engine ankündigt
([relay-allowlist.md](../../relay-allowlist.md), englisch). Die Arti-Engine kündigt jede Adresse vor dem Verbindungsaufbau an (exakte Liste). Die C-Tor-Engine
kann das nicht: Ihre Liste gilt nach bestem Bemühen. Bei eingeschaltetem Schutz wird ein Connect mit einer solchen Engine **verweigert** (`relay_list_incomplete`).
`cirquora system connect --accept-incomplete-relay-list` (oder `accept_incomplete_relay_list` im IPC-Befehl
`system_connect`) akzeptiert das für genau diesen einen Connect: **Das schwächt den Kill Switch** (Tors Verbindungen zu Relays, die in
der Liste fehlen, werden von der Firewall blockiert, die Verfügbarkeit leidet also; wo die Plattform die Engine nicht anhand der Identität zuordnen kann, gilt die Erlaubnis
nur nach Ziel). Sie wird nie gespeichert und als Warnung protokolliert; `auto_connect` nutzt sie nie.

## Kommandozeile und API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

Vollständige Referenz: [cli.md](cli.md#cirquora-system). Lokale IPC-Befehle: `system_status`, `system_connect{mode?, accept_incomplete_relay_list?}`,
`system_disconnect{restore_network?}`, `system_restore`, `system_set_protection{enabled, confirmed?}`,
`system_refresh_lanes{ids?}`; Ereignisse (Topic `system`): `system` (vollständiges `SystemStatus`, höchstens 4 pro Sekunde) und
`system_blocked`. Fehlercodes: `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`,
`netd_failed`, `unsupported`, `relay_list_incomplete`, `direct_egress_feature`, dazu das übliche `invalid_config`. Die optionale HTTP-API auf Loopback hat eine schreibgeschützte Route,
`GET /v1/system/status` ([api.md](../../api.md), englisch); Connect und der Schutzschalter werden bewusst nicht über HTTP angeboten.

### TUN-Übergabe und Drift

Der Helper erzeugt die TUN-Schnittstelle (`prepare`); der Daemon erhält das Paketgerät dann vom Helper mit der netd-
Anfrage `tun_handoff` (unix: Der Dateideskriptor reist als `SCM_RIGHTS` auf einer eigenen Verbindung, `Utun`-Framing unter macOS und
`Raw` unter Linux; `HelperFdSource` in `crates/cirquora-daemon/src/system.rs`). Unter Windows hält der Helper die Wintun-Sitzung und
bietet eine authentifizierte Datenpipe an; der Daemon übernimmt sie mit `HelperPipeProvider` (`into_pipe`, nur auf Kompilierbarkeit geprüft, unter
Windows nie ausgeführt). Die Tests im Arbeitsspeicher ersetzen sie durch ein `MemTun`; ein Daemon-Test steuert außerdem den echten Client über einen echten Unix-Socket gegen
den Helper-Server (Mock-Backend).

Der Deskriptor wird erneut angefordert, sobald der Helper ein neu erzeugtes TUN meldet: Der Controller führt `reconcile` des Helpers
periodisch aus (`Timing::reconcile_interval`, 30 s), nach dem Aufwachen aus dem Ruhezustand (Sprung der Systemuhr) und bei
`Manager::system_network_changed()` (für einen Netzwerk-Watcher der Plattform, etwa die Desktop-Shell), repariert Routen, DNS und den Kill
Switch und stoppt nach `tun_recreated` den Stack und holt einen frischen Deskriptor. Der Helper betreibt zusätzlich eine eigene
Schleife (`reconcile_secs` in `netd.json`, von den Installern mit 10 s geschrieben, wobei `engine_uids` das Konto der Engine festlegt). Unter macOS
benennt der Daemon das Gerät in seinem Plan `utun9` (der Kernel vergibt die utun-Namen; der Helper weist ein bloßes `utun` zurück). Ein Umschalten
des Schutzes zur Laufzeit wird vom Helper gemerkt, sodass eine spätere Reparatur auch bei ausgeschaltetem Schutz funktioniert.

## Grenzen: was nicht geschützt wird

Kurzfassung; die vollständige Liste steht in [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do) (englisch).

* **Es ist nicht der Tor Browser.** Anwendungen behalten ihre Fingerabdrücke (User-Agent, Schriften, Canvas, TLS, Zeitzone, Sprache).
  WebRTC kann einer Seite weiterhin Adressen lokaler Schnittstellen verraten. Angemeldete Konten und Cookies identifizieren Sie unabhängig von der IP.
* **Exit-Relays sehen Ziele und unverschlüsselten Verkehr.** Verwenden Sie HTTPS oder eine andere Ende-zu-Ende-Verschlüsselung.
* **Verkehrskorrelation** durch einen Angreifer, der beide Enden beobachtet, wird nicht abgewehrt; mehr Lanes ändern daran nichts.
* **UDP funktioniert nicht** (QUIC/HTTP3, VoIP, Spiele, NTP außerhalb des LAN) und **IPv6 ist** standardmäßig **blockiert**. Dienste, die Tor-
  Exits sperren, sperren Sie.
* **Nicht geschützt:** per Bridge angebundene virtuelle Maschinen, andere Geräte (an diesen Computer angebundene Telefone, der Router) und alles,
  was nicht den Paketpfad dieses Computers nutzt. Ein lokaler Administrator oder ein Prozess, der unter dem Konto der Engine läuft,
  kann den Schutz umgehen.
* Ihr Anbieter kann sehen, dass Sie Tor nutzen (Bridges helfen, verbergen es aber nicht vollständig).

## Fehlerbehebung

| Symptom | Ursache und Maßnahme |
|---|---|
| `helper_missing` / Exit-Code 11 | Der Netzwerk-Helper ist nicht installiert oder läuft nicht, oder der Socket-Pfad weicht ab. Installieren Sie ihn ([system-mode-install.md](../../system-mode-install.md), englisch) oder setzen Sie `CIRQUORA_NETD_SOCKET`. Nichts wurde verändert. |
| `relay_list_incomplete` | Die Engine (C Tor) kann nicht jedes Relay auflisten, zu dem sie verbindet, und der Schutz ist eingeschaltet. Verwenden Sie die Arti-Engine oder akzeptieren Sie die schwächere Erlaubnis für einen Connect mit `--accept-incomplete-relay-list`. |
| `direct_egress_feature` | Eine Einstellung würde den eigenen Verkehr des Daemons an Tor vorbeiführen (`geoip_update_via=direct`). Setzen Sie sie auf `tor` zurück oder schalten Sie den Schutz aus. Nichts wurde verändert. |
| `protection_unavailable` / Exit 12 | Der Helper kann den Kill Switch hier nicht installieren oder verifizieren (Berechtigungen, fehlendes `nft`/`pfctl`, nicht unterstützte Plattform). Das Verbinden wird absichtlich verweigert; die Meldung nennt die Ursache. |
| Fehler `tun: ...` beim Connect | Das TUN-Gerät konnte nicht vom Helper empfangen werden (Deskriptor-Übergabe fehlgeschlagen). Das Netzwerk bleibt bei eingeschaltetem Schutz blockiert; führen Sie `cirquora system restore` aus oder beheben Sie den Helper und verbinden Sie erneut. |
| Status `BLOCKED`, Anwendungen haben kein Netzwerk | Tor ist nicht nutzbar (keine lebende Lane). Das ist der Schutz. Warten Sie auf die Erholung (einige Sekunden stabiles Tor), versuchen Sie `cirquora system refresh`, prüfen Sie `cirquora logs --component system`. Ein gewechseltes Netzwerk (neues WLAN) kann einen Moment dauern. |
| Status bleibt bei `connecting (0/N lanes up)` | Der Tor-Client führt den Bootstrap aus oder hat kein Netzwerk. Blockierte Netzwerke brauchen eventuell Bridges (von diesem Modus noch nicht abgedeckt). |
| `wrong_state` / Exit 13 | Der Befehl passt nicht zum Zustand (Connect im verbundenen Zustand, Refresh im getrennten Zustand, Umschalten des Schutzes, während er sich ändert). |
| Der Tor-Client lässt sich nicht stoppen | `engine stop` wird verweigert, solange der Whole-system mode verbunden ist: zuerst `cirquora system disconnect`. |
| Kein Internet, nachdem der Daemon gestoppt wurde | Gewollt: Bei eingeschaltetem Schutz lässt ein normales Herunterfahren den Kill Switch bestehen. Starten Sie den Daemon und verbinden Sie, oder `cirquora system restore`. |
| LAN-Drucker/NAS nicht erreichbar | `system.lan_exempt` ist aus, oder das Gerät liegt außerhalb der privaten Bereiche. |
| Ein VPN läuft | Kombinieren Sie nicht zwei Tunnel-Produkte; siehe Bedrohungsmodell V8. |

Logs: `cirquora logs --component system`; bei im Vordergrund laufendem Daemon setzen Sie `RUST_LOG=debug`.

## Wiederherstellung: das Netzwerk zurückbekommen

In der Reihenfolge der Präferenz:

1. `cirquora system disconnect` (der normale Weg; umgekehrte Reihenfolge, sicher).
2. `cirquora system restore` (Notfall): entfernt jede Cirquora-Regel, Route, jedes TUN-Gerät und jede DNS-Überschreibung. Kann jederzeit
   und wiederholt ausgeführt werden. **Ihre echte IP ist danach gegenüber allen Anwendungen exponiert.** Es fragt nach einer Bestätigung (`--yes` überspringt sie).
   Es funktioniert **ohne den Daemon**: Antwortet der Daemon nicht, führt der Befehl denselben Code wie das eigenständige Werkzeug
   `cirquora-restore` direkt aus und sagt das (dann sind Administratorrechte nötig). `--dry-run` gibt aus, was entfernt würde, und
   ändert nichts, ohne etwas zu kontaktieren (`--platform` zeigt die Befehle einer anderen Plattform).
3. Die eigenständige Binärdatei `cirquora-restore` (kein Daemon, kein Helper-Zustand nötig; siehe [system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore), englisch).
4. Die Desktop-App: die Schaltfläche **Restore network** im Banner für den blockierten Zustand und im Tray-Menü.
5. Letzter Ausweg, wenn der Rechner das Werkzeug gar nicht starten kann: die Hinweise zum abgesicherten Modus in `RESTORE.txt`, die der Restore-
   Binärdatei beiliegen.

Das Deinstallieren der App und des Helpers entfernt außerdem alle Regeln, Routen und Treiber.
