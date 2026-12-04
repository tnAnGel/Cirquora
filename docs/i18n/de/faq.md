> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Häufig gestellte Fragen

Kurze Antworten mit einem Verweis auf die Seite, die die Einzelheiten enthält. Zu Symptomen und Lösungen siehe [Fehlerbehebung](troubleshooting.md). Cirquora befindet sich im Pre-Alpha-Stadium und ist nur unter macOS verifiziert.

## Inhalt

- [Was es ist](#was-es-ist)
- [Exit-IPs und Rotation](#exit-ips-und-rotation)
- [Pools und Limits](#pools-und-limits)
- [Backends: Arti und C Tor](#backends-arti-und-c-tor)
- [Sicherheit und Datenschutz](#sicherheit-und-datenschutz)
- [Whole-system mode und Statistics](#whole-system-mode-und-statistics)
- [Nutzung](#nutzung)
- [Plattformen und Updates](#plattformen-und-updates)

## Was es ist

**Was macht Cirquora?** Es betreibt einen Pool lokaler Proxy-Endpunkte (SOCKS5 oder HTTP CONNECT auf `127.0.0.1:PORT`), die Datenverkehr über Tor senden, versucht, jedem Endpunkt eine andere Exit-IP zu geben, und lässt Sie für einen Endpunkt mit einem Klick oder Befehl eine neue IP erhalten. Siehe das [README](README.md).

**Ist das ein VPN?** Im Standardmodus Proxy pool nein: Nur Programme, die Sie auf einen Endpunkt richten, nutzen Tor, nichts anderes wird angetastet, und es gibt keinen Kill Switch. Der experimentelle **Whole-system mode** (Ganzsystemmodus) leitet dagegen den gesamten TCP-Verkehr des Computers mit einem Kill Switch über Tor, ist aber nur in einem Linux-Container-Labor verifiziert, nie unter macOS oder Windows, und ist nicht der Tor Browser ([system-mode.md](system-mode.md), [Sicherheitsmodell](security.md)).

**Ist es der Tor Browser?** Nein. Es bietet keinen Schutz vor Browser-Fingerprinting; es ist ein Proxy-Pool für Programme. Siehe [Nutzung mit anderer Software](using-with-other-software.md).

**Ist es ein offizielles Produkt des Tor Project?** Nein. „Tor“ ist eine Marke des Tor Project, Inc.

## Exit-IPs und Rotation

**Sind die Exit-IPs garantiert eindeutig?** Nein. Tor garantiert keine verschiedenen Exits. Bei eingeschaltetem **unique exit** (Standard) misst Cirquora die Exit-IP jedes Endpunkts und rotiert diesen Endpunkt (bis zu 8 Versuche), wenn ein anderer bedienender Endpunkt sie teilt. Gelingt das nicht, wird der Endpunkt als **Degraded** markiert und sagt das auch. Siehe [Benutzerhandbuch](user-guide.md#eindeutige-exit-ips-und-rotation).

**Wie erhalte ich eine neue IP?** **New IP** in einer Zeile, im Inspector, im Menü Actions für Mehrfachauswahl oder in der Befehlspalette; `cirquora rotate <name|id>`, `--group <g>` oder `--all`; `POST /v1/proxies/{id}/rotate` in der [HTTP-API](../../api.md) (englisch). Nur die gewählten Endpunkte ändern sich. Bestehende Verbindungen behalten ihren alten Circuit; neue Verbindungen nutzen den neuen.

**Kann ein Endpunkt von selbst rotieren?** Ja: Setzen Sie am Endpunkt oder an seiner Gruppe ein Intervall **IP rotation** (30 s bis eine Woche). **Sticky**-Endpunkte rotieren nie von selbst und weichen bei einem Eindeutigkeitskonflikt nie.

**Die IP, die mein Programm sieht, weicht von der von Cirquora angezeigten ab.** Die angezeigte IP ist das Ergebnis von Cirquoras eigener Probe über den Isolationsschlüssel des Endpunkts; Tor kann für Ihre Verbindungen einen anderen Circuit nutzen. Siehe [Fehlerbehebung](troubleshooting.md#die-ip-die-ich-sehe-weicht-von-der-von-cirquora-gemeldeten-ab).

**Kann ich das Exit-Land wählen?** Ja, pro Endpunkt oder Gruppe (Erlaubnisliste, Ausschlussliste, **strict**). Arti nutzt ein Land pro Endpunkt; C Tor unterstützt Listen nativ. Siehe [Geo-Richtlinie](configuration.md#geo-richtlinie-und-geo-profile).

**Woher kommen Land, Stadt und ASN?** Aus den MaxMind-GeoLite2-Datenbanken, die Cirquora beim ersten Start herunterlädt und von selbst aktuell hält, standardmäßig über Tor. Die Abfragen erfolgen lokal; es wird kein Abfragedienst kontaktiert. Siehe [GeoIP-Datenbank](configuration.md#geoip-datenbank).

## Pools und Limits

**Wie viele Endpunkte kann ich betreiben?** Das Standardlimit ist 1000 (`limits.max_endpoints`, 1-10000). Jeder Endpunkt mit Datenverkehr belegt Circuits im öffentlichen Tor-Netzwerk, und Exits in Ihren gewählten Ländern sind endlich, nutzen Sie also so wenige wie nötig. Messungen: [performance.md](../../performance.md) (englisch).

**Wie lege ich viele Endpunkte an?** Desktop: der Pfeil neben **New proxy** -> **New group of proxies...** (1-200 auf einmal, Ports der Reihe nach vergeben). Headless: Schreiben Sie ein [Profil](configuration.md#profile) und führen Sie `cirquora config import` aus. Siehe [Einen Pool anlegen](user-guide.md#einen-pool-anlegen).

**Wie übergebe ich den ganzen Pool an ein anderes Programm?** Proxies -> Actions -> **Export pool as list...** (URL- oder `host:port`-Zeilen, kopieren oder als Datei speichern). Siehe [Nutzung mit anderer Software](using-with-other-software.md#die-liste-beziehen).

## Backends: Arti und C Tor

**Arti oder C Tor?** Arti ist einkompiliert, benötigt nichts Installiertes und ist der Standard. C Tor steuert eine separat installierte `tor`-Binärdatei (0.4.7 oder neuer) an und unterstützt Erlaubnis- und Ausschlusslisten für mehrere Länder nativ. Vergleich: README [Arti vs. C Tor](README.md#arti-vs-c-tor).

**Wie nutze ich C Tor?** Installieren Sie `tor` (`brew install tor`, das Paket Ihrer Distribution), sorgen Sie dafür, dass es auf `PATH` auffindbar ist, oder setzen Sie `CIRQUORA_TOR_BIN=/absolute/path/to/tor` (Daemon-Flag `--tor-bin`), dann `cirquora config set engine c_tor` (oder Settings -> Tor Engine) und starten Sie die Engine neu. Siehe [Erste Schritte](getting-started.md#ein-backend-wählen) und [Fehlerbehebung](troubleshooting.md#c-tor-tor-binärdatei-nicht-gefunden).

**Kann ich Bridges oder obfs4 nutzen?** Heute nicht in Cirquora. **Onion-Dienste (.onion)?** In diesem Build nicht aktiviert.

## Sicherheit und Datenschutz

**Protokolliert es meinen Datenverkehr?** Nein. Das Aktivitätsprotokoll enthält nur Cirquora-Ereignisse, nie Ziele oder Inhalte, und Diagnoseexporte sind frei von Geheimnissen.

**Telefoniert es nach Hause?** Es gibt keine Telemetrie und keine Analytik. Die Netzwerkaktivität besteht aus Tor-Verkehr, der Exit-Probe (einer einfachen HTTP-Anfrage an einen IP-Echo-Dienst über Tor) und dem Download der GeoIP-Datenbank (standardmäßig über Tor). Sobald der Updater aktiv ist (siehe [Plattformen und Updates](#plattformen-und-updates)), ruft die Desktop-App außerdem ein kleines Update-Manifest über HTTPS ab, beim Start und täglich, sofern Sie es nicht unter Settings -> About ausschalten; der Daemon und die CLI tun das nie.

**Wo werden Passwörter gespeichert?** Listener-Passwörter werden nie in die Datenbank, in Profile oder Logs geschrieben. Sie liegen im Schlüsselbund des Betriebssystems (Dienst `dev.cirquora.app`) oder bei Headless-Daemons in den Umgebungsvariablen `CIRQUORA_SECRET_<REF>`. Siehe [Geheimnisse](configuration.md#geheimnisse).

**Kann ich die Endpunkte von einem anderen Rechner aus erreichen?** Nur mit dem ausdrücklichen Opt-in **Allow external access** plus Benutzername und Passwort, und Sie sollten eine Firewall-Regel ergänzen. Standard ist nur Loopback.

**Ist die HTTP-API eingeschaltet?** Nein. Sie ist standardmäßig aus und existiert nur in Daemons, die mit dem Feature `http-api` gebaut wurden. Siehe [api.md](../../api.md) (englisch).

## Whole-system mode und Statistics

**Was ist der Whole-system mode?** Eine Schaltfläche auf Home, die den gesamten TCP-Verkehr des Computers über Tor leitet, DNS über Tor beantwortet und UDP und IPv6 blockiert, ohne jedes Programm einzurichten. Er betreibt 8 bis 22 Tor-Identitäten („Lanes“) und benötigt einen kleinen privilegierten Helper (helper). Experimentell. [Handbuch](system-mode.md).

**Was ist die IP-Exposure-Protection?** Ein Kill Switch in der Firewall des Betriebssystems, standardmäßig eingeschaltet: Funktioniert Tor nicht mehr, erhalten Ihre Anwendungen kein Netzwerk statt Ihrer echten Verbindung. Er wird aus den echten Regeln gemessen, übersteht Abstürze, und das Ausschalten erfordert eine Bestätigung. [Einzelheiten](system-mode.md#ip-exposure-protection-erklärt).

**Mein Internet ist weg.** Wahrscheinlich der Schutz: Tor ist nicht nutzbar, oder der Daemon wurde im verbundenen Zustand gestoppt. Drücken Sie **Restore network** (oder `cirquora system restore`, das ohne den Daemon funktioniert). [Wiederherstellung](system-mode.md#wiederherstellung-das-netzwerk-zurückbekommen).

**Kann ich ihn mit C Tor nutzen?** Bei eingeschaltetem Schutz wird ein Connect mit C Tor verweigert, weil dessen Relay-Liste unvollständig ist; nutzen Sie Arti oder akzeptieren Sie für einen Connect eine schwächere Erlaubnis ([relay-allowlist.md](../../relay-allowlist.md), englisch).

**Ist die Nutzung unter macOS oder Windows sicher?** Noch nicht. Diese Backends kompilieren und bestehen Fixture-Tests, liefen aber nie auf einem echten System.

**Was zeichnet Statistics auf?** Exit-IPs, die Ihre Endpunkte und Lanes genutzt haben, Verkehr pro Stunde und Exit, Identitätswechsel und Probe-Ergebnisse, lokal. Nie Ziele, Ports oder Client-Adressen. Sie können es ausschalten, die Aufbewahrung verkürzen, exportieren und löschen ([statistics.md](statistics.md)).

## Nutzung

**Warum `socks5h` und nicht `socks5`?** `socks5h` sendet den Hostnamen an den Proxy, sodass DNS am Exit-Relay aufgelöst wird. Siehe [Regeln, die zählen](using-with-other-software.md#regeln-die-zählen).

**Funktioniert UDP?** Nein. Endpunkte leiten nur TCP weiter (SOCKS5 CONNECT; kein UDP ASSOCIATE oder BIND). Im Whole-system mode ist UDP (QUIC, VoIP, Spiele) blockiert, und IPv6 ist standardmäßig blockiert.

**Was passiert, wenn ich das Fenster schließe?** Im Betriebsmodus **Desktop** stoppen alle Endpunkte. Im Modus **Background** hält ein Daemon sie am Laufen; Settings -> General hat **Stop background service**. **Close to tray** (standardmäßig aus) blendet das Fenster aus, statt zu beenden. Siehe [Betriebsmodi](user-guide.md#betriebsmodi-desktop-und-hintergrund).

**Kann ich es skripten?** Ja: die [CLI](cli.md) (`--json` bei jedem Befehl) und optional die [HTTP-API](../../api.md) (englisch).

## Plattformen und Updates

**Welche Plattformen funktionieren?** macOS (Apple Silicon) ist für den Proxy-Pool vollständig verifiziert. Unter Linux liefen der Daemon und die CLI in Containern (arm64 und emuliertes x86_64), und die Desktop-App startete unter Xvfb; einen Test auf einem echten Desktop gibt es nicht. Windows wurde cross-kompiliert und nie ausgeführt. Whole-system mode: nur Linux-Container-Labor; die Backends für macOS und Windows liefen nie auf einem echten System. Rückmeldungen sind willkommen, siehe [CONTRIBUTING.md](../../../CONTRIBUTING.md) (englisch).

**Wie werden Updates ausgeliefert?** Heute bauen Sie aus dem Quellcode neu; es wurde noch kein Release veröffentlicht. Die Desktop-App enthält einen signierten Updater (Settings -> About -> Updates: **Check now**, automatische Prüfung, Kanal Stable oder Beta), der nie ohne Ihre Bestätigung installiert und eine Signatur gegen einen in die App eingebauten Schlüssel prüft. Er bleibt bis zum ersten signierten Release inaktiv (er meldet dann „Updates are not available in this build“), betrachten Sie ihn also als **kommt mit 1.0**. Der Daemon und die CLI prüfen nie auf Updates. Einzelheiten: [Konfiguration](configuration.md#updates-desktop-app), [installing.md](installing.md), [Changelog](../../../CHANGELOG.md) (englisch).
