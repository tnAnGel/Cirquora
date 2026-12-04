# Building from source

Status: pre-alpha; verified on macOS (Apple Silicon) and, headless and in packaging checks, on Linux in containers (see [Verification status](#verification-status)); Windows has never been run. For a guided first run see [getting-started.md](getting-started.md); for tests, benchmarks and scripts see [development.md](development.md). The root workspace (`crates/*`), the standalone crates `benchmarks/` and `tests/e2e/`, and the desktop shell (`apps/desktop/src-tauri`) each have their own lockfile; see the sections below.

## Prerequisites

| Tool | Version | Notes |
|---|---|---|
| Rust | stable (see `rust-toolchain.toml`); MSRV in `Cargo.toml` is 1.94 (locked dependencies, e.g. sqlx 0.9 and arti-client 0.49, require it) | `rustup` installs rustfmt and clippy automatically |
| Node.js | 20.19+ / 22 LTS (Node 18 fails: the Vite/rolldown toolchain needs `node:util` `styleText`; Debian bookworm's packaged Node 18 is too old) | For `apps/desktop/ui` |
| `tor` >= 0.4.7 | optional | Only to use or live-test the C Tor backend |
| cargo-deny, cargo-audit | latest | Optional locally; run in CI |

### Platform packages (Tauri 2 desktop build)

Follow the official Tauri 2 prerequisites page for your OS; the summary below is from general knowledge and is not verified by this project.

- **Windows**: Microsoft C++ Build Tools (MSVC) and the WebView2 runtime. ARM64 builds need the ARM64 MSVC components. Status: untested.
- **macOS**: Xcode Command Line Tools. Status: developed on Apple Silicon; not otherwise verified. Intel and universal builds: untested.
- **Linux**: a C toolchain, `pkg-config`, and WebKitGTK 4.1, libsoup 3, librsvg and appindicator development packages (package names vary by distribution). Verified on Debian 12 (bookworm) arm64 in a container with: `build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev patchelf libxdo-dev` (plus `xvfb xauth` to start the GUI headless). With these, `cargo build`/`cargo test` of the workspace (all features; `libdbus` is vendored, no `libdbus-1-dev` needed), `benchmarks/`, `tests/e2e/`, the Tauri shell and `cargo tauri build --bundles deb` all succeed. `cargo tauri build` downloads a small GStreamer asset plugin from GitHub during bundling. x86_64: untested.

## Build script

`scripts/build.sh` (macOS, Linux; bash 3.2+) and `scripts/build.bat` (Windows `cmd.exe`, no PowerShell) wrap the commands below behind one interface: choose platforms (OS x architecture) and components, get a progress bar instead of build noise, and find artifacts plus `SHA256SUMS` under `dist/<version>/<os>-<arch>/`. The two scripts have the same options. Raw tool output goes to `dist/logs/<step>.log`; on failure the failing step, the last 25 log lines and the log path are printed and the exit code is non-zero (1 build step failed, 2 usage error, 3 missing prerequisites).

```sh
scripts/build.sh                                  # no arguments on a terminal: interactive menu (platforms, components, profile, confirm)
scripts/build.sh all --yes                        # every platform this host can build; the rest is skipped with a note
scripts/build.sh linux windows-arm64 --debug      # OS groups and/or <os>-<arch> combos
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh --os linux,windows --arch x86_64,arm64
scripts/build.sh check                            # fmt + clippy -D warnings + cargo test + UI lint/typecheck/test
scripts/build.sh --list                           # matrix and build mode for this host
scripts/build.sh --selftest                       # parse arguments, print the plan, build nothing
```

```bat
scripts\build.bat all --yes
scripts\build.bat windows-x86_64 --component daemon,cli
scripts\build.bat --selftest
```

Options: `--debug|--release` (default release), `--out DIR` (default `dist/`), `--clean`, `-y/--yes` (auto-install tauri-cli, npm dependencies, rustup targets, cargo-zigbuild), `--no-menu`, `--menu`, `--bundles LIST` (override the Tauri bundle list), `--verbose`, `--plain`, `--no-checksums`, `--list`, `--selftest`, `--version`, `--help`. Components: `desktop,daemon,cli,ui,check` (default `desktop,daemon,cli,ui`). With no platform argument only the host platform is built. The menu appears only with no arguments on an interactive terminal (a set `CI` variable disables it); it is plain `read`/`set /p` input. `CARGO_TARGET_DIR` is honoured. The mock engine is never enabled; the daemon uses its default features (`arti`, `ctor`, `keychain`). Everything is built with `--locked`.

### Platform matrix

Each combo is built in one of three modes, determined from the host and shown by `--list` and in the menu:

- **NATIVE**: UI, `cirquora`, `cirquora-daemon` and the Tauri desktop bundle. The host OS/architecture itself, and on macOS also the other macOS architecture and `macos-universal` (rust target `x86_64-apple-darwin`, `universal-apple-darwin` via `lipo`).
- **CROSS**: `cirquora` and `cirquora-daemon` only. Linux targets use `cargo-zigbuild` + `zig` (falls back to `cross` + Docker, if installed); Windows targets from a non-Windows host use `cargo-xwin` (not enabled by default here, see below); the other Windows architecture from a Windows host uses plain `cargo --target` with the MSVC tools for that architecture. All cross builds need the rust target installed (`rustup target add <triple>`).
- **CI-only**: desktop installers for a non-host OS (NSIS/MSI, DMG, AppImage/deb/rpm). They must be built on that OS: run the script there, or use the GitHub Actions release workflow (`.github/workflows/release.yml`, which does exactly this per platform). In a multi-platform run these are skipped with a note; asking for only `--component desktop` for such a combo is an error. macOS targets cannot be built from Linux or Windows at all (Apple SDK).

| Combo | on macOS host | on Linux host | on Windows host |
|---|---|---|---|
| linux-x86_64, linux-arm64 | CROSS | NATIVE (host arch) / CROSS (other arch) | CROSS |
| windows-x86_64, windows-arm64 | CROSS (xwin) | CROSS (xwin) | NATIVE (host arch) / CROSS (other arch) |
| macos-x86_64, macos-arm64, macos-universal | NATIVE (rustup needed for the non-host arch) | unavailable | unavailable |

Cross builds compile `arti` (rustls/ring), bundled SQLite and a vendored libdbus (Linux keychain) with a C toolchain; see "Verification status" below for which combos were actually produced.

Artifacts per combo: `cirquora[.exe]`, `cirquora-daemon[.exe]`, and for NATIVE combos the installers (`Cirquora_<version>_*.dmg`, `Cirquora.app`, `.deb/.rpm/.AppImage`, `.exe/.msi`); the UI build is copied to `dist/<version>/ui-dist/`. One `SHA256SUMS` covers the regular files (it uses `shasum`/`sha256sum`/`openssl`, or `certutil -hashfile` on Windows; `.app` bundles and `ui-dist/` are directories and are not listed).

### Script prerequisites

Only what the selected platforms/components need is checked; a missing item is reported with a copy-pasteable install hint (exit code 3). `daemon`/`cli` need no Node.

| Need | Hint |
|---|---|
| Rust >= workspace `rust-version` | `rustup` (https://rustup.rs); Homebrew/distro Rust works for native builds but cannot add cross targets: install rustup and put `~/.cargo/bin` first in `PATH` |
| Node 20.19+ and npm (UI, desktop, check) | `brew install node`, nvm, `winget install OpenJS.NodeJS.LTS` |
| tauri-cli v2 (desktop) | `cargo install tauri-cli --version "^2" --locked` (automatic with `--yes`) |
| Linux desktop | `build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf` (checked via `pkg-config`); `rpm` adds RPM bundles |
| macOS | Xcode Command Line Tools (`xcode-select --install`) |
| Windows | Rust MSVC toolchain + Visual Studio C++ Build Tools (`winget install Microsoft.VisualStudio.2022.BuildTools`, "Desktop development with C++"), WebView2 runtime (preinstalled on Windows 11) |
| Linux cross targets | `zig` (`brew install zig`, `pip install ziglang`), `cargo install cargo-zigbuild --locked`, `rustup target add <triple>` |
| Windows cross targets (non-Windows host) | `cargo install cargo-xwin --locked`, `clang`/LLVM, `rustup target add <triple>`; it downloads the MSVC CRT/SDK from Microsoft and requires accepting its license |

Windows paths with spaces are supported; deep checkouts may hit the 260-character limit: enable long paths (`git config --global core.longpaths true` and the `LongPathsEnabled` registry policy). The script refuses paths containing `!`. If the repository's line endings are converted, keep `scripts/build.bat` in CRLF (a `.gitattributes` entry `*.bat text eol=crlf` does this). `Ctrl-C` kills running child processes (on Windows cmd shows its usual "Terminate batch job" prompt).

### Verification status

Recorded honestly; update when re-verified. Nothing here has run on a CI runner.

- **macOS arm64** (bash 3.2, Homebrew Rust): `--help`, `--list`, `--selftest`, `daemon cli`, `ui`, the full `macos-arm64` run (UI, `cirquora`, `cirquora-daemon`, `.app`, `.dmg`), the failing-step output, non-TTY mode, a pseudo-terminal run and the interactive menu (including invalid input) were exercised; `shellcheck` is clean.
- **Cross builds of `cirquora` and `cirquora-daemon` from macOS** (default features, release): linux-x86_64 and linux-arm64 (zigbuild, glibc 2.17), windows-x86_64 and windows-arm64 (cargo-xwin) and macos-x86_64 were built. The two Linux binaries were run in Debian 12 containers and print their version; the Windows and macOS x86_64 binaries were checked with `file` only, so they are builds, not runtime-verified. Details and workarounds: [cross-compilation.md](cross-compilation.md).
- **Linux x86_64 under emulation** (Docker, `scripts/linux/`): workspace tests, the release build of the daemon and CLI, `cargo tauri build --bundles deb,rpm,appimage`, clean-container installs, the Docker image and the systemd unit; one test failed under emulation (a race, see [linux-verification.md](linux-verification.md)). Debian 12 arm64: workspace build and tests, `cargo tauri build --bundles deb`.
- `macos-universal` and the native macOS Intel desktop build need rustup targets; the test host had only Homebrew Rust for part of the work, so the desktop path for these is untested here (the script reports the missing target with the fix).
- The Windows installer path (NSIS, MSI) was never built. **`build.bat` has NOT been run on a real Windows host** (the available Parallels VM could not be started); it was written and reviewed against cmd semantics only. `scripts\build.bat --selftest` and `scripts\build.bat daemon cli --yes` are meant to run in CI on `windows-latest`, which has not happened.
- The script does not build the whole-system helper. See "Whole-system helper" below.

## Rust workspace

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace            # add --release for optimized builds
```

Release profile: thin LTO, `panic = "abort"`, stripped symbols (see root `Cargo.toml`). Note that `panic = "abort"` means panics terminate the process; tests run under the dev profile.

## Frontend

```sh
cd apps/desktop/ui
npm ci
npm run lint
npm run typecheck
npm test
npm run build
```

Script names are those expected by CI. For UI work without a daemon, `npm run dev` serves the UI on its development backend (simulated endpoints, statistics and a simulated whole-system helper, labelled "Dev backend"); `/?charts=1` shows the chart gallery and `/?helper=missing` simulates a missing helper.

## Desktop app (Tauri 2)

The Tauri 2 shell lives in `apps/desktop/src-tauri` (its own Cargo workspace and lockfile, path deps on `crates/*`; the UI is `apps/desktop/ui`). Requires `cargo install tauri-cli --version "^2" --locked`.

```sh
cd apps/desktop/src-tauri
cargo tauri dev                    # Vite dev server + app (needs `npm ci` in ../ui)
cargo tauri build --debug --no-bundle   # runs the UI build, produces target/debug/cirquora-desktop
cargo tauri build                  # platform bundles
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```

Dev/verification env: `CIRQUORA_DATA_DIR`, `CIRQUORA_ENGINE=mock|arti` (`mock` only in builds with the `mock-engine` feature), `CIRQUORA_SOCKET`, `CIRQUORA_DAEMON_BIN`. Plain `cargo build` loads the Vite dev URL; use `cargo tauri build` for a binary that embeds `ui/dist`.

Bundle formats targeted: Windows NSIS/MSI, macOS DMG, Linux AppImage/DEB/RPM. See [installing.md](installing.md) for verification status.

## Whole-system helper

The privileged helper and the emergency tool are separate binaries of the `cirquora-netd` crate; `scripts/build.sh` does not build them (the daemon and desktop app do not need them to start; whole-system `connect` fails with `helper_missing` without the helper).

```sh
cargo build --release --locked -p cirquora-netd         # cirquora-netd and cirquora-restore
scripts/system/build-restore.sh                           # static (musl) cirquora-restore
```

`scripts/build.sh` stages them (`scripts/system/stage-helper-bins.sh`) and adds them to every desktop bundle automatically, so the in-app Install button works in a debug bundle too; by hand see [system-mode-desktop.md](system-mode-desktop.md#4-packaging-tauri-resources). Install scripts and units: [system-mode-install.md](system-mode-install.md). Only Linux was run (containers); macOS and Windows helper builds and installs were never run on a real system.

## Headless daemon

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon                  # uses the engine stored in settings (Arti by default)
# Tor-free development run: cargo run -p cirquora-daemon --features mock-engine -- --engine mock
```

## Docker

`Dockerfile` at the repo root builds `cirquora-daemon` and the `cirquora` CLI (used by the image `HEALTHCHECK`) in a multi-stage image; the runtime stage runs as uid 10001.

```sh
docker build -t cirquora-daemon .
docker run --rm --read-only --cap-drop ALL --tmpfs /tmp --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
```

## CI and release workflows

Workflows in `.github/workflows/` (`ci.yml`, `nightly.yml`, `docker.yml`, `release.yml`) use GitHub Actions syntax. Parts of them are GitHub-specific: `release.yml` calls the GitHub REST API (`gh api`, `uploads.github.com`) and builds the installers with `scripts/release/build-desktop.sh` (the same `cargo`/`tauri build` steps as `scripts/build.sh`, with the helper binaries staged); `docker.yml` pushes to `ghcr.io`; the `ubuntu-22.04-arm` / `windows-11-arm` runner labels are GitHub-hosted. On an Actions-compatible runner (Gitea/Forgejo `act_runner`) these need adapting. None of the workflows has run on a CI runner yet; release tags have no leading `v` (`0.9.8`, [release-process.md](release-process.md)); they were linted with `actionlint` and their commands were run locally where possible.

## Reproducible builds

Not claimed. Pinned toolchain, `Cargo.lock` and `npm ci` are prerequisites; full reproducibility has not been tested.
