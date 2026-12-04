# Installing Cirquora

Two ways: download a ready-made file from the Releases page (easiest), or build it yourself from the source code. Pick one.

> Cirquora is in beta (0.9.8). The installers are not signed, so macOS and Windows will warn you on the first start. That is expected, and step 3 of the first way shows how to get past it.

## Contents

- [Way 1: download a release](#way-1-download-a-release)
- [Way 2: build from source](#way-2-build-from-source)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [Run it and check that it works](#run-it-and-check-that-it-works)
- [Command line only (no window)](#command-line-only-no-window)
- [Something went wrong](#something-went-wrong)
- [Uninstall](#uninstall)

## Way 1: download a release

1. Open the [Releases page](https://github.com/tnAnGel/Cirquora/releases) and take the newest version. If the page is empty, there is no release yet: use [Way 2](#way-2-build-from-source).
2. Under **Assets**, download the file for your system:

   | System | File |
   |---|---|
   | macOS, Apple Silicon (M1 and later) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM: `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, any | `cirquora-<version>-linux-x86_64.AppImage` |

   Not sure about your Mac? Apple menu → **About This Mac**: "Apple M1/M2/M3…" means arm64, "Intel" means x86_64.
3. Install it. Because the file is unsigned, your system asks for confirmation once:
   - **macOS:** open the DMG, drag Cirquora to Applications, and try to open it. When macOS refuses, go to **System Settings → Privacy & Security**, scroll down and click **Open Anyway**. If it says the app is "damaged", run this once in Terminal and open it again:
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** run the setup file. When "Windows protected your PC" appears, click **More info → Run anyway**.
   - **Linux:** for a `.deb`, run `sudo apt install ./cirquora-<version>-linux-x86_64.deb`. For a `.rpm`, run `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`. For an AppImage, make it executable and start it:
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. Optional: check the download. Put `SHA256SUMS` from the same release next to the file and run `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS) or `sha256sum -c SHA256SUMS --ignore-missing` (Linux). Details and the Windows way are in [docs/installing.md](docs/installing.md).

## Way 2: build from source

You will use a terminal. On macOS it is **Terminal** (Applications → Utilities), on Windows **Command Prompt** or PowerShell, on Linux whatever you have. Copy the commands one by one; lines starting with `#` are comments.

### What you need first

| Tool | Version | How to get it |
|---|---|---|
| Git | any | macOS: comes with the Command Line Tools below. Linux: `sudo apt install git`. Windows: `winget install Git.Git`. |
| Rust | 1.94 or newer | [rustup.rs](https://rustup.rs): run the one-line installer shown there, then open a new terminal. Check with `rustc --version`. |
| Node.js | 20.19 or newer, or 22 LTS | [nodejs.org](https://nodejs.org) (the LTS button). Check with `node --version`. Node 18 does not work. Only the desktop app needs it. |

Then the system parts, per OS.

### macOS

```sh
xcode-select --install            # compilers and git; skip if it says it is already installed
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes` lets the script install the missing build helpers itself (the Tauri tool and the web dependencies). The first build takes a while, because everything is compiled from scratch (15 to 30 minutes is normal). The script prints a progress bar instead of build noise; the full log of every step is in `dist/logs/`.

Result: `dist/<version>/macos-<arch>/` contains the app (`Cirquora.app` and a `.dmg`), the `cirquora` command-line tool and `cirquora-daemon`. Open the app by double-clicking, or from the terminal:

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

Install the build packages first (Debian/Ubuntu; for other distributions see [docs/building.md](docs/building.md)):

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

Then build:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Result: `dist/<version>/linux-<arch>/` contains `.deb`, `.AppImage` (and `.rpm` if `rpm` is installed), `cirquora` and `cirquora-daemon`. Install the `.deb` as in Way 1, or run the AppImage.

No window needed (a server, for example)? You do not need the GTK packages or Node. See [Command line only](#command-line-only-no-window).

### Windows

Windows has not been tested yet, so this path may need small fixes. Please report anything that fails.

1. Install the **Visual Studio Build Tools** with the "Desktop development with C++" workload:
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11 already has the WebView2 runtime; Windows 10 may need it from [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Install Rust (use the MSVC toolchain, which is the default) and Node.js as in the table above, and open a **new** Command Prompt.
3. Build:
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   Result: `dist\<version>\windows-<arch>\` with the installer (`.exe`, `.msi`), `cirquora.exe` and `cirquora-daemon.exe`. Windows builds have no whole-system mode, only the proxy pool.

If the build stops with a "path too long" error, enable long paths once: `git config --global core.longpaths true`, and clone into a short folder such as `C:\src`.

### Other build options

```sh
scripts/build.sh --list                          # what this computer can build
scripts/build.sh --component daemon,cli          # only the command-line parts (no Node, no GUI packages)
scripts/build.sh linux-x86_64 --component daemon,cli   # cross-build for another system
scripts/build.sh check                           # formatting, lint and all tests
```

More: [docs/building.md](docs/building.md) and [docs/cross-compilation.md](docs/cross-compilation.md).

## Run it and check that it works

1. Start the app. In **Proxies → New proxy**, create a proxy and start it (or press **Connect** on **Home**). Wait until its status is *Running* and it shows an exit IP and a country.
2. Copy its address (for example `127.0.0.1:45801`) and try it from a terminal:
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   The answer should contain `"IsTor":true`. The `h` in `socks5h` matters: it makes the name lookup go through Tor too.
3. To use it in a browser or any other program, set the same SOCKS5 address in that program's proxy settings. See [docs/using-with-other-software.md](docs/using-with-other-software.md).

**Whole-system mode** (all traffic of the computer) is experimental and needs a one-time helper install with an administrator password. Read [docs/system-mode.md](docs/system-mode.md) first. It was verified on Linux only; do not rely on it on macOS or Windows yet.

## Command line only (no window)

For a server or a quick test, you do not need the desktop app:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # starts in the background of this terminal
target/release/cirquora status
```

Running it as a service: [systemd and Docker in docs/getting-started.md](docs/getting-started.md).

## Something went wrong

| Symptom | Fix |
|---|---|
| `command not found: cargo` or `rustc` | Open a **new** terminal after installing Rust, or run `source ~/.cargo/env`. |
| `rustc` too old, "requires rustc 1.94" | `rustup update stable` |
| Node or Vite errors like `styleText is not a function` | Node is too old. Install Node 20.19+ or 22 LTS. |
| Linux: `Package webkit2gtk-4.1 was not found` | The GTK/WebKit packages from the Linux step are missing. |
| macOS: the app "is damaged" or "cannot be opened" | The `xattr` command or **Open Anyway** from Way 1, step 3. |
| The build failed somewhere in the middle | Open the log named in the error, `dist/logs/<step>.log`; the last lines show the reason. Run the script again: finished parts are reused. |
| Out of memory while linking | Close other programs; with less than 8 GB of RAM, build only `--component daemon,cli`. |

More: [docs/troubleshooting.md](docs/troubleshooting.md). If it is still stuck, open an [issue](https://github.com/tnAnGel/Cirquora/issues) with the OS, the command and the last lines of the log.

## Uninstall

Delete the app the usual way (Applications on macOS, *Apps* on Windows, `sudo apt remove cirquora` on Linux). If you installed the background service for whole-system mode, remove it first from **Settings** in the app, or run `cirquora system restore` and see [docs/installing.md](docs/installing.md#uninstalling) for the exact steps. Your data (proxies and statistics) is kept in the user data folder listed there; delete it for a full cleanup.
