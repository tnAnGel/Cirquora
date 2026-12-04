# Cirquora installieren

> Aus dem englischen Original übersetzt: [INSTALL.md](../../../INSTALL.md). Bei Abweichungen gilt die englische Fassung.

Es gibt zwei Wege: eine fertige Datei von der Releases-Seite herunterladen (am einfachsten) oder selbst aus dem Quellcode bauen. Wählen Sie einen.

> Cirquora ist in der Beta (0.9.8). Die Installationsprogramme sind nicht signiert, daher warnen macOS und Windows beim ersten Start. Das ist normal; wie Sie die Warnung umgehen, steht in Schritt 3 des ersten Wegs.

## Inhalt

- [Weg 1: Release herunterladen](#weg-1-release-herunterladen)
- [Weg 2: aus dem Quellcode bauen](#weg-2-aus-dem-quellcode-bauen)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [Starten und prüfen, ob es funktioniert](#starten-und-prüfen-ob-es-funktioniert)
- [Nur Kommandozeile (ohne Fenster)](#nur-kommandozeile-ohne-fenster)
- [Es hat nicht geklappt](#es-hat-nicht-geklappt)
- [Deinstallation](#deinstallation)

## Weg 1: Release herunterladen

1. Öffnen Sie die [Releases-Seite](https://github.com/tnAnGel/Cirquora/releases) und nehmen Sie die neueste Version. Ist die Seite leer, gibt es noch kein Release: Nutzen Sie [Weg 2](#weg-2-aus-dem-quellcode-bauen).
2. Laden Sie unter **Assets** die Datei für Ihr System herunter:

   | System | Datei |
   |---|---|
   | macOS, Apple Silicon (M1 und neuer) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM: `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, beliebig | `cirquora-<version>-linux-x86_64.AppImage` |

   Sie wissen nicht, welchen Mac Sie haben? Apple-Menü → **Über diesen Mac**: „Apple M1/M2/M3…“ bedeutet arm64, „Intel“ bedeutet x86_64.
3. Installieren Sie es. Weil die Datei nicht signiert ist, fragt Ihr System einmal nach einer Bestätigung:
   - **macOS:** Öffnen Sie das DMG, ziehen Sie Cirquora in „Programme“ und versuchen Sie, es zu öffnen. Wenn macOS es verweigert, gehen Sie zu **Systemeinstellungen → Datenschutz & Sicherheit**, scrollen Sie nach unten und klicken Sie auf **Trotzdem öffnen**. Wenn es heißt, die App sei „beschädigt“, führen Sie einmal im Terminal den folgenden Befehl aus und öffnen Sie sie erneut:
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** Starten Sie die Setup-Datei. Wenn „Der Computer wurde durch Windows geschützt“ erscheint, klicken Sie auf **Weitere Informationen → Trotzdem ausführen**.
   - **Linux:** Für eine `.deb` führen Sie `sudo apt install ./cirquora-<version>-linux-x86_64.deb` aus. Für eine `.rpm` führen Sie `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm` aus. Ein AppImage machen Sie ausführbar und starten es:
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. Optional: Prüfen Sie den Download. Legen Sie `SHA256SUMS` aus demselben Release neben die Datei und führen Sie `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS) oder `sha256sum -c SHA256SUMS --ignore-missing` (Linux) aus. Details und den Weg für Windows finden Sie in [docs/installing.md](../../installing.md).

## Weg 2: aus dem Quellcode bauen

Sie arbeiten in einem Terminal. Unter macOS ist das **Terminal** (Programme → Dienstprogramme), unter Windows die **Eingabeaufforderung** oder PowerShell, unter Linux das, was Sie haben. Kopieren Sie die Befehle einzeln; Zeilen, die mit `#` beginnen, sind Kommentare.

### Was Sie zuerst brauchen

| Werkzeug | Version | So bekommen Sie es |
|---|---|---|
| Git | beliebig | macOS: kommt mit den Command Line Tools unten. Linux: `sudo apt install git`. Windows: `winget install Git.Git`. |
| Rust | 1.94 oder neuer | [rustup.rs](https://rustup.rs): Führen Sie das dort gezeigte Einzeiler-Installationsprogramm aus und öffnen Sie dann ein neues Terminal. Prüfen mit `rustc --version`. |
| Node.js | 20.19 oder neuer, oder 22 LTS | [nodejs.org](https://nodejs.org) (die LTS-Schaltfläche). Prüfen mit `node --version`. Node 18 funktioniert nicht. Nur die Desktop-App braucht es. |

Danach die Systembestandteile je nach Betriebssystem.

### macOS

```sh
xcode-select --install            # Compiler und git; überspringen, wenn es heißt, es sei schon installiert
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Mit `--yes` darf das Skript die fehlenden Build-Hilfsprogramme selbst installieren (das Tauri-Werkzeug und die Web-Abhängigkeiten). Der erste Build dauert eine Weile, weil alles von Grund auf kompiliert wird (15 bis 30 Minuten sind normal). Das Skript zeigt einen Fortschrittsbalken statt der Build-Ausgabe; das vollständige Log jedes Schritts liegt in `dist/logs/`.

Ergebnis: `dist/<version>/macos-<arch>/` enthält die App (`Cirquora.app` und eine `.dmg`), das Kommandozeilenwerkzeug `cirquora` und `cirquora-daemon`. Öffnen Sie die App per Doppelklick oder im Terminal:

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

Installieren Sie zuerst die Build-Pakete (Debian/Ubuntu; für andere Distributionen siehe [docs/building.md](../../building.md)):

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

Dann bauen:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Ergebnis: `dist/<version>/linux-<arch>/` enthält `.deb`, `.AppImage` (und `.rpm`, wenn `rpm` installiert ist), `cirquora` und `cirquora-daemon`. Installieren Sie die `.deb` wie in Weg 1 oder starten Sie das AppImage.

Brauchen Sie kein Fenster (zum Beispiel auf einem Server)? Dann brauchen Sie weder die GTK-Pakete noch Node. Siehe [Nur Kommandozeile](#nur-kommandozeile-ohne-fenster).

### Windows

Windows wurde noch nicht getestet, daher kann dieser Weg kleine Korrekturen brauchen. Bitte melden Sie alles, was fehlschlägt.

1. Installieren Sie die **Visual Studio Build Tools** mit der Workload „Desktopentwicklung mit C++“:
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11 hat die WebView2-Runtime schon; unter Windows 10 müssen Sie sie eventuell von [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/) holen.
2. Installieren Sie Rust (mit der MSVC-Toolchain, die der Standard ist) und Node.js wie in der Tabelle oben und öffnen Sie eine **neue** Eingabeaufforderung.
3. Bauen:
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   Ergebnis: `dist\<version>\windows-<arch>\` mit dem Installationsprogramm (`.exe`, `.msi`), `cirquora.exe` und `cirquora-daemon.exe`. Windows-Builds haben keinen Whole-system mode, nur den Proxy-Pool.

Bricht der Build mit der Fehlermeldung „path too long“ (Pfad zu lang) ab, aktivieren Sie einmalig lange Pfade: `git config --global core.longpaths true`, und klonen Sie in einen kurzen Ordner wie `C:\src`.

### Weitere Build-Optionen

```sh
scripts/build.sh --list                          # was dieser Computer bauen kann
scripts/build.sh --component daemon,cli          # nur die Kommandozeilenteile (kein Node, keine GUI-Pakete)
scripts/build.sh linux-x86_64 --component daemon,cli   # Cross-Build für ein anderes System
scripts/build.sh check                           # Formatierung, Lint und alle Tests
```

Mehr: [docs/building.md](../../building.md) und [docs/cross-compilation.md](../../cross-compilation.md).

## Starten und prüfen, ob es funktioniert

1. Starten Sie die App. Erstellen Sie unter **Proxies → New proxy** einen Proxy und starten Sie ihn (oder drücken Sie **Connect** auf **Home**). Warten Sie, bis sein Status *Running* ist und eine Exit-IP und ein Land angezeigt werden.
2. Kopieren Sie seine Adresse (zum Beispiel `127.0.0.1:45801`) und probieren Sie sie im Terminal aus:
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   Die Antwort sollte `"IsTor":true` enthalten. Das `h` in `socks5h` ist wichtig: Es sorgt dafür, dass auch die Namensauflösung über Tor läuft.
3. Um ihn in einem Browser oder einem anderen Programm zu nutzen, tragen Sie dieselbe SOCKS5-Adresse in den Proxy-Einstellungen dieses Programms ein. Siehe [docs/using-with-other-software.md](../../using-with-other-software.md).

Der **Whole-system mode** (der gesamte Datenverkehr des Computers) ist experimentell und braucht eine einmalige Installation eines Helpers mit Administratorpasswort. Lesen Sie zuerst [docs/system-mode.md](../../system-mode.md). Er wurde nur unter Linux verifiziert; verlassen Sie sich unter macOS oder Windows noch nicht darauf.

## Nur Kommandozeile (ohne Fenster)

Für einen Server oder einen schnellen Test brauchen Sie die Desktop-App nicht:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # startet im Hintergrund dieses Terminals
target/release/cirquora status
```

Als Dienst betreiben: [systemd und Docker in docs/getting-started.md](../../getting-started.md).

## Es hat nicht geklappt

| Symptom | Lösung |
|---|---|
| `command not found: cargo` oder `rustc` | Öffnen Sie nach der Rust-Installation ein **neues** Terminal oder führen Sie `source ~/.cargo/env` aus. |
| `rustc` zu alt, „requires rustc 1.94“ | `rustup update stable` |
| Node- oder Vite-Fehler wie `styleText is not a function` | Node ist zu alt. Installieren Sie Node 20.19+ oder 22 LTS. |
| Linux: `Package webkit2gtk-4.1 was not found` | Die GTK/WebKit-Pakete aus dem Linux-Schritt fehlen. |
| macOS: Die App „ist beschädigt“ oder „kann nicht geöffnet werden“ | Der `xattr`-Befehl oder **Trotzdem öffnen** aus Weg 1, Schritt 3. |
| Der Build ist mittendrin fehlgeschlagen | Öffnen Sie das in der Fehlermeldung genannte Log `dist/logs/<step>.log`; die letzten Zeilen zeigen den Grund. Starten Sie das Skript erneut: Fertige Teile werden wiederverwendet. |
| Zu wenig Speicher beim Linken | Schließen Sie andere Programme; bei weniger als 8 GB RAM bauen Sie nur `--component daemon,cli`. |

Mehr: [docs/troubleshooting.md](../../troubleshooting.md). Wenn Sie nicht weiterkommen, öffnen Sie ein [Issue](https://github.com/tnAnGel/Cirquora/issues) mit Betriebssystem, Befehl und den letzten Zeilen des Logs.

## Deinstallation

Löschen Sie die App auf dem üblichen Weg (Programme unter macOS, *Apps* unter Windows, `sudo apt remove cirquora` unter Linux). Wenn Sie den Hintergrunddienst für den Whole-system mode installiert haben, entfernen Sie ihn zuerst in den **Settings** der App oder führen Sie `cirquora system restore` aus; die genauen Schritte stehen in [docs/installing.md](../../installing.md#uninstalling). Ihre Daten (Proxys und Statistiken) liegen im dort genannten Benutzerdatenordner; löschen Sie ihn für eine vollständige Bereinigung.
