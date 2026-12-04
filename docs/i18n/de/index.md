> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Français](../fr/README.md) · **Deutsch** · [日本語](../ja/README.md) · [한국어](../ko/README.md)

# Cirquora-Dokumentation

Cirquora ist ein plattformübergreifender Orchestrator für einen Pool lokaler Tor-Proxys (SOCKS5 und HTTP CONNECT) mit jeweils eigener Exit-IP, einem „New IP“ per Klick und Kontrolle des Exit-Landes pro Proxy-Endpunkt, dazu ein experimenteller Whole-system mode (Ganzsystemmodus) mit Kill Switch. Es befindet sich im Pre-Alpha-Stadium: Der Proxy-Pool ist unter macOS (und headless in Linux-Containern) verifiziert; der Whole-system mode ist experimentell und nur in einem Linux-Container-Labor verifiziert. Beginnen Sie mit dem [Projekt-README](README.md) für Überblick, Architekturdiagramm und ehrliche Grenzen.

> Hinweis zur Dateibenennung: Im Verzeichnis `docs/i18n/de/` ist `README.md` die Übersetzung des Projekt-READMEs; dieser Dokumentationsindex (im Original `docs/README.md`) liegt hier als `index.md`.

## In dieser Reihenfolge lesen

| Wenn Sie ... möchten | Lesen Sie |
|---|---|
| es zum ersten Mal bauen und starten | [Erste Schritte](getting-started.md) |
| jeden Bildschirm (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), eindeutige IPs, Rotation und Geo-Profile kennenlernen | [Benutzerhandbuch](user-guide.md) |
| den ganzen Computer über Tor leiten (experimentell), den Schutz verstehen, das Netzwerk zurückbekommen | [Whole-system mode](system-mode.md), [Installation des Helpers](../../system-mode-install.md), [Desktop-App](../../system-mode-desktop.md) (die beiden letzten englisch) |
| sehen, was Cirquora über Ihre Nutzung aufzeichnet (und was nie) | [Statistics](statistics.md) |
| den Pool in curl, Browser, Python, Node, proxychains, Docker-Apps einbinden | [Den Pool mit anderer Software nutzen](using-with-other-software.md) |
| es skripten | [CLI-Referenz](cli.md), [HTTP-API](../../api.md), [OpenAPI](../../openapi.yaml) (englisch) |
| eine Einstellung oder ein Profilfeld nachschlagen | [Konfigurationsreferenz](configuration.md) |
| ein Problem beheben | [Fehlerbehebung](troubleshooting.md) |
| schnelle Antworten erhalten (Eindeutigkeit, Grenzen, Backends, Datenschutz, Updates, Whole-system mode) | [FAQ](faq.md) |
| verstehen, wie es funktioniert | [Architektur](architecture.md), [Architektur des System-Modus](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md) (die beiden letzten englisch) |
| mitwirken | [Entwicklungsleitfaden](../../development.md), [Building](../../building.md), [Cross-Kompilierung](../../cross-compilation.md), [Fuzzing](../../fuzzing.md), [CONTRIBUTING](../../../CONTRIBUTING.md) (englisch) |
| ein Release veröffentlichen | [Release-Prozess](../../release-process.md) (englisch), [Installation und Verifizierungsmatrix](installing.md), [CI](../../ci.md), [Updater](../../updater.md), [Windows-Build-Notizen](../../windows-build-notes.md) (englisch) |
| sehen, was erledigt ist und was noch fehlt | [Roadmap](../../roadmap.md) |

## Whole-system mode (experimentell)

| Dokument | Inhalt |
|---|---|
| [system-mode.md](system-mode.md) | Benutzerhandbuch: Funktionsweise, Aktivieren, Schutz, Lanes, Einstellungen, Grenzen, Wiederherstellung. Beginnt damit, was verifiziert ist und was nicht |
| [system-mode-install.md](../../system-mode-install.md) | Installation des Helpers (helper) unter jedem Betriebssystem, Privilegien, erneutes Scharfstellen beim Booten, das Notfallwerkzeug `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Bildschirm Home, Tray, Benachrichtigungen, Regeln beim Beenden, Verpackung des Helpers |
| [system-mode-architecture.md](../../system-mode-architecture.md) | Der Orchestrator: Zustandsautomat, Connect-Reihenfolge, Schleife der Relay-Allowlist, Umgang mit Drift, Invarianten |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | Katalog der Leaks, Invarianten, ehrliche Grenzen |
| [system-mode-linux.md](../../system-mode-linux.md) | Linux-Backend und das Docker-Leak-Labor (die einzige durch Ausführung verifizierte Plattform) |
| [system-mode-macos.md](../../system-mode-macos.md), [system-mode-windows.md](../../system-mode-windows.md) | Backends für macOS (pf, utun) und Windows (WFP, Wintun): nur kompiliert und im Dry-Run; Abnahme-Checklisten |
| [relay-allowlist.md](../../relay-allowlist.md) | Welche Relays die Engine der Firewall mitteilt (Arti exakt, C Tor teilweise) |

(Alle Dokumente in dieser Tabelle außer `system-mode.md` liegen nur auf Englisch vor.)

## Referenz und Belege

| Dokument | Inhalt |
|---|---|
| [Arti-Backend-Notizen](../../arti-backend-notes.md) | Fähigkeiten, Grenzen, Live-Testergebnisse und die Messungen zum Pool mit eindeutigen Exits |
| [C-Tor-Backend-Notizen](../../ctor-backend-notes.md) | Prozessmodell, Exit-Auswahl pro Endpunkt, Grenzen, Live-Verifizierung |
| [Soak-Ergebnisse](../../soak-results.md) | Kapazitätsrampe mit echtem Tor (10, 25, 50 Endpunkte) und ein Mini-Soak von 12 bis 15 Minuten; gefundene Fehler. Kein 24-h-Ergebnis |
| [Eindeutigkeit](../../uniqueness.md) | Modell und Messungen dazu, wie gut „verschiedene Exit-IPs“ gelten |
| [Performance](../../performance.md) | Benchmark-Methodik und Ergebnisse mit dem Mock-Backend (nicht die Tor-Performance) |
| [Statistics](statistics.md) | Beschreibung der Statistikfunktion |
| [Linux-Verifizierung](../../linux-verification.md) | x86_64-Build (emuliert), Pakete, Installationen in sauberen Containern, Docker-Image, systemd |
| [macOS-Verifizierung](../../macos-verification.md) | DMG, Signierung, einzelne Instanz |
| [Windows-Build-Notizen](../../windows-build-notes.md) | Windows wird nur cross-kompiliert; nie ausgeführt |
| [Barrierefreiheit](../../accessibility.md) | WCAG-2.2-AA-Prüfungen und offene Punkte der Desktop-Oberfläche |
| [CSP](../../csp.md) | Content Security Policy der Desktop-Oberfläche |
| [Updater](../../updater.md) | Entwurf der signierten automatischen Aktualisierung; inaktiv, bis Schlüssel konfiguriert sind |
| [Roadmap](../../roadmap.md) | Phasen, was erledigt ist, was noch aussteht |
| [Changelog](../../../CHANGELOG.md) | Was sich geändert hat |

(Alle Dokumente in dieser Tabelle liegen nur auf Englisch vor, außer Statistics.)



## Terminologie

Diese Begriffe sind in Cirquoras Code, Oberfläche und Dokumenten niemals austauschbar: **Proxy-Endpunkt** (proxy endpoint; ein lokaler Listener), **Tor-Client** (Tor client; die gemeinsam genutzte Engine-Instanz), **Circuit** (ein Pfad durch Tor-Relays), **Stream** (eine einzelne weitergeleitete Verbindung), **Exit-Relay** (exit relay; das letzte Relay), **Exit-IP** (exit IP; was das Ziel sieht; eine Beobachtung). Siehe [architecture.md](architecture.md#terminologie).

## Übersetzungen

Englisch ist die Quelle. Übersetzungen spiegeln diesen Baum unter `docs/i18n/<code>/` für `zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko`; sie können dem englischen Text hinterherhinken, der bei jeder Abweichung maßgeblich ist. Die Screenshots in `docs/assets/` werden gemeinsam genutzt.

## Konventionen

- Gemessene Fakten sind mit dem versehen, was gemessen wurde, wo und wie; ungetestete Plattformen sind als solche gekennzeichnet.
- Screenshots stammen vom Entwicklungs-Backend der Oberfläche und zeigen Beispieldaten, sofern eine Bildunterschrift nichts anderes sagt.
- Kein offizielles Produkt des Tor Project; „Tor“ ist eine Marke des Tor Project, Inc.
