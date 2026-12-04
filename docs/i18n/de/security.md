> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Sicherheitsmodell

Was Cirquora schützt, was nicht, wie die lokalen Schnittstellen abgesichert sind und welche Härtungsanforderungen mit welchem Prüfstatus gelten. Eine Schwachstelle melden: [SECURITY.md](../../../SECURITY.md). Entscheidungen und Nicht-Ziele: [design-notes.md](../../design-notes.md#security-boundaries) (englisch). Leak-Katalog des Whole-system mode: [system-mode-threat-model.md](../../system-mode-threat-model.md) (englisch).

## Inhalt

- [Was es ist und was nicht](#was-es-ist-und-was-nicht)
- [Schutzgüter und Vertrauensgrenzen](#schutzgüter-und-vertrauensgrenzen)
- [Whole-system mode](#whole-system-mode)
- [Netzwerkexposition](#netzwerkexposition)
- [Lokale Steuerung: IPC und HTTP-API](#lokale-steuerung-ipc-und-http-api)
- [Geheimnisse und Datenschutz](#geheimnisse-und-datenschutz)
- [Die Desktop-Shell](#die-desktop-shell)
- [Exit-Probes und was sie belegen können und was nicht](#exit-probes-und-was-sie-belegen-können-und-was-nicht)
- [Bekannte Lücken](#bekannte-lücken)
- [Härtungsanforderungen und Status](#härtungsanforderungen-und-status)

## Was es ist und was nicht

Cirquora betreibt **lokale Proxy-Endpunkte**, die Datenverkehr über Tor senden, und kann als experimenteller zweiter Modus den ganzen Computer über Tor leiten ([unten](#whole-system-mode)). Im Modus Proxy pool schützt es den Datenverkehr der Programme, die Sie auf einen Endpunkt konfigurieren, so, wie Tor es tut: Das Ziel sieht die IP eines Exit-Relays statt Ihrer, und Ihr Internetanbieter sieht Tor-Verkehr statt des Ziels.

Es ist **nicht**:

- (im Modus Proxy pool) ein VPN oder systemweiter Tunnel; es gibt keinen Kill Switch und keinen Leak-Schutz für Programme, die keinen Endpunkt nutzen oder ihre Proxy-Einstellung ignorieren. Der Whole-system mode ergänzt beides, mit den unten genannten Grenzen;
- der Tor Browser: kein Schutz vor Browser-Fingerprinting, keine First-Party-Isolation;
- ein Schutz davor, dass das Exit-Relay unverschlüsselten Verkehr liest oder verändert (verwenden Sie HTTPS/TLS durchgängig);
- ein Weg, vor Ihrem Netzwerk zu verbergen, dass Sie Tor nutzen (keine Bridges oder Pluggable Transports);
- eine Garantie für eindeutige oder stabile Exit-IPs (nach bestem Bemühen, siehe [README](README.md#wie-die-eindeutigkeit-funktioniert-und-ihre-grenzen));
- eine Verteidigung gegen Malware, die unter Ihrem eigenen Benutzer läuft, oder gegen einen kompromittierten Rechner.

## Schutzgüter und Vertrauensgrenzen

Schutzgüter: Ihre echte IP (gegenüber Zielen), die Endpunkt-Konfiguration, Listener-Zugangsdaten, der lokale Steuerkanal. Vertrauensgrenzen: andere Rechner im Netzwerk; andere lokale Benutzer; Webseiten in Ihrem Browser, die Loopback erreichen können; das Tor-Netzwerk selbst; die importierten oder geteilten Dateien, die Sie laden. Die Bedrohungstabelle mit Gegenmaßnahmen und Restrisiken steht in [architecture.md](architecture.md#bedrohungsmodell-und-sicherheitsgrenzen).

## Whole-system mode

Entscheidung und Abwägungen: [design-notes.md](../../design-notes.md#whole-system-mode). Leak-Katalog, Invarianten und ehrliche Grenzen: [system-mode-threat-model.md](../../system-mode-threat-model.md). Sicht des Anwenders: [system-mode.md](system-mode.md). **Status: experimentell.** Das Linux-Backend bestand ein Paketmitschnitt-Leak-Labor in Docker-Containern; die Backends für macOS und Windows wurden **nie auf einem echten System ausgeführt**. Bisher hat keine unabhängige Sicherheitsprüfung diesen Modus abgedeckt.

- **Trennung der Privilegien.** Der Daemon und die App laufen unprivilegiert. Der einzige privilegierte Prozess ist der Helper (helper) `cirquora-netd` (root unter Linux, ein LaunchDaemon unter macOS, ein Dienst unter Windows). Er lauscht auf einem lokalen Socket nur für den Eigentümer (Named Pipe unter Windows), prüft die Gegenstelle, validiert jedes Plan-Feld streng, begrenzt die Rate von Anfragen (Notfalloperationen sind ausgenommen), protokolliert, was er tut, und läuft unter systemd mit einem reduzierten Capability-Satz. Die Installation des Helpers aus der Desktop-App nimmt keine Argumente entgegen, prüft den SHA-256 jeder mitgelieferten Datei gegen einen in die signierte ausführbare Datei eingebrannten Hash und erhöht die Rechte über `pkexec`, `osascript` oder UAC mit Argument-Arrays ([system-mode-desktop.md](../../system-mode-desktop.md), englisch).
- **Invariante der Reihenfolge.** Zuerst Blockierregeln, dann TUN-Gerät und Routen, dann Verkehr; das Trennen läuft umgekehrt. Die Plan-Engine verweigert einen Plan, der die Reihenfolge verletzt. Der Zustand wird aus den echten Regeln gemessen (nie angenommen), und ein Connect, der den Kill Switch nicht verifizieren kann, schlägt fehl.
- **Persistenz des Kill Switch.** Die Regeln liegen im Kernel und überstehen einen Absturz der App, des Daemons oder des Helpers; der Helper stellt den persistierten Plan beim Booten wieder scharf und installiert, falls er das nicht kann, ein Notfall-Default-Deny (fail closed). Der persistierte Zustand trägt eine Formatversion und eine monotone Epoche, sodass ein zurückgerollter Zustand oder einer mit neuerem Format abgelehnt wird.
- **Identität der Engine.** Die Firewall erlaubt die Verbindungen der Engine zu Relays anhand der Prozessidentität (und anhand einer Relay-Liste, wenn keine Identität existiert). Ein Prozess, der unter dem Konto der Engine läuft, kann den Schutz umgehen; ein lokaler Administrator ebenso.
- **Relay-Liste.** Arti kündigt jedes Relay vor dem Verbindungsaufbau an (exakt). C Tor kann das nicht, daher wird ein geschützter Connect damit verweigert, sofern der Anwender nicht für genau diesen Connect eine schwächere Erlaubnis akzeptiert ([relay-allowlist.md](../../relay-allowlist.md), englisch).
- **Kein direkter Egress.** Bei eingeschaltetem Schutz lassen Einstellungen, die den eigenen Verkehr des Daemons an Tor vorbeiführen würden (die auf `direct` gesetzte GeoIP-Aktualisierung), `connect` fehlschlagen.
- **Wiederherstellung des Netzwerks.** `cirquora system restore` und `cirquora-restore` entfernen jede Regel, Route, jedes TUN-Gerät und jede DNS-Überschreibung und funktionieren ohne den Daemon.
- **Was es nicht bietet.** Keinen Schutz vor Browser-Fingerprinting; UDP und IPv6 blockiert; Exit-Relays sehen unverschlüsselten Verkehr; keine Abwehr von Verkehrskorrelation; andere Geräte, per Bridge angebundene virtuelle Maschinen und ein zweites VPN sind nicht abgedeckt; die Tor-Nutzung ist für Ihren Anbieter sichtbar.

## Netzwerkexposition

- Endpunkte binden standardmäßig an **Loopback**. Ein Bind anderswo erfordert `allow_external: true` **und** Authentifizierung (Benutzername und Passwort), bei der Validierung und beim Bind erneut durchgesetzt. Die Oberfläche verlangt eine ausdrückliche Bestätigung. Zugangsdaten durchqueren das LAN im Klartext (SOCKS5-Passwort und HTTP Basic sind nicht verschlüsselt); nutzen Sie externen Zugriff daher nur in Netzwerken, denen Sie vertrauen, und ergänzen Sie eine Firewall-Regel.
- Loopback-Endpunkte sind standardmäßig **nicht authentifiziert**: Jeder lokale Benutzer oder Prozess auf dem Rechner kann sie nutzen und Ihre Tor-Circuits verbrauchen. Aktivieren Sie auf gemeinsam genutzten Rechnern die Authentifizierung am Endpunkt oder betreiben Sie Cirquora dort nicht.
- Ports unter 1024 werden abgelehnt.
- **Fail closed:** Ist die Engine nicht Ready oder lässt sich eine strikte Geo-Richtlinie nicht erfüllen, schlagen Verbindungen fehl. Im Proxy- oder Daemon-Code gibt es keinen Rückfall auf eine direkte Verbindung.
- **Kein lokales DNS:** Hostnamen werden an Tor übergeben und am Exit-Relay aufgelöst. Clients müssen Hostnamen senden (`socks5h`), siehe [Nutzung mit anderer Software](using-with-other-software.md).
- Limits für Verbindungen, Endpunkte und Raten werden mit begrenzten Warteschlangen durchgesetzt ([Konfiguration](configuration.md#ressourcenlimits)). Der SOCKS5-Server akzeptiert nur CONNECT; der HTTP-Server akzeptiert nur CONNECT und weist Konstrukte für Request Smuggling zurück.

## Lokale Steuerung: IPC und HTTP-API

- **IPC** zwischen Daemon, CLI und App: ein Unix-Domain-Socket in einem Verzeichnis, das Ihnen gehört und den Modus 0700 hat, der Socket mit Modus 0600, eine Peer-uid-Prüfung beim Accept; unter Windows eine Named Pipe (Standard-ACL, **nicht gehärtet**, siehe [bekannte Lücken](#bekannte-lücken)). Nachrichten sind zeilengetrenntes JSON, größenbegrenzt, werden in typisierte Befehle deserialisiert und mit denselben Validatoren geprüft wie jeder andere Einstiegspunkt. Die Autorisierung ist die OS-Berechtigung des Sockets: Wer ihn öffnen kann, kann den Daemon steuern, einschließlich `shutdown`.
- **HTTP-API** (optional, [api.md](../../api.md), englisch): standardmäßig aus und nicht in Standard-Builds; nur Loopback; Bearer-Token mit Vergleich in konstanter Zeit; Allowlist für den `Host`-Header gegen DNS-Rebinding; keine CORS-Header; JSON-Bodys begrenzt und unbekannte Felder abgelehnt. Das Token ist eine Datei im Datenverzeichnis (0600 unter Unix) oder eine Umgebungsvariable; solange die API an ist, steuert jedes lokale Programm, das das Token besitzt, Ihre Endpunkte.

## Geheimnisse und Datenschutz

- Listener-Passwörter liegen im Schlüsselbund des Betriebssystems (Dienst `dev.cirquora.app`) oder bei Headless-Daemons in den Umgebungsvariablen `CIRQUORA_SECRET_<REF>` ([Konfiguration](configuration.md#geheimnisse)). Sie erscheinen nie in der Datenbank, in Exporten, Logs, Diagnosen oder IPC-Nutzdaten; ein fehlendes Geheimnis lässt den Endpunkt den Start verweigern, statt unauthentifiziert zu starten.
- Logs und der Aktivitäts-Feed erfassen nur Cirquora-Ereignisse. Ziele und Verkehrsinhalte werden nie protokolliert; bekannte Geheimnismuster werden in Logs und Diagnosen geschwärzt.
- **Keine Telemetrie**, keine Analytik. Die einzige Netzwerkaktivität sind Tor-Verkehr, die Exit-Probe, der Download der GeoIP-Datenbank (standardmäßig über Tor) und in der Desktop-App die Update-Prüfung, die **inaktiv ist, bis ein Signaturschlüssel konfiguriert ist** (es wird keine Anfrage gestellt; [updater.md](../../updater.md), englisch). Statistiken bleiben in der lokalen Datenbank und enthalten nie Ziele oder Client-Adressen ([statistics.md](statistics.md)). Dies ist eine Design-Aussage, gestützt durch Code-Review; ein Paketmitschnitt gegen einen Release Candidate wurde nicht durchgeführt.
- Importierte Profile können sicherheitsrelevante Einstellungen nicht ändern (Engine, API, Limits, Betriebsmodus, DNS-Flag, Telemetrie); der Importer meldet, was er ignoriert hat, und warnt vor Endpunkten, die extern binden oder automatisch starten. Behandeln Sie Profile anderer trotzdem als nicht vertrauenswürdig.

## Die Desktop-Shell

Tauri 2 mit einem stark eingeschränkten Capability-Satz (keine Berechtigung für Shell, Dateisystem, HTTP, Dialog oder Opener für das Webview), einer strikten CSP ([csp.md](../../csp.md), englisch: `default-src 'none'`, Skripte nur aus der App, Verbindungen nur zum Tauri-IPC), keine Remote-Inhalte, typisierte Befehlsargumente, die in Rust validiert werden. Jeder App-Befehl hat seine eigene Berechtigung `allow-<command>`, und ein Test hält die Berechtigungsliste, die Capability-Datei und den Befehls-Handler im Gleichschritt. Das Updater-Plugin ist einkompiliert, aber inaktiv, bis ein echter öffentlicher Schlüssel konfiguriert ist. Die Oberfläche ist schlichtes React ohne rohe HTML-Injektion. Bekannte schwächere Punkte: Die CSP erlaubt einen Inline-Style mit Hash, der Installer des privilegierten Helpers verlässt sich auf die Rechteerhöhungsabfrage des Betriebssystems (macOS SMAppService und signierte Pakete sind nicht umgesetzt), und Whole-system-Befehle im Webview sind nur so sicher wie das Webview selbst (ein XSS käme einer Kontrolle der App und, bei installiertem Helper, des Schutzschalters gleich; keines wurde gefunden).

## Exit-Probes und was sie belegen können und was nicht

Um die Exit-IP und das Land jedes Endpunkts zu erfahren, sendet Cirquora über diesen Endpunkt eine kleine **HTTP-Klartextanfrage** an einen IP-Echo-Dienst. Ein Exit-Relay (oder jeder dahinter) kann diese Antwort sehen und fälschen; die angezeigte Exit-IP, der gemessene Wert `exit_unique` und die darauf beruhenden Entscheidungen sind daher Beobachtungen, kein Beweis. Das Land ist aus GeoIP abgeleitet (die lokale MaxMind-GeoLite2-Datenbank, standardmäßig über Tor heruntergeladen; siehe [design-notes.md](../../design-notes.md#geoip-database), englisch) und kann falsch sein. Strikte Geo-Richtlinien werden von der Engine durchgesetzt (und bei C Tor gegen den realen Exit des Circuits verifiziert), nicht von der Probe.

## Bekannte Lücken

Akzeptierte Risiken und offene Punkte:

- Windows-Named-Pipe: Eine geschützte DACL (aktueller Benutzer und SYSTEM) und eine clientseitige Prüfung der Server-Identität (SID) sind umgesetzt und für x86_64 und arm64 cross-kompiliert, wurden aber nie unter Windows ausgeführt.
- Die Behandlung des Unix-Socket-Verzeichnisses akzeptierte in der geprüften Version gemeinsam genutzte Verzeichnisse mit Sticky-Bit, und der Client prüft die uid des Servers nicht.
- Die Proxy-Ebene blockiert Loopback-, private, Link-Local- und nicht spezifizierte Ziele selbst (`target_blocked`), zusätzlich zu den Richtlinien der Engine und der Exits; das ist durch Tests abgedeckt, aber nur für Tests konfigurierbar.
- Loopback-Listener sind standardmäßig nicht authentifiziert (Mehrbenutzer-Hosts).
- Windows wurde nie ausgeführt, und Linux wurde nur headless in Containern ausgeführt; Linux ohne Secret Service kann keine Zugangsdaten in einem Schlüsselbund speichern.
- Whole-system mode: Die Backends für macOS und Windows wurden nie auf einem echten System ausgeführt; noch keine unabhängige Prüfung des Modus; Restrisiken stehen im Bedrohungsmodell (zum Beispiel ist der Egress der Engine prozessbasiert und nicht auf die Relay-Liste beschränkt).
- Abhängigkeits-Advisories: Zwei RustSec-Schwachstellen in nur von Arti genutzten transitiven Crates (geringe Exposition) und mehrere Warnungen zu nicht mehr gepflegten Crates werden in `deny.toml` verfolgt.

## Härtungsanforderungen und Status

„Reviewed“ bedeutet, dass der Punkt durch Lesen des Codes geprüft wurde; es ist kein Beweis und kein Testergebnis. Punkte ohne diese Markierung wurden nicht unabhängig geprüft. Korrekturen stehen im [Changelog](../../../CHANGELOG.md).

| Anforderung | Status |
|---|---|
| Endpunkte binden standardmäßig an Loopback; externer Bind erfordert Opt-in und Auth, bei Validierung und Bind | Reviewed; Unit-Tests vorhanden |
| Kein Rückfall auf direkte Verbindungen bei Engine-Ausfall | Reviewed |
| Hostnamen werden nie lokal aufgelöst | Reviewed |
| Optionale HTTP-API standardmäßig aus, Loopback, Bearer-Token, Host-Prüfung, kein CORS | Reviewed; live gegen den Daemon geprüft (401 ohne Token, 404 für unbekannte ID) |
| Limits für Verbindungen, Endpunkte, Parallelität und begrenzte Warteschlangen | Reviewed; Flood-Test mit Mock-Backend in [performance.md](../../performance.md) |
| Unix-Socket: Verzeichnis 0700 und Socket 0600; Behandlung verwaister Sockets; Peer-uid-Prüfung | Reviewed (mit der oben genannten Lücke bei Sticky-Verzeichnissen) |
| Windows-Pipe-ACL auf den aktuellen Benutzer beschränkt | Umgesetzt (geschützte DACL), nur auf Kompilierbarkeit geprüft, nie unter Windows ausgeführt |
| Typisierte, größenbegrenzte, validierte IPC-Anfragen | Reviewed |
| Daemon läuft unprivilegiert; Beispiel-systemd-Unit mit Sandboxing | `systemd-analyze verify` und ein Start in einem Debian-12-Container mit systemd; **nicht ausgeführt** auf einem echten Host |
| Whole-system mode: Kill Switch gemessen statt angenommen, Reihenfolge Blockieren zuerst, fail closed, übersteht Abstürze, Wiederherstellung ohne den Daemon | Linux: durch Ausführung in einem Container-Leak-Labor mit Paketmitschnitt-Orakel verifiziert ([system-mode-linux.md](../../system-mode-linux.md), englisch); macOS und Windows: nur Dry-Run- und Fixture-Tests |
| Privilegierter Helper: Peer-Prüfung, strenge Validierung, keine Shell, Datei-Hashes des Installers | Unit- und Integrationstests mit einem Mock-Backend; echte Installationen unter Linux nur in Containern; macOS und Windows nur durch Überlegung |
| Tauri: minimale Capabilities, ACL pro Befehl, strikte CSP, keine Remote-Inhalte, typisierte Befehle | Geprüft und durch Tests abgesichert (ACL-Abgleich, CSP in [csp.md](../../csp.md), englisch); siehe schwächere Punkte oben |
| Geheimnisse im Schlüsselbund, Schwärzung in Logs und Exporten | Reviewed |
| Keine Telemetrie | Im Code geprüft; kein Netzwerkmitschnitt erstellt |
| Import: Größenlimit, Schema-Prüfung, Validierung vor Anwendung, keine Codeausführung | Reviewed; Sperrliste für sicherheitsrelevante Felder bei den Einstellungen |
| Argument-Arrays für Kindprozesse; torrc nur aus validierten Werten (C Tor) | Beschrieben in [ctor-backend-notes.md](../../ctor-backend-notes.md); Offline-Tests |
| `unsafe`-Rust nur mit Begründung | Zum Zeitpunkt der Prüfung kein `unsafe` in den Repository-Crates |
| `cargo deny`, `cargo audit`, `npm audit --omit=dev` in der CI; Dependabot; Lockfiles committet | Konfiguriert; die CI lief nicht auf einem gehosteten Runner, die Werkzeuge wurden lokal ausgeführt |
| Release-Artefakte mit Prüfsummen und SBOMs; Signierung, sobald Zugangsdaten vorhanden sind | Workflow geschrieben, nie ausgeführt ([release-process.md](../../release-process.md)); es existieren noch keine Zertifikate oder Update-Schlüssel |
| Sicherheits-Regressionstest für jede behobene Schwachstelle | Prozessregel |
