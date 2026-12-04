#!/usr/bin/env bash
# Build the five whole-system service binaries and stage them for the desktop bundle.
#   stage-helper-bins.sh [--target TRIPLE|universal-apple-darwin] [--profile release|debug] [--out DIR] [--dry-run]
# Builds cirquora-netd, cirquora-restore, cirquora-gateway, cirquora-daemon and cirquora-svc-check (`--locked`; the helper
# binaries are release builds by default even for a debug desktop bundle: a debug daemon is hundreds of MB) and copies them
# to apps/desktop/src-tauri/helper-bin/ (git-ignored). `cargo tauri build --config tauri.helper-bin.conf.json` then puts them
# in the bundle under system/bin/ and build.rs bakes their SHA-256 into the app (docs/system-mode-desktop.md, section 4).
# Builds and copies only: nothing is installed, no privileges are used, the network is not touched.
# Windows has its own twin in scripts/build.bat (and needs wintun.dll + wintun.dll.sha256 in the same directory).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
SRC="$(cd "$HERE/../.." && pwd)"
TARGET=""; PROFILE=release; OUT="$SRC/apps/desktop/src-tauri/helper-bin"
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
while [ $# -gt 0 ]; do
  case "$1" in --target) TARGET="${2:?}"; shift;; --profile) PROFILE="${2:?}"; shift;; --out) OUT="${2:?}"; shift;;
    -h|--help) sed -n 2,10p "$0"; exit 0;; *) die "unknown argument: $1";; esac; shift
done
case "$PROFILE" in release|debug) ;; *) die "--profile must be release or debug";; esac
BINS=(cirquora-netd cirquora-restore cirquora-gateway cirquora-daemon cirquora-svc-check)
PFLAG=(); [ "$PROFILE" = release ] && PFLAG=(--release)
TD="${CARGO_TARGET_DIR:-$SRC/target}"
build_one() { # triple-or-empty
  local t=()
  [ -z "$1" ] || t=(--target "$1")
  ( cd "$SRC" && run cargo build --locked "${PFLAG[@]+"${PFLAG[@]}"}" "${t[@]+"${t[@]}"}" \
      -p cirquora-netd -p cirquora-daemon -p cirquora-system \
      --bin cirquora-netd --bin cirquora-restore --bin cirquora-gateway --bin cirquora-daemon --bin cirquora-svc-check )
}
src_dir() { # triple-or-empty
  if [ -n "$1" ]; then printf '%s/%s/%s' "$TD" "$1" "$PROFILE"; else printf '%s/%s' "$TD" "$PROFILE"; fi
}
run mkdir -p "$OUT"
if [ "$TARGET" = universal-apple-darwin ]; then
  have lipo || die "lipo is required for a universal build (macOS)"
  build_one aarch64-apple-darwin; build_one x86_64-apple-darwin
  for b in "${BINS[@]}"; do
    run lipo -create -output "$OUT/$b" "$(src_dir aarch64-apple-darwin)/$b" "$(src_dir x86_64-apple-darwin)/$b"
  done
else
  build_one "$TARGET"
  for b in "${BINS[@]}"; do
    [ "$DRY" = 1 ] || [ -f "$(src_dir "$TARGET")/$b" ] || die "expected binary not found: $(src_dir "$TARGET")/$b"
    run cp -f "$(src_dir "$TARGET")/$b" "$OUT/$b"
  done
fi
for b in "${BINS[@]}"; do run chmod 0755 "$OUT/$b"; done
log "staged ${#BINS[@]} helper binaries in $OUT"
