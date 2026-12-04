> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Erste Schritte

Cirquora ist **Pre-Alpha und hat noch keine Releases**: Sie bauen es aus dem Quellcode. Diese Seite führt Sie von einem frischen Checkout zu einem funktionierenden lokalen Proxy. Nur macOS (Apple Silicon) ist für die Desktop-App verifiziert; der Daemon und die CLI wurden zusätzlich in Linux-Containern ausgeführt; für andere Systeme sind die Schritte das, was die Build-Werkzeuge dokumentieren, und als ungetestet gekennzeichnet.

## Inhalt

- [Was Sie benötigen](#was-sie-benötigen)
- [Installation je Betriebssystem](#installation-je-betriebssystem)
- [Pfad 1: Desktop-App](#pfad-1-desktop-app)
- [Pfad 2: Daemon und CLI](#pfad-2-daemon-und-cli)
- [Docker](#docker)
- [Als Dienst betreiben (systemd)](#als-dienst-betreiben-systemd)
- [Ihre erste Anfrage](#ihre-erste-anfrage)
- [Wo die Daten liegen](#wo-die-daten-liegen)
- [Deinstallation](#deinstallation)
- [Nächste Schritte](#nächste-schritte)

## Was Sie benötigen

| Werkzeug | Version | Wofür |
|---|---|---|
| Rust | stable (siehe `rust-toolchain.toml`); MSRV 1.94 | alles |
| Node.js | aktuelle LTS | Desktop-Oberfläche |
| Tauri CLI | `^2` (`cargo install tauri-cli --version "^2" --locked`) | Desktop-App |
| `tor`-Binärdatei, >= 0.4.7 | optional | nur wenn Sie das C-Tor-Backend wählen |
| `curl` | beliebig | zum Ausprobieren des Proxys |

Das Standard-Backend ist **Arti**, das einkompiliert ist; eine separate Tor-Installation ist nicht nötig.

## Installation je Betriebssystem

| Betriebssystem | Status | Hinweise |
|---|---|---|
| macOS (Apple Silicon) | **Verifiziert** (Entwicklungsplattform) | Xcode Command Line Tools. Daemon, CLI und ein Debug-Build der Desktop-App wurden ausgeführt. Intel-macOS: ungetestet. |
| Linux (x86_64, ARM64) | Daemon und CLI in Debian-12-Containern ausgeführt (live mit Arti; x86_64 unter Emulation); Desktop-App unter Xvfb gestartet; **keine echte Desktop-Sitzung** | Eine C-Toolchain und `pkg-config`; die Desktop-App benötigt zusätzlich die Entwicklungspakete für WebKitGTK 4.1, libsoup 3, librsvg und appindicator (siehe die [Tauri-2-Voraussetzungen](https://v2.tauri.app/start/prerequisites/)). Daemon und CLI benötigen keine GUI-Pakete. |
| Windows 10/11 (x86_64, ARM64) | Nur cross-kompiliert, **nie ausgeführt** | MSVC Build Tools und die WebView2-Runtime für die Desktop-App. Der IPC-Transport über Named Pipes wurde nie unter Windows ausgeführt. |

Vorgefertigte Installer (DMG, NSIS, MSI, AppImage, DEB, RPM) sind Ziel des Release-Workflows, aber **es wurde kein Release veröffentlicht**. Siehe [installing.md](installing.md) für die Verifizierungsmatrix und [release-process.md](../../release-process.md) (englisch).

Quellcode beziehen:

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## Pfad 1: Desktop-App

```sh
cd apps/desktop/ui && npm ci          # einmalig
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # einmalig
cargo tauri dev                       # Entwicklungsfenster
cargo tauri build                     # Plattform-Bundle (siehe docs/building.md)
```

0. Optional: Der erste Bildschirm ist **Home**. Wählen Sie *Proxy pool* und drücken Sie **Connect**, um die Engine und Ihre Proxys in einem Schritt zu starten. *Whole system* benötigt den privilegierten Helper (helper) und ist experimentell ([system-mode.md](system-mode.md)).
1. Öffnen Sie **Overview** und drücken Sie **Start engine**. Arti führt den Bootstrap beim ersten Lauf in wenigen Sekunden bis knapp unter einer Minute durch.
2. Öffnen Sie **Proxies -> New proxy**, vergeben Sie einen Namen, drücken Sie **Suggest free port** und legen Sie ihn an. Für einen ganzen Pool nutzen Sie den Pfeil neben **New proxy** -> **New group of proxies...** und legen bis zu 200 auf einmal an (siehe [Einen Pool anlegen](user-guide.md#einen-pool-anlegen)).
3. Drücken Sie das Wiedergabesymbol in seiner Zeile. Der Status wechselt von Starting über Ready zu Healthy; Exit-IP und Land erscheinen nach der ersten Probe.
4. Kopieren Sie den Endpunkt (`127.0.0.1:PORT`) aus dem Zeilenmenü oder dem Inspector und verwenden Sie ihn als SOCKS5- oder HTTP-Proxy.

Betriebsmodus (Settings -> General): **Desktop** stoppt alle Endpunkte, wenn Sie das Fenster schließen; **Background** startet einen Daemon, der sie weiterlaufen lässt, und das Fenster kommuniziert dann per IPC mit ihm. Eine Änderung gilt ab dem nächsten Start. Die vollständige Tour finden Sie im [Benutzerhandbuch](user-guide.md).

## Pfad 2: Daemon und CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # Vordergrund; Ctrl-C oder `cirquora daemon stop` zum Beenden
```

In einem anderen Terminal:

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # Endpunkte aus einem Profil anlegen (siehe unten)
cirquora start --all                    # startet auch die Tor-Engine, falls sie gestoppt ist
cirquora list
```

`start --all` gibt pro Endpunkt eine Zeile aus (`ok    pool-1 (127.0.0.1:10801) -> ready`); wenige Sekunden später zeigt `list` sie als `healthy` mit Exit-Land, Exit-IP und `unique`. Rotieren Sie einen mit `cirquora rotate pool-1`. Die Befehle in diesem Abschnitt und in der [CLI-Referenz](cli.md) wurden gegen einen echten Daemon ausgeführt (Mock-Engine, Fake-Exit-IPs).

Die CLI hat keinen Befehl zum „Anlegen eines Endpunkts“: Endpunkte werden in der Oberfläche oder durch den Import eines Profils angelegt. Ein minimales Profil mit drei Endpunkten:

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

Validieren Sie es zuerst mit `cirquora config validate pool.json` oder `config import pool.json --dry-run`. Die Profilfelder stehen in der [Konfigurationsreferenz](configuration.md). Ports müssen 1024 oder höher sein.

Die Daemon-Flags sind `--data-dir`, `--engine`, `--tor-bin`, `--socket`, `--log` (RUST_LOG-Syntax). Der Daemon, die CLI und die Desktop-App beachten alle `CIRQUORA_SOCKET` (Vorrang: Flag `--socket`, dann die Variable, dann der benutzerspezifische Standard), sodass eine einzige exportierte Variable sie in Einklang hält. Die Engine entspricht standardmäßig der in den Einstellungen gespeicherten (bei einer frischen Installation Arti). Für das C-Tor-Backend siehe [Ein Backend wählen](#ein-backend-wählen).

### Ein Backend wählen

```sh
cirquora config set engine c_tor     # oder: arti
```

C Tor benötigt eine separat installierte `tor`-Binärdatei (0.4.7 oder neuer; `brew install tor`, `apt install tor`, ...). Cirquora sucht sie in dieser Reihenfolge bei `cirquora-daemon --tor-bin PATH` (verwenden Sie es mit `--engine ctor`, das die Engine ohne Unterstrich schreibt), in der Umgebungsvariable `CIRQUORA_TOR_BIN` (ein absoluter Pfad zu einer nicht weltweit beschreibbaren ausführbaren Datei) und dann in `PATH`. Fehlt sie, endet die Engine beim Start in *Failed*, zum Beispiel mit `engine error: tor binary /nonexistent/tor: No such file or directory`, und `cirquora status` zeigt es an; die Endpunkte bleiben gestoppt, bis Sie das beheben und die Engine erneut starten. Stoppen und starten Sie die Engine (oder starten Sie den Daemon neu), nachdem Sie dies geändert haben. C Tor legt seinen Zustand in `<data_dir>/ctor` ab. Die Unterschiede stehen im [Vergleich](README.md#arti-vs-c-tor) im README.

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

Das Image läuft als uid 10001, nutzt `/var/lib/cirquora` als Datenverzeichnis und `/run/cirquora/cirquora.sock` als Socket und hat einen `HEALTHCHECK`, der `cirquora status` ausführt. Eine Compose-Beispieldatei ist [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml).

**Endpunkte vom Host aus erreichen.** Endpunkte lauschen auf `127.0.0.1` *innerhalb des Containers*, den der Host nicht erreichen kann. Um sie vom Host aus zu nutzen, müssen Sie dem Endpunkt eine Listen-Adresse außerhalb von Loopback mit `allow_external: true` und einen `auth`-Eintrag geben (das Passwort wird aus dem Schlüsselbund oder aus `CIRQUORA_SECRET_<REF>` gelesen, siehe [Konfiguration](configuration.md#geheimnisse)), den Port veröffentlichen und **den veröffentlichten Port an den Loopback des Hosts binden** (`-p 127.0.0.1:10801:10801`). Veröffentlichen Sie Proxy-Ports nicht auf allen Schnittstellen. Das Docker-Image wurde einmal mit der (inzwischen nur noch für die Entwicklung gedachten) Mock-Engine gebaut und per Smoke-Test geprüft; der Betrieb gegen echtes Tor in einem Container wurde hier nicht verifiziert.

## Als Dienst betreiben (systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service) ist eine gehärtete Beispiel-Unit: eigener Benutzer `cirquora`, `StateDirectory`, ein `RuntimeDirectory` für den Socket, Sandboxing-Optionen. Sie wurde **auf keinem echten systemd-Host ausgeführt**. Prüfen Sie sie, installieren Sie die Binärdatei an dem in `ExecStart` verwendeten Pfad und passen Sie sie an.

## Ihre erste Anfrage

Verwenden Sie `socks5h` (das `h` bewirkt, dass curl den Hostnamen an den Proxy sendet, sodass DNS am Exit-Relay aufgelöst wird):

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

Für einen HTTP-CONNECT-Endpunkt: `curl -x http://127.0.0.1:10803 https://api.ipify.org`. Weitere Rezepte (Browser, Python, Node, proxychains, Container) stehen in [using-with-other-software.md](using-with-other-software.md).

## Wo die Daten liegen

| Betriebssystem | Standard-Datenverzeichnis |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora` (meist `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

Überschreiben Sie es mit `CIRQUORA_DATA_DIR` oder dem `--data-dir` des Daemons. Es enthält `cirquora.db` (Einstellungen, Endpunkte, Gruppen, begrenztes Aktivitätslog), den Engine-Zustand (`arti/` oder `ctor/`), `api-token` (nur wenn die API aktiviert ist) und für die Desktop-App `shell.json`. Der IPC-Socket liegt an einem benutzerspezifischen Laufzeitort (oder unter `--socket`). `cirquora config path` gibt die Sicht der CLI auf diese Pfade aus; beachten Sie, dass sie einen mit eigenem `--data-dir` gestarteten Daemon nicht kennt.

## Deinstallation

Stoppen Sie den Daemon (`cirquora daemon stop`), löschen Sie die Anwendung und ihr Datenverzeichnis. Im Schlüsselbund des Betriebssystems gespeicherte Listener-Passwörter verwenden den Dienstnamen `dev.cirquora.app`; löschen Sie diese Einträge separat.

## Nächste Schritte

- [Benutzerhandbuch](user-guide.md): jeder Bildschirm (Home, Lanes, Statistics, ...), eindeutige IPs und Rotation, Geo-Profile.
- [Whole-system mode](system-mode.md) (experimentell): den ganzen Computer mit einem Kill Switch über Tor leiten. Benötigt einen privilegierten Helper; nur in einem Linux-Container-Labor verifiziert, nie unter macOS oder Windows.
- [Den Pool mit anderer Software nutzen](using-with-other-software.md).
- [Fehlerbehebung](troubleshooting.md) und [FAQ](faq.md).
