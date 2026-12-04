# Cross-compilation

How `scripts/build.sh` produces the command-line binaries (`cirquora`, `cirquora-daemon`) for another OS or CPU architecture, what was verified, and the workarounds that were needed. For the script itself see [building.md](building.md). Desktop installers (Tauri bundles) are **not** cross-built: they must be produced on the target OS (see "CI-only" in building.md and `.github/workflows/release.yml`).

All five cross targets below were built with the **default features** (`arti`, `ctor`, `keychain`; arti statically bundles SQLite, uses `ring` for TLS; Linux keychain vendors libdbus). Nothing was disabled, with one exception for `windows-arm64` described below.

## Verified matrix (host: macOS 15 arm64, `build.sh ... --component daemon,cli --yes`, release profile)

| Target | Tool | Result | `file` |
|---|---|---|---|
| linux-x86_64 | cargo-zigbuild + zig, glibc 2.17 | built | ELF 64-bit x86-64, dynamically linked (`/lib64/ld-linux-x86-64.so.2`) |
| linux-arm64 | cargo-zigbuild + zig, glibc 2.17 | built | ELF 64-bit aarch64, dynamically linked |
| windows-x86_64 | cargo-xwin (clang-cl backend) | built | PE32+ console x86-64 |
| windows-arm64 | cargo-xwin (clang backend) + workaround | built | PE32+ console Aarch64 |
| macos-x86_64 | plain `cargo --target x86_64-apple-darwin` | built | Mach-O 64-bit x86_64 |
| macos-arm64 (native) | cargo | built, plus `.app` and `.dmg` | Mach-O 64-bit arm64 |

Run checks: the two Linux binaries were executed in Debian 12 containers (arm64 natively, x86-64 under emulation) and print their version. The Windows and macOS x86-64 binaries were only checked with `file` (no Windows machine or Wine run here), so they are "builds, not verified at runtime".

Build times on that host (4 jobs, cold target dir, arti + sqlite + libdbus compiled from source): about 3 min per Linux target for the daemon, 2 min for Windows x86-64, 1.5 min for the daemon on `macos-x86_64`.

## One-step setup (does not touch your system Rust)

Homebrew or distro Rust cannot add `--target` standard libraries; `rustup` can. To avoid replacing your toolchain, `scripts/lib/cross-toolchain.sh` installs everything into one directory (default `~/.cache/cirquora-rustup`, override with `CIRQUORA_TOOLCHAIN_HOME`):

```sh
scripts/lib/cross-toolchain.sh install          # rustup (minimal profile) + 6 rust targets + zig (PyPI "ziglang") + cargo-zigbuild + cargo-xwin
eval "$(scripts/lib/cross-toolchain.sh env)"    # puts RUSTUP_HOME / CARGO_HOME / PATH in this shell only
scripts/build.sh linux windows macos-x86_64 --component daemon,cli --yes
```

Windows targets additionally need LLVM (`clang-cl`, `lld`): macOS `brew install llvm` (the script finds the keg-only `/opt/homebrew/opt/llvm/bin` itself), Debian/Ubuntu `sudo apt install clang lld llvm`. On first use cargo-xwin downloads the MSVC CRT and Windows SDK from Microsoft into its cache (`~/Library/Caches/cargo-xwin` on macOS) and by using it you accept Microsoft's license (https://go.microsoft.com/fwlink/?LinkId=2086102).

If you already use rustup, only `rustup target add <triple>`, `cargo install cargo-zigbuild cargo-xwin --locked` and `pip install ziglang` (or `brew install zig`) are needed; `build.sh --yes` does the cargo/rustup parts for you.

## Per-target notes

### Linux (cargo-zigbuild)

`cargo zigbuild --target <triple>.2.17` links against a glibc 2.17 baseline, so the binaries run on any distribution at least as new as CentOS 7 / Debian 9. Override with `CIRQUORA_GLIBC=2.28 scripts/build.sh ...`. `ring`, bundled SQLite and the vendored libdbus all compile with zig's bundled clang without changes. musl was not tried.

The script accepts `zig` either from `PATH` or from the PyPI package (`python3 -m ziglang`).

### Windows x86-64 (cargo-xwin, clang-cl)

Default `cargo xwin build` settings work. Output is an MSVC-ABI `.exe`; it imports `VCRUNTIME140.dll` and the `api-ms-win-crt-*` DLLs, so the Microsoft Visual C++ Redistributable (2015-2022) must be present on the target machine.

### Windows ARM64 (cargo-xwin, needs two settings)

Two independent problems appear with the defaults; the script applies both only for `windows-arm64`:

1. **`ring` + clang-cl**: `ring` 0.17 forces plain `clang` for C and assembly on Windows/AArch64, but the default cargo-xwin backend passes clang-cl style flags (`/imsvc`), giving `clang: error: no such file or directory: '/imsvc'`. Fix: `cargo xwin build --cross-compiler clang`.
2. **`zstd-sys` and MSVC's `arm_neon.h`**: with plain clang the MSVC `arm_neon.h` from the Windows SDK shadows clang's own, so zstd's NEON code calls compiler-intrinsic names (`neon_ld1m_q8`, `neon_st1m_q8`) that clang does not provide, and linking fails with `lld-link: error: undefined symbol: neon_ld1m_q8`. Fix: `CFLAGS=-DZSTD_NO_INTRINSICS`, which makes zstd use its portable scalar code. Effect: slightly slower zstd decompression on Windows ARM64 (zstd is used for compressed directory/metadata data); no functional difference. The same flag, if you set `CFLAGS` yourself, is appended to yours.

   A cleaner fix (make clang's resource-directory `arm_neon.h` win) was not found: cargo-xwin puts its include directories before any user flags.

Not run on a real Windows ARM64 machine.

### macOS Intel from Apple Silicon (and the reverse)

Plain `cargo build --target x86_64-apple-darwin`; the Apple linker and SDK do the work, no extra tools. The script handles `macos-universal` by building both and joining with `lipo` (not run in this verification). Desktop `.app`/`.dmg` for the other macOS architecture also build natively with the same rustup target (`cargo tauri build --target ...`), but were not run here.

macOS targets cannot be built from Linux or Windows (Apple SDK, linker).

## Docker alternative (`cross`)

If `cargo-zigbuild`/`zig` are missing but `cross` and Docker are installed, the script uses `cross build --target ...` for Linux targets. Not exercised here; `cross` needs its own images and does not provide Windows or macOS targets that this project can use.

## Verifying a result

```sh
file dist/<version>/*/cirquora*            # architecture/format per artifact
shasum -a 256 -c dist/<version>/SHA256SUMS # run from dist/<version>/ ; sha256sum -c on Linux
docker run --rm -v "$PWD/dist/<version>/linux-arm64:/b:ro" debian:12 /b/cirquora-daemon --version
```

## Troubleshooting

| Symptom | Cause / fix |
|---|---|
| `rust target ... is missing and rustup is not installed` | System Rust has no cross std. Use `scripts/lib/cross-toolchain.sh` or install rustup and put it first in `PATH`. |
| `zig is not installed` | `pip3 install ziglang`, `brew install zig` or https://ziglang.org/download |
| `clang-cl (LLVM) not found` | Install LLVM (see above); on macOS the script looks in `/opt/homebrew/opt/llvm/bin`. |
| `/imsvc` clang errors in `ring` (windows-arm64) | Using the default clang-cl backend; use `build.sh`, or add `--cross-compiler clang`. |
| `undefined symbol: neon_ld1m_q8` (windows-arm64) | Missing `CFLAGS=-DZSTD_NO_INTRINSICS`; use `build.sh`. |
| First Windows build is slow | cargo-xwin is downloading the MSVC CRT/SDK (several GB in the cache; 5.8 GB on the verification host, which also holds the clang-backend sysroot) once. |
