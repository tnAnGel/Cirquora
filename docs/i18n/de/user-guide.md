> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Benutzerhandbuch

Dieses Handbuch führt Bildschirm für Bildschirm durch die Desktop-App und erklärt die Ideen hinter einem Pool von Proxys mit jeweils eigener Exit-IP sowie hinter dem experimentellen Whole-system mode (Ganzsystemmodus). Dieselben Operationen gibt es in der [CLI](cli.md). Die Screenshots stammen vom Entwicklungs-Backend der Oberfläche (simulierte Daten und ein simulierter Helper) und sind entsprechend gekennzeichnet.

## Inhalt

- [Konzepte in einer Minute](#konzepte-in-einer-minute)
- [Layout, Tastenkürzel, Befehlspalette](#layout-tastenkürzel-befehlspalette)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [Einen Pool anlegen](#einen-pool-anlegen)
- [Eindeutige Exit-IPs und Rotation](#eindeutige-exit-ips-und-rotation)
- [Groups](#groups)
- [Locations und Geo-Profile](#locations-und-geo-profile)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [Whole-system mode, Schutz und Wiederherstellung](#whole-system-mode-schutz-und-wiederherstellung)
- [Den Pool exportieren](#den-pool-exportieren)
- [Betriebsmodi: Desktop und Hintergrund](#betriebsmodi-desktop-und-hintergrund)

## Konzepte in einer Minute

| Begriff | Bedeutung |
|---|---|
| **Proxy-Endpunkt** (proxy endpoint) | Ein lokaler Listener (`127.0.0.1:PORT`, SOCKS5 oder HTTP CONNECT), mit dem sich Ihre Software verbindet. Die Oberfläche nennt ihn „proxy“. |
| **Tor-Client / Engine** (Tor client / engine) | Eine Instanz einer Tor-Implementierung (Arti oder C Tor), die alle Endpunkte gemeinsam nutzen. Sie starten und stoppen sie in **Overview**. |
| **Circuit** | Ein Pfad über drei Tor-Relays, aufgebaut von der Engine. Wird nicht pro Endpunkt angezeigt. |
| **Stream** | Eine weitergeleitete TCP-Verbindung, die über einen Circuit läuft. |
| **Exit-Relay** (exit relay) | Das letzte Relay eines Circuits; es verbindet sich mit dem Ziel. |
| **Exit-IP** (exit IP) | Die Adresse, die das Ziel sieht. Cirquora misst sie mit einer kleinen Probe; sie ist eine Beobachtung, kein Versprechen. |
| **Isolationsschlüssel** (isolation key) | Wert pro Endpunkt; Streams mit verschiedenen Schlüsseln teilen sich nie einen Circuit. „New IP“ gibt einem Endpunkt einen neuen Schlüssel. |

Ein Endpunkt kann Verkehr nur bedienen, wenn die Engine **Ready** ist. Endpunkt-Zustände: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping. „Bedienend“ (serving) bedeutet Ready, Healthy oder Degraded.

## Layout, Tastenkürzel, Befehlspalette

Eine Seitenleiste mit neun Bildschirmen (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), eine Statusleiste (Engine-Zustand, laufende/gesamte Endpunkte, Probleme, Verbindungen, Durchsatz) und eine Titelleiste mit Befehlspalette, Liste der Tastenkürzel sowie Umschaltern für Design und Sprache. Ein gelbes Etikett „Dev backend“ in der Titelleiste bedeutet, dass die Oberfläche mit simulierten Daten läuft.

| Tastenkürzel (Cmd unter macOS, sonst Ctrl) | Aktion |
|---|---|
| `Mod+1` ... `Mod+9` | Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings |
| `Mod+K` | Befehlspalette (Navigation, alle starten/stoppen, New IP, Pool exportieren, Design, Sprache, Engine-Aktionen) |
| `?` | Liste der Tastenkürzel |
| `Mod+N` | New proxy |
| `Mod+B` | Seitenleiste ein- oder ausklappen |

Die Oberfläche ist auf Englisch und Russisch verfügbar (beim ersten Start folgt die Sprache dem Betriebssystem; ändern Sie sie in Settings -> General oder in der Titelleiste). Design: System, hell oder dunkel.

## Home

<img src="../../assets/screenshot-home.png" alt="Home" width="720">

*Screenshot des Entwicklungs-Backends: simulierte Daten und ein simulierter Helper.*

Der erste Bildschirm. Er beantwortet eine Frage: „Läuft mein Datenverkehr über Tor, und wie schalte ich das ein oder aus?“

- **Was verbunden wird.** Zwei Karten: **Whole system** (der gesamte TCP-Verkehr dieses Computers läuft über Tor, DNS wird über Tor aufgelöst, UDP und IPv6 werden blockiert; benötigt den privilegierten Helper) und **Proxy pool** (startet Ihre lokalen Proxy-Endpunkte; nur Programme, die Sie auf einen Proxy richten, nutzen Tor, sonst ändert sich nichts). Die Wahl wird gespeichert und von der Schaltfläche, vom Tray und von `auto_connect` wiederverwendet. Im verbundenen Zustand ist sie gesperrt: Trennen Sie, um sie zu ändern.
- **Die Schaltfläche.** Eine große Schaltfläche **Connect** / **Disconnect** mit dem Zustand darunter: Disconnected, Connecting (mit aktiven Lanes), Connected, Degraded (einige Lanes ausgefallen), Blocked (siehe unten), Failed. **Options** öffnet Settings -> Whole-system mode (Lanes, Schutz und die übrigen [Einstellungen](configuration.md#einstellungen-des-whole-system-mode)); **Refresh circuits** gibt den Circuits eine neue Identität (verfügbar im verbundenen Zustand).
- **Drei Karten.** Laufende Proxys (oder aktive Lanes), Exit-Länder, mediane Latenz. Alle Werte sind gemessen.
- **IP-Exposure-Protection.** Ein Schalter (standardmäßig On) mit einer Erklärung. **Off** verlangt eine Bestätigung und sagt, was es offenlegt. Er gilt nur für den Whole-system mode; der Modus Proxy pool ändert nie Ihr Netzwerk.
- **Erster Connect ohne Helper.** Ein Dialog erklärt, dass ein kleiner privilegierter Helper installiert werden muss, fragt das Betriebssystem nach Administratorrechten („Install helper and connect“) und tut nichts, bis Sie zustimmen. Siehe [Installation des Helpers](../../system-mode-install.md) (englisch). Mit einem Entwicklungs-Backend wird dies simuliert.
- **Banner „Blocked“.** Ist das Netzwerk blockiert (Schutz an und Tor nicht nutzbar, oder durch einen Absturz zurückgebliebene Regeln), sagt das Banner das, mit **Retry** und **Restore network**. Siehe [Wiederherstellung](#wiederherstellung-das-netzwerk-zurückbekommen).

Das Schließen des Fensters trennt den Whole-system mode nie. Das Beenden bei scharfgestelltem Schutz wird einmalig mit einer Warnung verweigert, weil der Kill Switch im System bleibt, bis Sie trennen oder wiederherstellen.

## Lanes

<img src="../../assets/screenshot-lanes.png" alt="Lanes" width="720">

*Screenshot des Entwicklungs-Backends: simulierte Lanes.*

Der Bildschirm **Lanes** zeigt den Whole-system mode von innen. Eine **Lane** (lane) ist eine dauerhafte Tor-Identität dieses Modus: mit eigenen Circuits und, soweit Tor es zulässt, eigener Exit-IP. Neue TCP-Verbindungen werden auf die lebenden Lanes verteilt (**sticky**: dasselbe Ziel behält seine Lane, oder **round robin**). Fünf Kacheln: lebende Lanes von insgesamt, Exit-Länder, mediane Latenz, blockierte UDP-Pakete (Tor kann kein UDP transportieren) und der aus den Firewall-Regeln gelesene Schutzzustand. Die Tabelle hat eine Zeile pro Lane: Zustand (Healthy, Starting, Recovering, Failed, Stopped), Exit-IP, Land, Latenz, aktive Flows, Bytes ein und aus, wann die letzte Probe erfolgreich war, wie lange die Exit-IP gehalten wird, der letzte Fehler und eine Schaltfläche **New IP** für diese Lane. Filter: All, Live, Starting, Failed, Stopped und eine Suche über Lane-Nummer, IP oder Land. **Refresh all** (und das **New IP** pro Lane) gibt Lanes eine neue Identität; **Verbindungen auf einer erneuerten Lane werden geschlossen** und müssen sich neu verbinden, und die App fragt nach, bevor sie jede Lane ersetzt. Eine Lane, die ihre Exit-IP mit einer anderen lebenden Lane teilt, wird als Duplikat markiert: Tor wählt die Exits, auch hier gilt Eindeutigkeit also nach bestem Bemühen. Der Bildschirm ist (mit einem Hinweis) leer, solange der Whole-system mode nicht verbunden ist. Dieselben Daten liefert `cirquora system lanes`.

## Overview

<img src="../../assets/screenshot-overview.png" alt="Overview" width="720">

*Screenshot des Entwicklungs-Backends mit Beispieldaten.*

Fünf Kacheln: Engine-Zustand (mit Bootstrap-Prozentwert), laufende Endpunkte von insgesamt, Endpunkte mit Problemen, aktive Verbindungen, Durchsatz (Download und Upload). Darunter: **Start engine / Stop engine** und **Refresh circuits** (neue Circuits für neue Verbindungen; bestehende Verbindungen laufen weiter), ein kurzes Verkehrsdiagramm, die Gesundheit der Gruppen und die jüngsten wichtigen Ereignisse mit einem Link zu Activity.

Das Stoppen der Engine stoppt zuvor jeden Endpunkt.

## Proxies

<img src="../../assets/screenshot-proxies.png" alt="Proxies mit Inspector" width="720">

*Screenshot des Entwicklungs-Backends mit Beispieldaten.*

Die Haupttabelle (virtualisiert, damit sie auch bei großen Pools reaktionsschnell bleibt). Spalten: Status, Name, Gruppe, Land, lokaler Endpunkt, Exit-IP, Latenz, Uptime, Zeilenaktionen; das Menü **Columns** ergänzt Protokoll, Verbindungen, Verkehr und letzte Prüfung. Ein Badge **dup** neben der Exit-IP bedeutet, dass ein anderer bedienender Endpunkt gerade dieselbe Exit-IP hat (gemessen); ein Häkchen bedeutet eindeutig.

- **Search** findet Name, Port oder IP. Filter: Status (all / running / problems / stopped), Land, Gruppe.
- **Zeilenaktionen**: Starten oder Stoppen, **New IP** und ein Menü (Neustart, Bearbeiten, Endpunkt kopieren, Exit-IP kopieren, Löschen).
- **Auswählen** Sie Zeilen mit den Kontrollkästchen oder der Leertaste; das Menü **Actions** wirkt auf die Auswahl: Starten, Stoppen, Neustart, **New IP for selected**, Löschen, **Export selected as list**; und auf den ganzen Pool: **Start all**, **Stop all**, **New IP for all running**, **Export pool as list**.
- **Inspector** (Klick auf eine Zeile): Verbindungsdetails, Latenz, Uptime, aktive Verbindungen, Verkehr, Exit-Land und -IP, ob die Exit-IP eindeutig ist, wann sie sich zuletzt geändert hat, die Geo-Richtlinie (eigene oder geerbte), Protokoll, Gruppe, Bindung, Autostart, Einstellungen zu eindeutigem Exit und Rotation, aktuelle Ereignisse dieses Endpunkts sowie Stop / Restart / New IP / Edit / Delete.
- Tastatur: Pfeiltasten zum Navigieren, Leertaste zum Auswählen, Eingabetaste zum Bearbeiten.

Felder des Bearbeiten-Dialogs: Name, Protokoll, lokaler Port (mit **Suggest free port**), Gruppe, Listen-Adresse, Exit-Länder (Erlaubnis, Ausschluss, strikt), automatisch starten, eindeutige Exit-IP, IP-Rotation und **Allow external access** (siehe [Sicherheitsmodell](security.md); erfordert Zugangsdaten und eine ausdrückliche Bestätigung).

## Einen Pool anlegen

**Einzeln.** Proxies -> **New proxy** (`Mod+N`; der Hauptteil der geteilten Schaltfläche legt einen Proxy an, der Pfeil öffnet **New proxy...** und **New group of proxies...**). Verwenden Sie jedes Mal **Suggest free port**; Ports liegen zwischen 1024 und 65535 und müssen eindeutig sein.

**Eine ganze Gruppe auf einmal.** Nutzen Sie den Pfeil neben **New proxy** (oder die Befehlspalette) -> **New group of proxies...** oder schalten Sie den Dialog auf **Multiple**. Wählen Sie, wie viele (1-200, innerhalb des Endpunktlimits), ein Namenspräfix, den ersten Port (Ports werden der Reihe nach vergeben, belegte werden übersprungen), das Protokoll, Exit- und Rotationseinstellungen und optional eine Gruppe (keine, vorhandene oder neue). Massen-Endpunkte werden immer auf `127.0.0.1` angelegt (für externen Zugriff nutzen Sie einen einzelnen Proxy). Das Anlegen läuft Endpunkt für Endpunkt mit Fortschrittsanzeige und kann abgebrochen werden; schlägt etwas fehl, erfahren Sie, wie viele angelegt wurden und warum, und können sie behalten oder **Delete the created ones**.

**Viele auf einmal aus einer Datei.** Schreiben Sie ein [Profil](configuration.md#profile) mit N Endpunkten und importieren Sie es: Settings -> Advanced -> **Import...** oder `cirquora config import pool.json`. Ein Generator für 20 aufeinanderfolgende Ports:

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

Importe werden zuerst validiert und ändern bei einem Fehler nichts. Importierte Dateien ändern nie sicherheitsrelevante Einstellungen (Engine, API, Limits, Betriebsmodus); Einträge, die außerhalb von Loopback binden oder automatisch starten, erzeugen Warnungen.

Anschließend **Start all** (Menü Actions) oder `cirquora start --all`. Endpunkte werden Healthy, sobald ihre Exit-Probe erfolgreich ist. Bei aktiviertem **unique exit IPs** (Standard) konvergiert der Pool in den folgenden Sekunden bis etwa einer Minute zu verschiedenen Exit-IPs; ein Pool aus 20 benötigte im Live-Test bis zu 73 s ([Messungen](../../arti-backend-notes.md), englisch).

Praktische Dimensionierung: Jeder Endpunkt ist eine echte Circuit-Last für das Tor-Netzwerk. Beginnen Sie mit dem, was Sie brauchen, nicht mit 1000. Wenn Sie mehr Endpunkte benötigen, als Exits für Ihre Länderrichtlinie verfügbar sind, kann die Eindeutigkeit nicht gehalten werden (siehe unten).

## Eindeutige Exit-IPs und Rotation

**Unique exit IP** (pro Endpunkt, standardmäßig an; der Standard für neue Endpunkte steht in Settings -> Network). Ist die Option an, misst Cirquora die Exit-IP des Endpunkts und gibt diesem Endpunkt, falls ein anderer bedienender Endpunkt sie teilt, einen neuen Isolationsschlüssel und prüft erneut (bis zu 8 Versuche). Gelingt keine eindeutige IP, bleibt der Endpunkt aktiv, wird aber **Degraded** mit der Meldung „could not obtain a unique exit IP (pool larger than available exits for policy?)“.

Dies geschieht **nach bestem Bemühen**. Tor garantiert keine verschiedenen Exits; die Grenzen stehen im [README](README.md#wie-die-eindeutigkeit-funktioniert-und-ihre-grenzen).

**New IP.** Verfügbar in einer Zeile, im Inspector, in Massenaktionen, in der Befehlspalette, in der CLI (`cirquora rotate <name|id>|--group|--all`) und in der HTTP-API. Der Endpunkt erhält eine frische Identität, der Exit wird geprüft, und bei aktivem unique-exit wird wiederholt, bis die neue IP sich von jedem anderen bedienenden Endpunkt (und nach bestem Bemühen von der alten) unterscheidet. Es wird bis zu etwa eine Minute gewartet; Endpunkte, die nicht konvergiert sind, werden als *pending* gemeldet und laufen im Hintergrund weiter. Nur die gewählten Endpunkte ändern sich; die anderen behalten ihre Circuits. Bestehende Verbindungen über den rotierten Endpunkt laufen auf dem alten Circuit weiter; **neue** Verbindungen nutzen den neuen.

**IP-Rotationsrichtlinie** (Endpunkt oder Gruppenstandard):

| Modus | Verhalten |
|---|---|
| On demand (Standard) | Ändert sich nur, wenn Sie New IP drücken (oder wenn Tor einen abgelaufenen Circuit selbst ersetzt). |
| Every N seconds | Automatisches New IP per Timer. Minimum 30 s, Maximum eine Woche. |
| Sticky | Behält die aktuelle IP so lange wie möglich: wird von Cirquora nie von selbst rotiert und weicht bei einem Eindeutigkeitskonflikt nie. Tor kann einen abgelaufenen Circuit dennoch ersetzen. Ein Sticky-Endpunkt kann nicht zusätzlich ein Intervall haben. |

## Groups

Eine Gruppe teilt Standardwerte zwischen Endpunkten: **Geo-Richtlinie**, **Wiederherstellungseinstellungen**, **Rotationsrichtlinie** und einen vorgeschlagenen *unique-exit*-Wert, mit dem neue Endpunkte vorbelegt werden. Die eigene Einstellung eines Endpunkts überschreibt die der Gruppe (die Oberfläche markiert Überschreibungen). Jede Gruppe zeigt, wie viele ihrer Endpunkte laufen oder Probleme haben, mit **Start all** und **Stop all** für die Gruppe. Sie können vorhandene Endpunkte einer Gruppe hinzufügen, verschieben oder entfernen, die Gruppe umbenennen oder löschen; das Löschen einer Gruppe löst die Gruppierung ihrer Endpunkte auf (sie behalten ihre eigenen Einstellungen und laufen weiter, verlieren aber die Gruppenstandards).

Wiederherstellungseinstellungen: automatische Wiederherstellung an oder aus, maximale Versuche (1-100), anfängliches Backoff (mindestens 100 ms), maximales Backoff (mindestens das anfängliche). Nach den maximalen Versuchen bleibt der Endpunkt **Failed** (Circuit Breaker), bis Sie ihn neu starten.

## Locations und Geo-Profile

**Locations** listet Exit-Länder auf, mit der Zahl der Exit-Relays, die die Engine derzeit meldet, und der Zahl Ihrer Endpunkte, die dort austreten. Die Verfügbarkeit stammt von der Engine; nichts wird geraten. Ist die Engine nicht bereit, sagt der Bildschirm, dass die Verfügbarkeit unbekannt ist.

Eine **Geo-Richtlinie** (geo policy) hat eine Erlaubnisliste, eine Ausschlussliste und ein **strict**-Flag:

- Leere Erlaubnisliste = jedes Land (außer den ausgeschlossenen).
- **Strict**: Passt kein Exit, schlägt der Endpunkt fehl (Fehlercode `no_exit_for_policy`, CLI-Exit-Code 8), statt die Vorgabe aufzuweichen. Es gibt nie einen stillen Rückfall.
- Nicht strikt: Die Engine darf einen anderen Exit verwenden und protokolliert eine Warnung.

Ein **Geo-Profil** ist eine gespeicherte, benannte Richtlinie. Legen Sie eines von Grund auf oder aus ausgewählten Ländern an und wenden Sie es dann mit **Apply** auf ausgewählte Endpunkte oder als Gruppenstandard an (es kopiert die Richtlinie; spätere Änderungen am Profil ändern Endpunkte nicht, die es bereits verwenden).

Hier sind die Unterschiede zwischen den Backends wichtig: Arti unterstützt ein Land pro Stream (mehrere erlaubte Länder werden durch Auswahl eines einzelnen emuliert, sodass ein Endpunkt in einem Land bleibt) und emuliert Ausschlusslisten; C Tor unterstützt Erlaubnis- und Ausschlusslisten nativ. Siehe [README](README.md#arti-vs-c-tor).

**Tipp.** Bei einer strikten Ein-Land-Richtlinie ist die Zahl der verschiedenen Exit-IPs durch die in diesem Land verfügbaren Exits begrenzt. Ein Live-Test mit 10 Endpunkten in strikt `DE` konvergierte auf 10 eindeutige IPs (strikt `DE`, ein Lauf). Ein Pool, der größer ist als die Zahl der Exits im gewählten Land, kann nicht eindeutig sein; die überzähligen Endpunkte bleiben degraded.

## Statistics

<img src="../../assets/screenshot-stats.png" alt="Statistics" width="720">

*Screenshot des Entwicklungs-Backends: Beispieldaten, in der App als „Demo data“ gekennzeichnet.*

Eine lokale, gemessene Aufzeichnung darüber, wie Sie Tor genutzt haben (Einzelheiten und die genauen Regeln: [statistics.md](statistics.md)). Nichts verlässt Ihren Computer, und Ziele und Client-Adressen werden nie aufgezeichnet.

- **Bereich:** 24 hours, 7 days, 30 days, Year, All time.
- **Kacheln** (einige mit einem kleinen Trend): Verkehr ein und aus, gefundene Exit-IPs (verschieden, durch Probes gemessen) mit den Relays und Exit-Relays des aktuellen Consensus, wenn die Engine sie liefern kann, Länder, Netze (ASN), Verbindungen, Identitätswechsel (jedes Mal, wenn ein Endpunkt oder eine Lane einen neuen Exit erhielt), Uptime des Tor-Clients, Erfolg der Probes, lebende Exit-IPs.
- **Diagramme** (SVG, mit Details beim Darüberfahren und der Alternative **View as table** für jedes Diagramm): Verkehr über die Zeit (Buckets pro Stunde, Tag oder Woche), Verkehr nach Exit-Land und nach Netz (ASN), Top-Exit-IPs, Verkehr nach Endpunkt und Lane, die Latenzverteilung der Probes, IP-Eindeutigkeit (Identitätswechsel, die eindeutig endeten, gegenüber einem verbliebenen Duplikat), eine Heatmap der Aktivität nach Wochentag und Stunde in Ihrer Ortszeit sowie Exit-IPs pro Zeitraum.
- **Tabelle der Exit-IPs** (alle Exit-IPs seit Beginn der Erfassung): Sortierung nach Verkehr, Nutzungshäufigkeit, Haltedauer oder zuletzt gesehen; Suche nach IP-Präfix, Land, ASN oder Organisation; IP kopieren; Export als JSON oder CSV.
- **Einstellungen und Löschen** sind ein Block am unteren Rand des Bildschirms Statistics: Statistiken erfassen an oder aus, Aufbewahrung in Tagen (7 bis 3650), **Clear statistics**.

Der Verkehr pro Exit-IP ist näherungsweise: Tor sagt nicht, welchen Exit jede Verbindung nutzte, daher werden die Bytes eines Endpunkts der Exit-IP zugeordnet, die er bei seiner letzten erfolgreichen Probe hatte. Die Summen sind exakt. Dieselben Daten: `cirquora stats`, `cirquora stats exits`, `cirquora stats export`.

## Activity

Ein Live-Ereignislog mit begrenzter Größe zu Cirquora-Ereignissen (Engine, Proxy, Health, Rotation, Speicherung): Stufe, Komponente, Meldung. Suche, Stufenfilter (all, info and above, warnings and errors, errors only), Komponentenfilter, Pausieren und Fortsetzen, Sprung zum Neuesten, Kopieren eines Ereignisses. **Export diagnostics** erzeugt ein geheimnisfreies Paket (Engine-Zustand, Einstellungen, jüngste Ereignisse) für Fehlerberichte; lesen Sie es, bevor Sie es weitergeben. Das Log enthält nie Ihren Datenverkehr, Ihre Ziele oder Passwörter. Die Zahl der aufbewahrten Zeilen ist `limits.log_retention_rows`.

## Settings

Zehn Abschnitte. Jedes Feld ist in der [Konfigurationsreferenz](configuration.md) dokumentiert.

| Abschnitt | Inhalt |
|---|---|
| General | Sprache, Betriebsmodus, minimiert starten, Benachrichtigungen, beim Schließen in den Tray (standardmäßig aus; von der App gespeichert, nicht in der Einstellungsdatenbank), Hintergrunddienst stoppen |
| Appearance | Design, eingeklappte Seitenleiste (wirken sofort) |
| Network | Standard-Exit-Land, standardmäßig eindeutige Exit-IPs, DNS über Tor (siehe die Warnung unten), Hinweise zur lokalen Bindung, **GeoIP database** (Status, Check now, automatische Aktualisierung, Download-Weg, ASN und City) |
| Whole-system mode | Lanes (8-22), Dispatch, Lane-Rotation, IP-Exposure-Protection, LAN-Ausnahme, IPv6, Exit-Länder, auto-connect und **Restore network** ([Einstellungsreferenz](configuration.md#einstellungen-des-whole-system-mode)) |
| Tor Engine | Arti, Tor (C) oder Mock, Engine-Zustand, was die gewählte Engine unterstützt |
| Health Monitoring | Prüfintervall, automatische Wiederverbindung |
| Privacy & Security | Telemetrie (dauerhaft aus), Geheimnisse, das Sicherheitsmodell und seine Grenzen |
| Integrations | Optionale lokale HTTP-API: an/aus und Port |
| Advanced | Ressourcenlimits, Profil-Export (JSON oder TOML) und -Import |
| About | Version, **Updates** (Check now, automatische Prüfung, Kanal Stable oder Beta; inaktiv bis zum ersten signierten Release, siehe [Konfiguration](configuration.md#updates-desktop-app)), Lizenz, verantwortungsvolle Nutzung, Hinweis „nicht offiziell“, GeoLite2-Zuordnung (attribution) |

Änderungen in den meisten Abschnitten werden zwischengespeichert: Verwenden Sie in der Fußzeile **Save changes**, **Discard changes** oder **Reset to defaults**. Darstellung und Sprache wirken sofort.

### GeoIP-Datenbank

Land, Netz und (optional) Stadt jeder Exit-IP stammen aus MaxMind-GeoLite2-Datenbanken auf Ihrem Computer; online wird nichts abgefragt. **Sie müssen nichts tun:** Beim ersten Start lädt die App die Datenbank herunter (die Statusleiste zeigt „Downloading GeoIP database…“, und Locations sagt dasselbe), prüft dann bei jedem Start und einmal täglich auf eine neuere, installiert sie im Hintergrund und teilt es Ihnen einmalig mit einem kleinen Hinweis mit („GeoIP database updated automatically“, plus eine Systembenachrichtigung, wenn Benachrichtigungen aktiv sind). Settings -> Network -> GeoIP database zeigt das Build-Datum, die letzte Prüfung und eine Schaltfläche **Check now**. Standardmäßig läuft der Download über Tor, sodass GitHub Ihre IP-Adresse nie sieht; **Direct** ist ein Opt-in, bei dem es sie sieht (der Bildschirm warnt Sie). Schlägt ein Download fehl, nennt die App den Grund, behält die alte Datenbank und versucht es von selbst erneut; die Exit-Länder stammen in der Zwischenzeit aus der Tor-Engine. GeoIP-Daten sind statistisch und können falsch sein, besonders bei Städten.

## Whole-system mode, Schutz und Wiederherstellung

Der Whole-system mode (experimentell) leitet **den gesamten TCP-Verkehr dieses Computers** ohne Einrichtung pro Programm über Tor. Vollständiges Handbuch: [system-mode.md](system-mode.md). Das Wesentliche:

1. **Installieren Sie den Helper einmalig.** Alles, was das Netzwerk ändert (Firewall-Regeln, TUN-Gerät, Routen, Resolver), erledigt der kleine privilegierte Helper `cirquora-netd`; die App und der Daemon laufen ohne Administratorrechte. Der erste Connect auf **Home** bietet die Installation an. Ohne ihn schlägt Connect mit `helper_missing` fehl, und nichts wird verändert. Helper-Pakete sind noch nicht Teil eines Releases, siehe [system-mode-install.md](../../system-mode-install.md) (englisch).
2. **Connect** auf **Home** (wählen Sie *Whole system*) oder `cirquora system connect`. Zuerst werden die Regeln installiert und gemessen, dann startet der Tunnel, dann wartet die App auf die Lanes. Zustände: *connected* (alle Lanes aktiv), *degraded* (einige), *blocked* (keine, der Schutz trennt das Netzwerk).
3. **IP-Exposure-Protection** (Standard: an) ist ein Kill Switch in der Firewall des Betriebssystems. Funktioniert Tor nicht mehr, haben Ihre Anwendungen **kein Netzwerk**, statt unbemerkt Ihre echte Verbindung zu nutzen. Das ist der Schutz bei der Arbeit, kein Fehler. Die Regeln liegen im Kernel: Sie überstehen einen Absturz der App, des Daemons oder des Helpers, und ein normales Herunterfahren des Daemons im verbundenen Zustand lässt die Maschine blockiert, bis Sie erneut verbinden, trennen oder wiederherstellen. Bei **ausgeschaltetem** Schutz legt ein Tor-Ausfall Ihre echte IP-Adresse offen; die App fragt jedes Mal nach einer Bestätigung.
4. **Was weiterhin nicht funktioniert.** UDP (QUIC, VoIP, Spiele, NTP außerhalb des LAN) ist blockiert; IPv6 ist standardmäßig blockiert; Dienste, die Tor-Exits sperren, sperren Sie; Anwendungen behalten ihre Fingerabdrücke, und angemeldete Konten identifizieren Sie unabhängig von der IP; andere Geräte und per Bridge angebundene virtuelle Maschinen sind nicht abgedeckt. Siehe [die Grenzen](system-mode.md#grenzen-was-nicht-geschützt-wird).
5. **Plattformen.** Nur in einem Linux-Container-Labor durch Ausführung verifiziert. Die Backends für macOS und Windows existieren, wurden aber **nie auf einem echten System ausgeführt**; verlassen Sie sich nicht darauf.
6. **C Tor.** Bei eingeschaltetem Schutz wird ein Connect mit der C-Tor-Engine verweigert (`relay_list_incomplete`), weil sie nicht jedes Relay auflisten kann, zu dem sie verbindet; nutzen Sie Arti oder akzeptieren Sie auf der Kommandozeile für einen Connect eine schwächere Firewall-Erlaubnis ([warum](../../relay-allowlist.md), englisch).

### Wiederherstellung: das Netzwerk zurückbekommen

In der Reihenfolge der Präferenz:

1. **Disconnect** auf Home (umgekehrte Reihenfolge, sicher).
2. **Restore network**: die Schaltfläche im Banner „Blocked“ auf Home, in Settings -> Whole-system mode und im Tray-Menü, oder `cirquora system restore`. Es entfernt jede Regel, Route, jedes TUN-Gerät und jede DNS-Überschreibung, die Cirquora installiert hat, fragt nach einer Bestätigung, kann gefahrlos wiederholt werden und **funktioniert ohne den Daemon** (der Befehl führt dann den Code des eigenständigen `cirquora-restore` selbst aus und benötigt Administratorrechte). Ihre echte IP ist danach gegenüber allen Anwendungen exponiert. `cirquora system restore --dry-run` gibt aus, was entfernt würde, und ändert nichts.
3. Das eigenständige Werkzeug `cirquora-restore` und die Hinweise zum abgesicherten Modus `RESTORE.txt`, die ihm beiliegen ([system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore), englisch).

Das Deinstallieren der App und des Helpers entfernt außerdem die Regeln, Routen und Treiber. Symptome und Lösungen: [Fehlerbehebung](troubleshooting.md#whole-system-mode).

## Den Pool exportieren

Proxies -> Actions -> **Export pool as list...** (oder die Befehlspalette oder **Export selected as list...**). Wählen Sie **URL** (`socks5://127.0.0.1:10801`; HTTP-CONNECT-Endpunkte werden als `http://127.0.0.1:10803` aufgeführt), **host:port** (`127.0.0.1:10801`) oder **For apps** und kopieren Sie dann oder wählen Sie **Save as file**. Die Zeilen sind nach Port sortiert. **For apps** zeigt sofort kopierbare Snippets für curl, Python requests, Node.js, Firefox, Chrome / Edge und proxychains, erzeugt aus dem Endpunkt mit dem niedrigsten Port (ersetzen Sie den Port, um einen anderen zu verwenden). Endpunkte, die Benutzername und Passwort benötigen, werden ohne Zugangsdaten aufgeführt; der Dialog nennt Ihnen deren Anzahl, und das Snippet enthält einen Platzhalter `USER:PASS`. Rezepte zur Verwendung der Liste stehen in [using-with-other-software.md](using-with-other-software.md).

## Betriebsmodi: Desktop und Hintergrund

| Modus | Wo der Manager läuft | Wenn Sie das Fenster schließen |
|---|---|---|
| Desktop | In der App | Endpunkte stoppen |
| Background | Ein von der App gestarteter `cirquora-daemon` | Endpunkte laufen weiter; Settings -> General hat **Stop background service** |

Headless-Betrieb ist der Daemon mit der CLI ohne die App. Die Änderung des Betriebsmodus gilt beim nächsten Start der App. **Close to tray** blendet das Fenster aus, statt zu beenden; unter Linux/GNOME ist der Tray eventuell nicht sichtbar, siehe [Fehlerbehebung](troubleshooting.md#das-fenster-verschwindet-und-ich-bekomme-es-nicht-zurück-linux-gnome).
