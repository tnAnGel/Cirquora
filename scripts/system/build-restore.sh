#!/usr/bin/env bash
# Build the standalone emergency binary `cirquora-restore` for every platform: small, no runtime dependencies.
#   build-restore.sh [linux|macos|windows|all] [--dry-run] [--out DIR] [--src DIR]
#   linux    static musl, x86_64 and aarch64, built in a rust:alpine container (no host toolchain needed)
#   macos    universal (arm64 + x86_64) via `lipo` (run on macOS; needs both rust targets)
#   windows  x86_64-pc-windows-msvc with static CRT (run on Windows, or cross with `cargo xwin` on Linux/macOS)
# Output: DIR/<target>/cirquora-restore[.exe] + SHA256SUMS + RESTORE.txt. Default DIR = dist/restore under --src.
# Size/hardening profile is passed by environment so the workspace Cargo.toml is not touched.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
SRC="$(cd "$HERE/../.." && pwd)"; OUT=""; WHAT=all
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
while [ $# -gt 0 ]; do
  case "$1" in linux|macos|windows|all) WHAT="$1";; --out) OUT="${2:?}"; shift;; --src) SRC="${2:?}"; shift;;
    -h|--help) sed -n 2,10p "$0"; exit 0;; *) die "unknown argument: $1";; esac; shift
done
OUT="${OUT:-$SRC/dist/restore}"
PROFILE_ENV=(CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
             CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_INCREMENTAL=0)
LOCK=(--locked); [ "${CQ_UNLOCKED:-0}" = 1 ] && LOCK=()   # CQ_UNLOCKED=1 only for ad-hoc tests; releases must be --locked
MNT=ro; [ "${CQ_UNLOCKED:-0}" = 1 ] && MNT=rw
BUILD=(cargo build --release "${LOCK[@]+"${LOCK[@]}"}" -p cirquora-netd --bin cirquora-restore)

linux() {
  command -v docker >/dev/null || die "docker is required for the static Linux build"
  local arch tgt
  for arch in x86_64 aarch64; do
    tgt="$arch-unknown-linux-musl"
    log "== linux $tgt"
    run install -d "$OUT/$tgt"
    # Native arch of the container for the host arch; the other one runs under emulation (slow but works).
    local plat=linux/amd64; [ "$arch" = aarch64 ] && plat=linux/arm64
    run docker run --rm --platform "$plat" -v "$SRC:/src:$MNT" -v "$OUT/$tgt:/out" -e "CARGO_TARGET_DIR=/tmp/target" "${PROFILE_ENV[@]/#/-e}" \
      rust:alpine sh -c "apk add --no-cache musl-dev >/dev/null && cd /src && ${BUILD[*]} && cp /tmp/target/release/cirquora-restore /out/"
  done
}
macos() {
  [ "$(uname -s)" = Darwin ] || die "macOS universal build must run on macOS"
  local t
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    log "== macos $t"
    run env "${PROFILE_ENV[@]}" MACOSX_DEPLOYMENT_TARGET=12.0 "${BUILD[@]}" --target "$t" --manifest-path "$SRC/Cargo.toml"
  done
  run install -d "$OUT/universal-apple-darwin"
  run lipo -create -output "$OUT/universal-apple-darwin/cirquora-restore" \
    "${CARGO_TARGET_DIR:-$SRC/target}/aarch64-apple-darwin/release/cirquora-restore" "${CARGO_TARGET_DIR:-$SRC/target}/x86_64-apple-darwin/release/cirquora-restore"
  log "NOTE: sign with Developer ID + hardened runtime and notarize (scripts/macos/sign-notarize.sh pattern): codesign --options runtime --timestamp -s \"\$SIGN_IDENTITY\" $OUT/universal-apple-darwin/cirquora-restore"
}
windows() {
  local t=x86_64-pc-windows-msvc
  log "== windows $t (static CRT: no VCRUNTIME/UCRT redistributable needed)"
  run install -d "$OUT/$t"
  if [ "$(uname -s)" = Linux ] || [ "$(uname -s)" = Darwin ]; then
    command -v cargo-xwin >/dev/null || [ "$DRY" = 1 ] || die "cargo-xwin not installed (cargo install cargo-xwin)"
    run env "${PROFILE_ENV[@]}" RUSTFLAGS="-C target-feature=+crt-static" cargo xwin build --release "${LOCK[@]+"${LOCK[@]}"}" -p cirquora-netd --bin cirquora-restore --target "$t" --manifest-path "$SRC/Cargo.toml"
  else
    run env "${PROFILE_ENV[@]}" RUSTFLAGS="-C target-feature=+crt-static" "${BUILD[@]}" --target "$t"
  fi
  run cp "${CARGO_TARGET_DIR:-$SRC/target}/$t/release/cirquora-restore.exe" "$OUT/$t/"
  log "NOTE: Authenticode-sign cirquora-restore.exe (signtool sign /fd SHA256 /tr <timestamp-url> /td SHA256 ...)"
}
case "$WHAT" in linux) linux;; macos) macos;; windows) windows;; all) linux; [ "$(uname -s)" = Darwin ] && macos; windows;; esac
if [ "$DRY" != 1 ]; then
  for d in "$OUT"/*/; do [ -d "$d" ] && cp "$SRC/deploy/netd/RESTORE.txt" "$d/RESTORE.txt"; done
  ( cd "$OUT" && find . -type f \( -name 'cirquora-restore*' \) -print0 | xargs -0 shasum -a 256 > SHA256SUMS ) && log "wrote $OUT/SHA256SUMS"
fi
