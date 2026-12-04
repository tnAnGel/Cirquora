# Windows build notes

Companion to [building.md](building.md) for `scripts\build.bat`. Status: the script has been exercised only under Wine's `cmd` (see "Verification" below), never on real Windows; treat the first real run as a test and start with `scripts\windows\selftest.bat`.

## Prerequisites

| Need | Why | Install |
|---|---|---|
| Visual Studio 2022 Build Tools, workload "Desktop development with C++" (MSVC, Windows 10/11 SDK) | linker and C compiler for the Rust MSVC target, bundled SQLite, `ring` | `winget install Microsoft.VisualStudio.2022.BuildTools` then add the workload; for `windows-arm64` also the "MSVC ARM64 build tools" component |
| Rust (MSVC host toolchain), >= workspace `rust-version` | everything | `winget install Rustlang.Rustup`, then `rustup default stable-msvc`; restart the terminal so `PATH` updates |
| Node.js 20.19+ / 22 LTS and npm | UI, desktop, `check` | `winget install OpenJS.NodeJS.LTS` |
| WebView2 runtime | Tauri shell at run time (and for the installer to bootstrap) | preinstalled on Windows 11; else `winget install Microsoft.EdgeWebView2Runtime` |
| NSIS | `.exe` installer | downloaded and cached by `cargo tauri build` automatically (`%LOCALAPPDATA%\tauri`); nothing to install |
| WiX Toolset 3 | `.msi` installer | also downloaded by Tauri; MSI needs Windows and is not built for ARM64 by default (`--bundles nsis`) |
| tauri-cli v2 | `cargo tauri` | `cargo install tauri-cli --version "^2" --locked`, or `--yes` |
| zig + cargo-zigbuild (optional) | Linux targets from Windows | `winget install zig.zig`, `cargo install cargo-zigbuild --locked` |

Run the script from a normal `cmd.exe` or Windows Terminal (cmd tab); a "Developer Command Prompt" is not required because the Rust MSVC toolchain locates the Build Tools itself via `vswhere`.

## Using the script

```bat
scripts\windows\selftest.bat            REM smoke test, builds nothing
scripts\build.bat --selftest            REM prints the plan only
scripts\build.bat --list
scripts\build.bat windows-x86_64 --component daemon,cli
```

`--selftest` never runs the preflight (no toolchain needed) and never starts a build. Exit codes: 0 ok, 1 build step failed, 2 usage error, 3 missing prerequisites, 130 aborted.

## Known cmd.exe limits and how the script deals with them

- **Argument splitting.** `cmd.exe` splits unquoted batch arguments at `,`, `;` and `=`, so `--component daemon,cli` arrives as `--component daemon cli`, and `--out=DIR` as `--out DIR`. The script re-joins consecutive tokens that are valid component / OS / arch / bundle names. Quoting the value (`--component "daemon,cli"`) also works. A platform name directly after a list option (`--os linux windows`) is read as part of the list; put platforms first.
- **`!` in paths.** The script runs with delayed expansion; a repository path containing `!` is refused up front (exit 2). Parentheses and spaces in paths are fine (every expansion is quoted or delayed). `&`, `^` and `%` in paths are not supported.
- **Long paths.** The 260-character limit still bites cargo, npm and git in deep checkouts. Enable `git config --global core.longpaths true` and the `LongPathsEnabled` policy (`reg add HKLM\SYSTEM\CurrentControlSet\Control\FileSystem /v LongPathsEnabled /t REG_DWORD /d 1 /f`, admin), or use a short checkout path such as `C:\src\cirquora`.
- **Line endings.** The file must stay CRLF; labels and `goto` can silently misbehave with LF-only batch files. Keep a `.gitattributes` entry `*.bat text eol=crlf`.
- **Progress bar.** A background child (`start /b cmd /c`) runs each step with output redirected to `dist\logs\<step>.log`; the parent redraws one line with a carriage return (the CR character is captured with the `for /f` + `copy /Z` trick) and sleeps with `ping -n 2 127.0.0.1` (`timeout` does not work with redirected stdin). The step's exit code is handed back through a `<step>.rc` file, written under a temporary name and renamed so the parent never reads a half-written file.
- **Colours** need ANSI escape processing (Windows 10 1909+/11, Windows Terminal). They are enabled only when the output looks interactive; `cmd` cannot reliably detect redirection, so use `--plain` (also implied by `CI`, `NO_COLOR`, `TERM=dumb`, `--verbose`) when piping to a file.
- **Ctrl-C** prints cmd's "Terminate batch job (Y/N)?" prompt; child steps run in the same console and stop with it, but answer `Y` and check for a leftover `cargo`/`node` process.
- **Log tail.** The failure view prints the last 25 log lines with `for /f`; lines starting with `;` are dropped (the default `eol`).
- **Checksums** use `certutil -hashfile <file> SHA256` (second output line); directories (`ui-dist`, `.app`) are not listed.
- **Arithmetic** in `set /a` is 32-bit: file sizes above 2 GiB are shown wrongly in the summary (cosmetic).
- **No PowerShell.** Nothing in `scripts\` calls `powershell`; WMIC is not used either (removed from recent Windows 11).
- **Locale.** `%TIME%` with a comma decimal separator (several European locales) and `%PROCESSOR_ARCHITECTURE%` under WOW64 (`PROCESSOR_ARCHITEW6432`) are handled.

## Verification

What was actually run (Apple Silicon host, 2026-12):

- Parallels VM "Windows 11" (`prlctl list -a`: status `invalid`): `prlctl start` fails with "configuration file ... is invalid"; the VM was not touched further.
- Wine 10 (Debian trixie, **arm64** container under OrbStack; the amd64 Wine image crashes under qemu emulation): `scripts\windows\selftest.bat` passes all 13 checks, and `--list`, `--help`, `--version`, `--selftest` (host, `all`, `check`, `--os/--arch`, `--out` with spaces/parentheses, repository path with spaces and parentheses, path with `!` refused with exit 2), usage errors (exit 2), and a full step run against stub `cargo`/`rustc`/`npm` (child process per step, `.log`/`.rc` files, artifacts copied, failure view with log tail, fake-clock progress bar) behave as designed.
- Wine's `cmd` cannot expand `!VAR_%%i!` inside `for` loops, so for those runs the loops with literal bounds were unrolled by a throw-away preprocessor; the same constructs are standard in `cmd.exe` but are therefore **not** executed here. Also not verifiable under Wine: `certutil` checksums, wildcard `for` over quoted paths (summary table), the real `%TIME%`/`ver` formats, ANSI colour, interactive `set /p` input (the menu renders, but piped answers were not read reliably), Ctrl-C.

Everything else is reasoned from `cmd.exe` semantics. The first real Windows run should be `scripts\windows\selftest.bat`, then `scripts\build.bat windows-x86_64 --component daemon,cli`.
