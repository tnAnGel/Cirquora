> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Fehlerbehebung

Zuerst die Symptome (Fragen statt Symptome: [FAQ](faq.md)), dann die wahrscheinlichen Ursachen. Alles, was mit *(ungetestete Plattform)* gekennzeichnet ist, stammt aus dem Lesen des Codes oder der Dokumentation der Plattform, nicht aus einem Lauf auf dieser Plattform; nur macOS ist verifiziert.

## Inhalt

- [Erste Prüfungen](#erste-prüfungen)
- [Die CLI meldet, dass der Daemon nicht läuft (Exit 3)](#die-cli-meldet-dass-der-daemon-nicht-läuft-exit-3)
- [Port belegt](#port-belegt)
- [Die Engine hängt im Bootstrap oder ist fehlgeschlagen](#die-engine-hängt-im-bootstrap-oder-ist-fehlgeschlagen)
- [C Tor: tor-Binärdatei nicht gefunden](#c-tor-tor-binärdatei-nicht-gefunden)
- [Keine Exits für ein Land](#keine-exits-für-ein-land)
- [GeoIP-Datenbank fehlt oder wird nicht aktualisiert](#geoip-datenbank-fehlt-oder-wird-nicht-aktualisiert)
- [Duplikate im Pool](#duplikate-im-pool)
- [Die IP, die ich sehe, weicht von der von Cirquora gemeldeten ab](#die-ip-die-ich-sehe-weicht-von-der-von-cirquora-gemeldeten-ab)
- [Verbindungen sind langsam oder laufen in Timeouts](#verbindungen-sind-langsam-oder-laufen-in-timeouts)
- [Zu viele offene Dateien (EMFILE) bei großen Pools](#zu-viele-offene-dateien-emfile-bei-großen-pools)
- [Schlüsselbund-Fehler unter Linux](#schlüsselbund-fehler-unter-linux)
- [Das Fenster verschwindet und ich bekomme es nicht zurück (Linux, GNOME)](#das-fenster-verschwindet-und-ich-bekomme-es-nicht-zurück-linux-gnome)
- [Die HTTP-API antwortet mit 401, 403 oder gar nicht](#die-http-api-antwortet-mit-401-403-oder-gar-nicht)
- [Docker: ein `--read-only`-Container startet nicht](#docker-ein---read-only-container-startet-nicht)
- [Whole-system mode](#whole-system-mode)
- [Statistics](#statistics)
- [Hinweise zu den Plattformen](#hinweise-zu-den-plattformen)
- [FAQ](#faq)
- [Einen Fehler melden](#einen-fehler-melden)

## Erste Prüfungen

```sh
cirquora version            # Client- und Daemon-Versionen, Engine
cirquora status             # Engine-Zustand und Zahl der Endpunkte
cirquora list               # Zustand je Endpunkt, Exit, Spalte UNIQUE
cirquora logs -n 50 --level warn
```

In der Oberfläche: Activity (nach Stufe filtern) und *Last error* im Inspector. Endpunkte bedienen nur, wenn die **Engine Ready** ist.

## Die CLI meldet, dass der Daemon nicht läuft (Exit 3)

- Auf dem Socket lauscht nichts. Starten Sie `cirquora-daemon`; beachten Sie im Desktop-Modus, dass der eingebettete Manager keinen Socket hat: Die CLI spricht mit einem Daemon, verwenden Sie also den Betriebsmodus Background (oder starten Sie den Daemon selbst).
- Anderer Socket: Daemon, CLI und App müssen übereinstimmen. Übergeben Sie `--socket PATH` oder setzen Sie `CIRQUORA_SOCKET` für beide.
- `insecure socket location: directory ... must be owned by you with mode 0700`: Das Socket-Verzeichnis muss Ihnen gehören und privat sein (zum Beispiel `chmod 700 /tmp/mydir`). Gemeinsam genutzte Verzeichnisse wie `/tmp` selbst werden abgelehnt.
- `CIRQUORA_SOCKET` wird vom Daemon, von der CLI und von der Desktop-App gelesen. Vorrang überall: Flag `--socket`, dann `CIRQUORA_SOCKET`, dann der benutzerspezifische Standard.
- `path must be shorter than SUN_LEN`: Unix-Socket-Pfade sind auf etwa 104 (macOS) oder 108 (Linux) Zeichen begrenzt. Verwenden Sie einen kürzeren Pfad.
- Ein verwaister Socket eines abgestürzten Daemons wird beim nächsten Start bereinigt; lebt für denselben Socket ein anderer Daemon, verweigert der neue den Start.

## Port belegt

Fehlercode `port_in_use`, CLI-Exit 6 („local port conflict“).

- Ein anderer Cirquora-Endpunkt nutzt den Port: Ports sind pro Adresse eindeutig.
- Ein anderes Programm hält ihn: `lsof -nP -iTCP:10801 -sTCP:LISTEN` (macOS, Linux) oder `netstat -ano | findstr 10801` (Windows).
- Verwenden Sie **Suggest free port** im Endpunkt-Dialog (IPC `suggest_port`), das ab 10800 aufwärts sucht.
- Ports unter 1024 werden bewusst abgelehnt.
- Windows *(ungetestete Plattform)*: Hyper-V/WSL können Portbereiche reservieren (`netsh int ipv4 show excludedportrange protocol=tcp`); ein Bind innerhalb eines solchen Bereichs schlägt fehl, obwohl kein Programm ihn nutzt, und Cirquora meldet es als Konflikt.

## Die Engine hängt im Bootstrap oder ist fehlgeschlagen

Overview zeigt *Bootstrapping NN%* oder *Failed: reason*; `cirquora status` zeigt dasselbe.

- Ein erster Start lädt Verzeichnisinformationen herunter: Einige Sekunden bis eine Minute sind normal (6-8 s kalt in unseren Läufen). Der Bootstrap hat bei Arti ein Timeout von 180 s.
- Prüfen Sie die Konnektivität zum Tor-Netzwerk. Viele Firmennetze und einige nationale Netze blockieren Tor; Cirquora hat **keine Bridges oder Pluggable Transports** und kann das daher nicht umgehen.
- Eine falsche Systemuhr stört die Validierung des Tor-Consensus: Prüfen Sie die Systemzeit.
- Arti hält seinen Zustand in `<data_dir>/arti`; ein Zustandsverzeichnis kann jeweils nur von einem Client genutzt werden. Zwei Daemons auf demselben Datenverzeichnis kollidieren (`LocalResourceAlreadyInUse`).
- Lesen Sie `cirquora logs --component engine`, und für mehr Details starten Sie den Daemon mit `--log debug`.
- Letzter Ausweg: Stoppen Sie den Daemon, verschieben Sie `<data_dir>/arti` (oder `ctor`) beiseite und starten Sie erneut. Dadurch geht nur der zwischengespeicherte Verzeichniszustand von Tor verloren, nicht Ihre Endpunkte.

## C Tor: tor-Binärdatei nicht gefunden

Das C-Tor-Backend benötigt die ausführbare Datei `tor` (>= 0.4.7): Installieren Sie sie (Homebrew `brew install tor`, das Paket Ihrer Distribution) und machen Sie sie über `PATH` oder `CIRQUORA_TOR_BIN=/absolute/path/to/tor` auffindbar. Fehlt sie, endet die Engine in *Failed* mit einer handlungsleitenden Meldung; beheben Sie das und starten Sie die Engine erneut. Cirquora lehnt ein `tor` ab, das keine ausführbare reguläre Datei oder weltbeschreibbar ist. Zurück wechseln Sie mit `cirquora config set engine arti`.

## Keine Exits für ein Land

`no exit relay available for geo policy` (Code `no_exit_for_policy`, CLI-Exit 8); der Endpunkt bleibt gestoppt oder failed, und sein Listener öffnet sich nie.

- Das Land hat derzeit möglicherweise keine nutzbaren Exit-Relays: Locations zeigt die Verfügbarkeit von der Engine. Manche Codes haben schlicht keine (`ZZ`, `VA` schlugen in Live-Tests so fehl, was das beabsichtigte Fail-closed-Verhalten ist).
- Kleine Länder haben wenige Exits; eine strikte Richtlinie lässt wenig Spielraum, und Eindeutigkeit wird schwieriger.
- Entfernen Sie **strict**, damit die Engine auf einen anderen Exit ausweichen darf (sie protokolliert eine Warnung), oder erweitern Sie die Erlaubnisliste.
- Arti verwendet ein Land pro Endpunkt, auch wenn mehrere erlaubt sind; C Tor unterstützt Listen nativ.
- Die Engine muss Ready sein; davor ist die Verfügbarkeit unbekannt, nicht leer.

## GeoIP-Datenbank fehlt oder wird nicht aktualisiert

Die Datenbank wird automatisch heruntergeladen und aktualisiert; siehe `cirquora geoip status` oder Settings -> Network -> GeoIP database.

- „waiting for Tor“: Der erste Download läuft über Tor und beginnt, sobald der Tor-Client bereit ist (er wird bei Bedarf gestartet, sofern Sie ihn nicht mit **Stop engine** gestoppt haben). Starten Sie die Engine oder warten Sie den Bootstrap ab.
- `error` mit einer Netzwerkmeldung: GitHub (`raw.githubusercontent.com`) ist über Ihre Tor-Exits möglicherweise nicht erreichbar oder für Sie gesperrt. Es wird von selbst wiederholt (5 Minuten, wachsend bis 6 Stunden). Wenn Tor es tagelang nicht erreicht, können Sie **Download path** auf Direct umstellen, im Wissen, dass GitHub dann Ihre IP-Adresse sieht.
- „not a valid GeoIP database“ / „older than the installed one“: Der Server hat etwas Unbrauchbares geliefert; Ihre aktuelle Datenbank bleibt erhalten.
- Für einen sauberen Neustart beenden Sie die App und löschen `<data dir>/geoip/`.
- Solange keine Datenbank existiert, stammen die Exit-Länder aus Tors eigener Tabelle; Stadt und ASN bleiben leer.

## Duplikate im Pool

Das Badge `dup` (`DUP` in `cirquora list`) bedeutet, dass ein anderer bedienender Endpunkt dieselbe Exit-IP gemessen hat.

- Normal für einige Sekunden nach dem Start oder nach einem Circuit-Wechsel von Tor; Cirquora rotiert den neueren Endpunkt automatisch, wenn `unique_exit` an ist (Standard).
- Dauerhafte Duplikate mit `degraded` und *could not obtain a unique exit IP*: Der Pool ist größer als die für die Länderrichtlinie des Endpunkts verfügbaren Exits. Verkleinern Sie den Pool, erweitern Sie die Richtlinie oder akzeptieren Sie das Teilen.
- `unique_exit` ist für diesen Endpunkt aus (der Inspector zeigt *Unique exit IP: Off*), oder der Endpunkt ist **sticky** (Sticky-Endpunkte weichen nie).
- Eindeutigkeit gilt nach bestem Bemühen; siehe die [Grenzen](README.md#wie-die-eindeutigkeit-funktioniert-und-ihre-grenzen) im README. Drücken Sie **New IP**, um einen weiteren Versuch zu erzwingen.
- Verschiedene IPs im selben /16-Netz sind für Cirquora keine Duplikate; wenn Sie verschiedene Netze benötigen, liegt das außerhalb dessen, was es misst.

## Die IP, die ich sehe, weicht von der von Cirquora gemeldeten ab

Die von Cirquora gemeldete Exit-IP stammt aus seiner Probe, einer kleinen Anfrage über den eigenen Isolationsschlüssel des Endpunkts. Die Verbindungen Ihrer Anwendung können einen anderen Circuit nutzen: Tor ersetzt Circuits periodisch, und die Rotation betrifft nur neue Verbindungen. In einem Live-Lauf trat ein `curl` über einen Arti-Endpunkt an einer anderen IP aus als das letzte Probenergebnis, während der HTTP-CONNECT-Endpunkt übereinstimmte. Behandeln Sie die gemeldete IP als Beobachtung; bestätigen Sie sie mit `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip`. Eine frische Probe erfolgt alle `health_interval_secs`.

## Verbindungen sind langsam oder laufen in Timeouts

Tor ist langsamer als eine direkte Verbindung und variiert von Circuit zu Circuit (Probe-Latenzen von 0,7 s bis knapp 10 s in einem Live-Lauf; das ist kein Benchmark). Versuchen Sie **New IP** auf einem langsamen Endpunkt, prüfen Sie das Exit-Land und senken Sie die Parallelität. Clients mit `socks5` (nicht `socks5h`), die Namen lokal auflösen, können bei Namen scheitern, die nur Tor auflösen kann: Verwenden Sie `socks5h`. Verbindungsobergrenzen (`max_connections_per_endpoint` 512, `max_connections_total` 8192) weisen Verbindungen darüber ab. UDP wird nicht über den Proxy geleitet.

## Zu viele offene Dateien (EMFILE) bei großen Pools

Jeder Endpunkt ist ein lauschender Socket, und jede Verbindung belegt weitere Deskriptoren. Das Standard-Softlimit ist auf manchen Systemen niedrig (macOS-Shells und GUI-Apps starten häufig bei 256, viele Linux-Systeme bei 1024), sodass ein Pool aus einigen hundert Endpunkten mit `EMFILE`/„Too many open files“ fehlschlagen kann. Die Accept-Schleife weicht per Backoff aus, aber Endpunkte können den Start verfehlen.

- Unter Unix hebt der Daemon beim Start sein Softlimit in Richtung des harten Limits an (gedeckelt bei 65535) und verweigert den Start mit einer klaren Meldung, wenn `limits.max_endpoints` nicht hineinpasst. Ist Ihr hartes Limit niedrig, erhöhen Sie es: `ulimit -n 65536` in der Shell, die den Daemon startet, `LimitNOFILE=` in einer systemd-Unit (die Beispiel-Unit setzt 65536), `--ulimit nofile=65536:65536` für Docker.
- macOS begrenzt Deskriptoren pro Prozess durch `kern.maxfilesperproc`; sehr große Pools benötigen eventuell `launchctl limit maxfiles`.
- Windows hat kein Deskriptor-Limit für Sockets *(ungetestete Plattform)*.
- Gemessen: 1000 Mock-Endpunkte belegten im Leerlauf 1015 Deskriptoren ([performance.md](../../performance.md), englisch); echter Verkehr kommt hinzu.

## Schlüsselbund-Fehler unter Linux

Das Speichern eines Endpunkts mit Passwort schlägt mit einem Schlüsselbund-/Secret-Service-Fehler fehl, wenn kein Secret Service läuft (Headless-Server, Container, minimale Fenstermanager ohne gnome-keyring oder KWallet) *(ungetestete Plattform)*.

- Installieren Sie einen Secret-Service-Anbieter und entsperren Sie ihn (gnome-keyring, KeePassXC mit Secret-Service-Integration, KWallet).
- Für Headless-Daemons verwenden Sie stattdessen die Umgebungsvariable: Setzen Sie `CIRQUORA_SECRET_<REF>`, bevor Sie den Daemon starten, siehe [Konfiguration](configuration.md#geheimnisse).
- Loopback-Endpunkte ohne Authentifizierung benötigen überhaupt keine Geheimnisse.

macOS Keychain und Windows Credential Manager funktionieren ohne zusätzliche Einrichtung (Windows ungetestet).

## Das Fenster verschwindet und ich bekomme es nicht zurück (Linux, GNOME)

Bei aktiviertem **Close to tray** blendet das Schließen das Fenster aus. Das Standard-GNOME zeigt ohne die AppIndicator-Erweiterung keine Tray-Symbole an, sodass es möglicherweise nichts zum Anklicken gibt *(ungetestete Plattform)*. Installieren Sie die Erweiterung „AppIndicator and KStatusNotifierItem Support“ oder schalten Sie **Close to tray** aus (standardmäßig ist es aus). Linksklick-Ereignisse im Tray werden mit libappindicator unter Linux nicht ausgelöst; verwenden Sie das Tray-Menü (Show / Hide, Start all, Stop all, Quit).

## Die HTTP-API antwortet mit 401, 403 oder gar nicht

Die [HTTP-API](../../api.md) (englisch) gibt es nur in einem Daemon, der mit dem Feature `http-api` gebaut wurde, und sie läuft nur, wenn `api_enabled` true ist (starten Sie den Daemon nach `cirquora config set api_enabled true` neu); das Log sagt dann `local HTTP API enabled`. Sie lauscht auf `127.0.0.1` (IPv4) am `api_port` (Standard 17650).

- **401** `unauthorized`: fehlendes oder falsches `Authorization: Bearer <token>`. Das Token ist `<data_dir>/api-token` oder `CIRQUORA_API_TOKEN` (ein Wert mit weniger als 16 Zeichen wird ignoriert und die Datei verwendet).
- **403** `unexpected Host header`: Der `Host` muss `127.0.0.1:<port>`, `localhost:<port>` oder `[::1]:<port>` sein, mit dem Port. Reverse-Proxys und Portweiterleitungen, die ihn umschreiben, werden absichtlich abgelehnt.
- **404** auf einem Pfad aus der OpenAPI-Datei: Diese Operation ist noch geplant (`x-status: planned`).
- **Connection refused**: Das Feature ist nicht einkompiliert, `api_enabled` ist aus, der Port weicht ab, oder Sie haben `[::1]` verwendet.

## Docker: ein `--read-only`-Container startet nicht

`cannot bind IPC endpoint: Read-only file system`. Die IPC-Schicht erfährt ihre eigene Benutzer-ID, indem sie im temporären Verzeichnis eine kleine Datei anlegt, ein `--read-only`-Root-Dateisystem benötigt also ein beschreibbares `/tmp`. Ergänzen Sie `--tmpfs /tmp` (oder `-e TMPDIR=/run/cirquora` mit dem tmpfs `/run/cirquora`) im Befehl `docker run`; in einer Compose-Datei ergänzen Sie `/tmp` unter `tmpfs:`. Die Befehle in [getting-started.md](getting-started.md#docker) tun das bereits. Beobachtet auf linux/amd64 und linux/arm64 ([linux-verification.md](../../linux-verification.md), englisch). Endpunkte vom Host aus zu erreichen ist eine eigene Frage: Sie lauschen auf Loopback innerhalb des Containers.

## Whole-system mode

Handbuch und vollständige Tabelle: [system-mode.md](system-mode.md#fehlerbehebung). Der Whole-system mode ist experimentell; nur in einem Linux-Container-Labor verifiziert. Die häufigsten Situationen:

| Symptom | Ursache und Maßnahme |
|---|---|
| **Helper fehlt**: `helper_missing`, CLI-Exit-Code 11, „the network helper (cirquora-netd) is not reachable“ | Der privilegierte Helper ist nicht installiert, läuft nicht, oder der Socket-Pfad weicht ab. Nichts wurde verändert. Installieren Sie ihn ([system-mode-install.md](../../system-mode-install.md), englisch; der Bildschirm Home bietet es an), starten Sie seinen Dienst oder richten Sie `CIRQUORA_NETD_SOCKET` auf den richtigen Socket. Der Helper wird noch in keinem Paket ausgeliefert: Ein Quellcode-Build muss `cirquora-netd` und `cirquora-restore` selbst bereitstellen. |
| **Netzwerk blockiert**: Home zeigt Blocked, Anwendungen haben kein Netzwerk | Der Schutz ist an und Tor ist nicht nutzbar (keine lebende Lane), oder Regeln wurden durch einen Absturz oder durch einen im verbundenen Zustand gestoppten Daemon zurückgelassen. Das ist der Kill Switch bei der Arbeit, kein Fehler. Warten Sie einige Sekunden, bis sich die Lanes erholen, versuchen Sie **Refresh circuits** / `cirquora system refresh`, lesen Sie `cirquora logs --component system`. Wollen Sie nur Ihr Netzwerk zurück: **Restore network** (Banner auf Home, Settings, Tray) oder `cirquora system restore`. |
| **Nach einer Wiederherstellung** | Ihre echte IP ist gegenüber jeder Anwendung exponiert, bis Sie erneut verbinden. Blockiert weiterhin etwas den Verkehr, führen Sie `cirquora system restore --dry-run` aus, um zu sehen, was entfernt würde, und prüfen Sie, ob ein VPN oder ein Firewall-Manager Regeln wieder hinzufügt. |
| **Wiederherstellung ohne Daemon** | `cirquora system restore` erkennt, dass der Daemon nicht antwortet, und führt den eigenständigen Restore-Code selbst aus (es benötigt Administratorrechte: `sudo cirquora system restore --yes` unter Linux und macOS, eine Eingabeaufforderung mit erhöhten Rechten unter Windows). Die eigenständige Binärdatei `cirquora-restore` tut dasselbe. Kann keines von beiden starten, siehe `RESTORE.txt`, das dem Restore-Werkzeug beiliegt. |
| **C Tor: unvollständige Relay-Liste**: `relay_list_incomplete` | Der Kill Switch lässt Tor Relays über eine von der Engine angekündigte Liste erreichen. Arti kündigt jedes Relay vor dem Verbindungsaufbau an (exakt); C Tor kann das nicht, daher wird bei eingeschaltetem Schutz der Connect verweigert. Nutzen Sie Arti (`cirquora config set engine arti`) oder akzeptieren Sie die schwächere Erlaubnis für genau diesen Connect mit `cirquora system connect --accept-incomplete-relay-list` (in der Liste fehlende Relays werden blockiert, die Verfügbarkeit leidet also). Siehe [relay-allowlist.md](../../relay-allowlist.md), englisch. |
| `direct_egress_feature` | Eine Einstellung würde den eigenen Verkehr des Daemons an Tor vorbeiführen (`geoip_update_via=direct`). Setzen Sie sie auf `tor` zurück. |
| `protection_unavailable` (Exit 12) | Der Helper kann den Kill Switch nicht installieren oder verifizieren (fehlendes `nft` oder `pfctl`, Berechtigungen, nicht unterstützte Plattform). Das Verbinden wird absichtlich verweigert. |
| Kein Internet, nachdem der Daemon oder die App gestoppt wurde | Gewollt bei eingeschaltetem Schutz: Ein normales Herunterfahren im verbundenen Zustand lässt den Kill Switch im Kernel. Starten Sie den Daemon und verbinden Sie, oder stellen Sie wieder her. |
| `engine stop` verweigert | Der Whole-system mode ist verbunden: zuerst `cirquora system disconnect`. |
| Nichts funktioniert, aber der Schutz sagt Armed | Tor läuft, aber das Ziel nutzt UDP (QUIC, VoIP), IPv6 oder sperrt Tor-Exits. UDP und IPv6 sind absichtlich blockiert. Probieren Sie die Seite über HTTPS in einer anderen Anwendung. |
| LAN-Drucker oder NAS nicht erreichbar | `system.lan_exempt` ist aus, oder das Gerät liegt außerhalb der privaten Bereiche. |
| macOS oder Windows | Die Backends liefen nie auf einem echten System. Betrachten Sie dort jedes Problem als erwartet und nutzen Sie das Restore-Werkzeug; melden Sie bitte, was Sie gesehen haben. |

## Statistics

- Der Bildschirm Statistics sagt, die Erfassung sei aus: `cirquora config set stats.enabled true` (oder der Einstellungsblock am unteren Rand des Bildschirms Statistics).
- Leere Kacheln: Exit-IPs erscheinen, nachdem Probes sie gemessen haben; rechnen Sie nach dem ersten Start mit einigen Minuten.
- „Tor network now: no data“: Die Engine hat keine Consensus-Fakten gemeldet (die Mock-Engine und ein noch nicht per Bootstrap gestarteter Client tun das nicht).
- Der Verkehr pro Exit-IP ergibt nicht die Gesamtsumme: Bytes eines Endpunkts ohne gemessenen Exit zählen nur in der Gesamtsumme ([wie Verkehr zugeordnet wird](statistics.md#wie-verkehr-einer-exit-ip-zugeordnet-wird)).

## Hinweise zu den Plattformen

- **macOS**: Ein nicht signierter oder nicht notarisierter Build wird von Gatekeeper blockiert, bis Sie ihn erlauben (System Settings -> Privacy & Security). Bisher ist kein Release signiert.
- **Windows** *(hier nie ausgeführt)*: Die Desktop-App benötigt die WebView2-Runtime; SmartScreen warnt vor nicht signierten Builds. Die IPC-Pipe verwendet eine geschützte ACL (aktueller Benutzer und SYSTEM); das ist nur kompilierungsgeprüft.
- **Linux** *(Daemon und CLI in Containern ausgeführt; keine echte Desktop-Sitzung)*: Der Desktop-Build benötigt WebKitGTK 4.1 und appindicator-Bibliotheken; AppImage benötigt FUSE (oder Extraktion).

## FAQ

Verschoben nach [faq.md](faq.md): was Cirquora ist, Garantien zur Eindeutigkeit, Limits, Backends, Sicherheit und Datenschutz, Plattformen und Updates.

## Einen Fehler melden

Eröffnen Sie ein Issue mit: Betriebssystem und Version, Ausgabe von `cirquora version`, Engine (Arti oder C Tor), was Sie getan haben, und den relevanten Zeilen aus `cirquora logs` oder dem Paket von **Export diagnostics** (prüfen Sie es zuerst; es enthält Engine-Zustand, Einstellungen und jüngste Ereignisse, aber weder Datenverkehr noch Passwörter). Bei Sicherheitsproblemen folgen Sie [SECURITY.md](../../../SECURITY.md) und eröffnen Sie kein öffentliches Issue.
