# Installing

Status: **beta, first public version 0.9.8.** Release files are built by the GitHub Actions release workflow ([release-process.md](release-process.md)) and attached to a GitHub **pre-release**. That workflow had not run when this page was written, so until the first release is out and checked, build from source if you need certainty ([getting-started.md](getting-started.md), [building.md](building.md)). **The installers are not code-signed or notarized**: read [Unsigned builds](#unsigned-builds-gatekeeper-and-smartscreen) before the first start. Do not treat any platform as supported until it appears as "verified" in the matrix below. Whole-system mode (experimental) has its own matrix further down.

## Contents

- [Release files and names](#release-files-and-names)
- [Verification matrix](#verification-matrix)
- [Verifying downloads](#verifying-downloads)
- [Unsigned builds: Gatekeeper and SmartScreen](#unsigned-builds-gatekeeper-and-smartscreen)
- [Per-platform notes](#per-platform-notes)
- [Headless / Docker / systemd](#headless--docker--systemd)
- [Data locations](#data-locations)
- [Uninstalling](#uninstalling)

## Release files and names

Every file of a release is named `cirquora-<version>-<os>-<arch>.<ext>`; `<version>` has no leading `v` (`0.9.8`, `0.9.8-beta.1`), `<os>` is `macos`, `linux` or `windows`, `<arch>` is `arm64` or `x86_64`. The list is produced by `scripts/release/expected-assets.sh`, and the release workflow refuses to publish when a required file is missing.

| Kind | Files (version 0.9.8) | Notes |
|---|---|---|
| macOS desktop | `cirquora-0.9.8-macos-arm64.dmg`, `cirquora-0.9.8-macos-x86_64.dmg`, and `.app.tar.gz` of each | Apple Silicon and Intel; ad-hoc signed only. The Intel build is cross-compiled on an arm64 runner and has not been run by CI. |
| Linux desktop | `cirquora-0.9.8-linux-x86_64.{AppImage,deb,rpm}`, `cirquora-0.9.8-linux-arm64.{AppImage,deb,rpm}` | Built on Ubuntu 22.04 (glibc 2.35 or newer). `chmod +x` the AppImage after download. |
| Windows desktop | `cirquora-0.9.8-windows-x86_64-setup.exe` (NSIS), `cirquora-0.9.8-windows-x86_64.msi`; ARM64: `cirquora-0.9.8-windows-arm64-setup.exe` and `.msi` | Unsigned. ARM64 is best effort and can be missing from a release. A pre-release version such as `0.9.8-beta.1` has no MSI (an MSI needs a numeric version). **No whole-system helper on Windows** (see below). |
| CLI and daemon, no GUI | `cirquora-cli-0.9.8-<os>-<arch>.tar.gz` (Windows: `.zip`) for `linux-x86_64`, `linux-arm64`, `macos-arm64`, `macos-x86_64`, `windows-x86_64`, and `windows-arm64` (best effort) | Contains `cirquora` and `cirquora-daemon`, README, LICENSE, CHANGELOG. |
| Integrity | `SHA256SUMS` | SHA-256 of every file above. |
| Supply chain (best effort) | `cirquora-0.9.8-sbom.tar.gz`, build-provenance attestations | CycloneDX SBOMs (Rust and npm). Attestations need a repository where GitHub supports them. |
| Container | `ghcr.io/<owner>/<repo>-daemon:0.9.8` (linux/amd64, linux/arm64) | Pushed by the release workflow for tag builds; see [Headless / Docker / systemd](#headless--docker--systemd). |

What the desktop installers contain: the app with its embedded manager and engine. On **macOS and Linux** the bundle also carries the five whole-system helper binaries (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`, `cirquora-svc-check`) plus the installer scripts as app resources, so Settings and Home can offer **Install background service** (it asks for your administrator password and verifies every file by SHA-256 first; [system-mode-desktop.md](system-mode-desktop.md#4-packaging-tauri-resources)). They are not put on your PATH. On **Windows** the installers are built **without** the helper binaries: the helper only loads a Wintun driver DLL whose SHA-256 is pinned in the source, and that pin is empty, so Windows offers the proxy pool only. The `cirquora` CLI is not inside the desktop installers; take it from the CLI archive.

## Verification matrix

"Verified" means a build was produced by the release workflow, installed on real hardware or a clean VM of that platform, and the core scenarios (start daemon/app, create an endpoint, proxy a request through the mock or real backend, stop cleanly) were run. No **installer package** has been verified on any platform. Separately from packages, source builds were run on macOS (Apple Silicon): the daemon, the CLI, both Tor backends against the live network, and a debug desktop build.

| Platform | Architecture | Package | Status |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS, MSI | untested |
| Windows 11 | ARM64 | NSIS, MSI | untested |
| macOS | Apple Silicon | DMG | built headless; DMG mounted, app launched from a copy, engine reached Ready, clean quit; ad hoc signed only (see [macos-verification.md](macos-verification.md)); endpoint-through-proxy not checked in the packaged app |
| macOS | Intel | DMG | untested |
| Linux | x86_64 | AppImage, DEB, RPM | built and installed in clean amd64 containers under emulation (Debian 12, Ubuntu 24.04, Fedora; AppImage extracted), the app started under Xvfb and bootstrapped Arti; **no real x86_64 hardware, no real desktop session** ([linux-verification.md](linux-verification.md)) |
| Linux | ARM64 | AppImage, DEB, RPM | DEB built (Debian 12 arm64 container, 15.7 MiB) and the installed-style binary started under Xvfb; AppImage/RPM untested |
| Linux | x86_64 | Headless daemon binary | cross-built from macOS and built in an amd64 container; ran with live Arti in clean containers (`IsTor:true` through two endpoints); not on real hardware |
| Linux | ARM64 | Headless daemon binary | source build, CLI, mock engine and live Arti run verified in a Debian 12 container (as root and as an unprivileged user); no package |
| Docker | linux/arm64 and linux/amd64 | Image | built, healthy and started on both (amd64 under emulation); `--read-only` needs `--tmpfs /tmp`; real-Tor traffic through a container not tested |

### What the Linux packages contain

The **DEB, RPM and AppImage contain the desktop app** (`/usr/bin/cirquora-desktop`, icons, the desktop file) and, since the release workflow stages them, the whole-system helper binaries and installer scripts as app resources (used by the in-app **Install background service**; not on your PATH). They do **not** put the `cirquora` CLI on your PATH: use the `cirquora-cli-<version>-linux-<arch>.tar.gz` archive (it also holds `cirquora-daemon`) or build from source (`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`). The desktop app embeds its own manager, so it works without the daemon; the CLI needs a daemon, so use Background run mode with a separately installed `cirquora-daemon` ([getting-started.md](getting-started.md)). The package maintainer field is a placeholder. Release-built packages have not yet been installed by the maintainer; the rows above describe earlier local builds.

### Whole-system mode matrix (experimental)

The helper binaries ship inside the macOS and Linux desktop bundles (not Windows); see [system-mode-install.md](system-mode-install.md) and [system-mode-desktop.md](system-mode-desktop.md#4-packaging-tauri-resources).

| Platform | Backend | Status |
|---|---|---|
| Linux | nftables, policy routing, `ip tuntap` | Verified by running in a Docker leak lab (Debian 12, packet-capture oracle); installer scripts checked in containers; **never on a real machine or NIC** ([system-mode-linux.md](system-mode-linux.md)) |
| macOS | pf, utun, `networksetup` | Compiled, dry-run and unit tests only; **never run against a real system** ([system-mode-macos.md](system-mode-macos.md)) |
| Windows | WFP, Wintun | Compiled, fixture and dry-run tests only; **never run** ([system-mode-windows.md](system-mode-windows.md)) |

## Verifying downloads

Each release has a `SHA256SUMS` file covering all of its files. Download it next to the file you want and check:

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux (only the files you downloaded are checked)
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
```

```powershell
# Windows PowerShell: compare the printed hash with the line for your file in SHA256SUMS
Get-FileHash .\cirquora-0.9.8-windows-x86_64-setup.exe -Algorithm SHA256
```

A checksum published next to the file protects against a corrupted download, **not** against a compromised release page. When the release workflow could create build-provenance attestations (it needs a repository with attestations enabled), you can also run `gh attestation verify <file> -R <owner>/<repo>`, which proves the file was built by that repository's workflow. CycloneDX SBOMs are in `cirquora-<version>-sbom.tar.gz` when that job succeeded. There are no Authenticode or Apple signatures: see the next section.

## Unsigned builds: Gatekeeper and SmartScreen

The project has no code-signing certificates and is not distributed through any app store, so the operating systems warn on first start. This is expected for an unsigned download; check the SHA-256 first (above), then:

- **macOS**: the app is ad-hoc signed, which does not satisfy Gatekeeper ("Cirquora is damaged and can't be opened" or "cannot be opened because the developer cannot be verified"). Drag it to Applications, try to open it once, then open **System Settings, Privacy & Security** and click **Open Anyway** (macOS 15 and later). On older macOS versions you can instead right-click the app, choose **Open**, and confirm. If a browser download left the quarantine flag and macOS says the app is damaged, remove it: `xattr -dr com.apple.quarantine /Applications/Cirquora.app`. The `.app.tar.gz` and the CLI tarballs need the same step (`xattr -d com.apple.quarantine <file>` on the binaries) when downloaded with a browser.
- **Windows**: SmartScreen shows "Windows protected your PC". Click **More info**, then **Run anyway**. The NSIS setup installs per user and needs no administrator; the MSI is a per-machine style installer. Windows Defender may also scan the file on first run. The CLI zip is unblocked with `Unblock-File .\cirquora.exe` (PowerShell) if Windows marks it as downloaded from the internet.
- **Linux**: no warning. `chmod +x cirquora-0.9.8-linux-x86_64.AppImage` and run it (it needs FUSE 2, or run with `--appimage-extract-and-run`); install the `.deb` with `sudo apt install ./cirquora-0.9.8-linux-x86_64.deb` and the `.rpm` with `sudo dnf install ./cirquora-0.9.8-linux-x86_64.rpm`.

If you would rather not bypass these warnings, build from source ([building.md](building.md)).

## Per-platform notes

- **Windows**: the Tauri app depends on the WebView2 runtime (the installer bootstraps it). Unsigned builds trigger SmartScreen warnings ([workaround](#unsigned-builds-gatekeeper-and-smartscreen)).
- **macOS**: unsigned or un-notarized builds are blocked by Gatekeeper until explicitly allowed ([workaround](#unsigned-builds-gatekeeper-and-smartscreen)). Minimum macOS 11.
- **Linux**: AppImage needs FUSE (or extraction); DEB/RPM require WebKitGTK 4.1 runtime packages (the DEB declares `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`). Without a D-Bus session bus the app logs a warning and starts without single-instance protection; without a Secret Service (GNOME Keyring/KWallet/KeePassXC) saving proxy credentials in the keychain fails with an actionable message, use `CIRQUORA_SECRET_<REF>`. The IPC socket falls back to `/tmp/cirquora-<uid>/` when `XDG_RUNTIME_DIR` is unset.

## Headless / Docker / systemd

Examples live in `deploy/` (`cirquora.service`, `docker-compose.example.yml`). The Docker image was built on arm64 and amd64 and started (the Arti engine bootstrapped); a `--read-only` container needs `--tmpfs /tmp`. The systemd units pass `systemd-analyze verify` and ran in a Debian 12 container with systemd (arm64 emulated amd64 with a Rosetta drop-in), but have not been run on a real systemd host. A user-level unit is `deploy/cirquora.user.service`; a macOS LaunchAgent installer is `scripts/macos/install-service.sh` (verified); see [service-install.md](service-install.md). Notes:

- Containers: loopback inside a container is not reachable from the host; publishing ports to the host exposes endpoints beyond loopback and requires the explicit external-access opt-in with authentication (see [design notes](design-notes.md#security-boundaries)). Bind the published port to `127.0.0.1` on the host.
- Run as an unprivileged user; the systemd unit applies sandboxing options.

## Data locations

Resolved at runtime per platform convention (Application Support on macOS, `%APPDATA%` on Windows, XDG directories on Linux). `CIRQUORA_DATA_DIR` overrides. `cirquora config path` prints the CLI's view of the paths (see [getting-started.md](getting-started.md#where-data-lives)).

## Uninstalling

Remove the application and its data directory. Secrets stored in the OS keychain under the Cirquora service name should be deleted separately. If you installed the whole-system helper, disconnect first (or `cirquora system restore`), then run the helper's uninstaller (`scripts/system/uninstall-linux.sh`, `uninstall-macos.sh`, or the Windows script), which restores the network before removing anything ([system-mode-install.md](system-mode-install.md)).
