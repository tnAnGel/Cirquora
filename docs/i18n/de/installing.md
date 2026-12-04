> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Installation

Status: **Es existieren noch keine Releases.** Cirquora ist Pre-Alpha, daher bauen Sie aus dem Quellcode (siehe [getting-started.md](getting-started.md) und [building.md](../../building.md), englisch). Diese Seite legt fest, was veröffentlicht werden wird, wie man es verifiziert, und enthält die Verifizierungsmatrix der Plattformen. Betrachten Sie keine Plattform als unterstützt, solange sie unten nicht als „verified“ erscheint. Der Whole-system mode (experimentell) hat weiter unten eine eigene Matrix.

## Inhalt

- [Verifizierungsmatrix](#verifizierungsmatrix)
- [Downloads verifizieren](#downloads-verifizieren)
- [Hinweise je Plattform](#hinweise-je-plattform)
- [Headless / Docker / systemd](#headless--docker--systemd)
- [Speicherorte der Daten](#speicherorte-der-daten)
- [Deinstallation](#deinstallation)

## Verifizierungsmatrix

„Verified“ bedeutet: Ein Build wurde vom Release-Workflow erzeugt, auf echter Hardware oder einer sauberen VM dieser Plattform installiert, und die Kernszenarien (Daemon/App starten, einen Endpunkt anlegen, eine Anfrage über das Mock- oder das echte Backend leiten, sauber stoppen) wurden ausgeführt. Auf keiner Plattform wurde bisher ein **Installer-Paket** verifiziert. Unabhängig von Paketen wurden Quellcode-Builds unter macOS (Apple Silicon) ausgeführt: der Daemon, die CLI, beide Tor-Backends gegen das Live-Netzwerk und ein Debug-Build der Desktop-App.

| Plattform | Architektur | Paket | Status |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS, MSI | untested |
| Windows 11 | ARM64 | NSIS, MSI | untested |
| macOS | Apple Silicon | DMG | headless gebaut; DMG eingehängt, App aus einer Kopie gestartet, Engine erreichte Ready, sauberes Beenden; nur ad hoc signiert (siehe [macos-verification.md](../../macos-verification.md), englisch); Endpunkt-über-Proxy in der verpackten App nicht geprüft |
| macOS | Intel | DMG | untested |
| Linux | x86_64 | AppImage, DEB, RPM | in sauberen amd64-Containern unter Emulation gebaut und installiert (Debian 12, Ubuntu 24.04, Fedora; AppImage entpackt), die App startete unter Xvfb und führte den Arti-Bootstrap aus; **keine echte x86_64-Hardware, keine echte Desktop-Sitzung** ([linux-verification.md](../../linux-verification.md), englisch) |
| Linux | ARM64 | AppImage, DEB, RPM | DEB gebaut (Debian-12-arm64-Container, 15,7 MiB) und die wie installiert aufgebaute Binärdatei startete unter Xvfb; AppImage/RPM untested |
| Linux | x86_64 | Headless-Daemon-Binärdatei | von macOS cross-gebaut und in einem amd64-Container gebaut; lief mit Live-Arti in sauberen Containern (`IsTor:true` über zwei Endpunkte); nicht auf echter Hardware |
| Linux | ARM64 | Headless-Daemon-Binärdatei | Quellcode-Build, CLI, Mock-Engine und Live-Arti-Lauf in einem Debian-12-Container verifiziert (als root und als unprivilegierter Benutzer); kein Paket |
| Docker | linux/arm64 und linux/amd64 | Image | auf beiden gebaut, gesund und gestartet (amd64 unter Emulation); `--read-only` erfordert `--tmpfs /tmp`; echter Tor-Verkehr durch einen Container nicht getestet |

### Was die Linux-Pakete enthalten

Das **DEB und das RPM enthalten nur die Desktop-Binärdatei** (`/usr/bin/cirquora-desktop`, Symbole, die Desktop-Datei und ein GStreamer-Plugin). Sie enthalten **nicht** die CLI `cirquora`, den `cirquora-daemon` oder den Helper des Whole-system mode (`cirquora-netd`, `cirquora-restore`). Mit ihnen installiert liegt `cirquora` nicht auf Ihrem PATH: Bauen Sie die CLI und den Daemon aus dem Quellcode (`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`) oder nutzen Sie die Binärdateien aus `scripts/build.sh`. Die Desktop-App bettet ihren eigenen Manager ein und funktioniert daher ohne den Daemon; die CLI benötigt einen Daemon, nutzen Sie also den Betriebsmodus Background mit einem separat installierten `cirquora-daemon` ([getting-started.md](getting-started.md)). Das Feld des Paketbetreuers (maintainer) ist ein Platzhalter.

### Matrix des Whole-system mode (experimentell)

Der Helper ist noch nicht Teil eines Pakets; siehe [system-mode-install.md](../../system-mode-install.md) und [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources) (beide englisch).

| Plattform | Backend | Status |
|---|---|---|
| Linux | nftables, Policy-Routing, `ip tuntap` | Durch Ausführung in einem Docker-Leak-Labor verifiziert (Debian 12, Paketmitschnitt-Orakel); Installer-Skripte in Containern geprüft; **nie auf einer echten Maschine oder NIC** ([system-mode-linux.md](../../system-mode-linux.md), englisch) |
| macOS | pf, utun, `networksetup` | Nur kompiliert, Dry-Run- und Unit-Tests; **nie gegen ein echtes System ausgeführt** ([system-mode-macos.md](../../system-mode-macos.md), englisch) |
| Windows | WFP, Wintun | Nur kompiliert, Fixture- und Dry-Run-Tests; **nie ausgeführt** ([system-mode-windows.md](../../system-mode-windows.md), englisch) |

## Downloads verifizieren

Jedes Release wird `SHA256SUMS` und CycloneDX-SBOMs (Rust und npm) enthalten.

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

Neben den Dateien veröffentlichte Prüfsummen schützen vor Beschädigung, nicht vor einer kompromittierten Release-Seite. Code-Signatur-Signaturen (Windows Authenticode, Apple Notarization) werden in den Release Notes nur erwähnt, wenn die entsprechenden Zugangsdaten tatsächlich verwendet wurden.

## Hinweise je Plattform

- **Windows**: Die Tauri-App hängt von der WebView2-Runtime ab. Nicht signierte Builds lösen SmartScreen-Warnungen aus.
- **macOS**: Nicht signierte oder nicht notarisierte Builds werden von Gatekeeper blockiert, bis sie ausdrücklich erlaubt werden.
- **Linux**: AppImage benötigt FUSE (oder Extraktion); DEB/RPM erfordern die Laufzeitpakete für WebKitGTK 4.1 (das DEB deklariert `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`). Ohne D-Bus-Sitzungsbus protokolliert die App eine Warnung und startet ohne Schutz vor Mehrfachinstanzen; ohne Secret Service (GNOME Keyring/KWallet/KeePassXC) schlägt das Speichern von Proxy-Zugangsdaten im Schlüsselbund mit einer umsetzbaren Meldung fehl, nutzen Sie `CIRQUORA_SECRET_<REF>`. Der IPC-Socket weicht auf `/tmp/cirquora-<uid>/` aus, wenn `XDG_RUNTIME_DIR` nicht gesetzt ist.

## Headless / Docker / systemd

Beispiele liegen in `deploy/` (`cirquora.service`, `docker-compose.example.yml`). Das Docker-Image wurde auf arm64 und amd64 gebaut und gestartet (die Arti-Engine führte den Bootstrap aus); ein `--read-only`-Container erfordert `--tmpfs /tmp`. Die systemd-Units bestehen `systemd-analyze verify` und liefen in einem Debian-12-Container mit systemd (arm64, emuliertes amd64 mit einem Rosetta-Drop-in), wurden aber auf keinem echten systemd-Host ausgeführt. Eine Unit auf Benutzerebene ist `deploy/cirquora.user.service`; ein Installer für einen macOS-LaunchAgent ist `scripts/macos/install-service.sh` (verifiziert); siehe [service-install.md](../../service-install.md) (englisch). Hinweise:

- Container: Loopback innerhalb eines Containers ist vom Host nicht erreichbar; das Veröffentlichen von Ports auf den Host macht Endpunkte über Loopback hinaus zugänglich und erfordert das ausdrückliche Opt-in für externen Zugriff mit Authentifizierung (siehe [design-notes.md](../../design-notes.md#security-boundaries)). Binden Sie den veröffentlichten Port auf dem Host an `127.0.0.1`.
- Betreiben Sie ihn als unprivilegierter Benutzer; die systemd-Unit wendet Sandboxing-Optionen an.

## Speicherorte der Daten

Zur Laufzeit je nach Plattformkonvention aufgelöst (Application Support unter macOS, `%APPDATA%` unter Windows, XDG-Verzeichnisse unter Linux). `CIRQUORA_DATA_DIR` überschreibt. `cirquora config path` gibt die Sicht der CLI auf die Pfade aus (siehe [getting-started.md](getting-started.md#wo-die-daten-liegen)).

## Deinstallation

Entfernen Sie die Anwendung und ihr Datenverzeichnis. Im Schlüsselbund des Betriebssystems unter dem Cirquora-Dienstnamen gespeicherte Geheimnisse sollten Sie separat löschen. Haben Sie den Helper des Whole-system mode installiert, trennen Sie zuerst (oder `cirquora system restore`) und führen Sie dann den Deinstaller des Helpers aus (`scripts/system/uninstall-linux.sh`, `uninstall-macos.sh` oder das Windows-Skript), der das Netzwerk wiederherstellt, bevor er irgendetwas entfernt ([system-mode-install.md](../../system-mode-install.md), englisch).
