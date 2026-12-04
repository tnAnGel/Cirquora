#!/usr/bin/env bash
# Shared helpers for the Cirquora helper install scripts (Linux/macOS). Sourced, not executed.
# Contract: every state-changing step goes through `run` / `put` / `remove`, which honour --dry-run.

# shellcheck disable=SC2034  # YES is read by the sourcing scripts
DRY=0
YES=0
log()  { printf '%s\n' "$*"; }
warn() { printf 'WARNING: %s\n' "$*" >&2; }
die()  { printf 'ERROR: %s\n' "$*" >&2; exit 1; }

# run CMD ARGS...   print "+ cmd args" (dry-run) or execute. Never goes through a shell.
run() {
  if [ "$DRY" = 1 ]; then printf '+ %s\n' "$*"; return 0; fi
  "$@"
}
# put MODE OWNER:GROUP SRC DEST   atomic install (temp file in the destination dir + rename).
put() {
  local mode="$1" own="$2" src="$3" dest="$4" tmp
  if [ "$DRY" = 1 ]; then printf '+ install -m %s -o %s %s %s (atomic)\n' "$mode" "$own" "$src" "$dest"; return 0; fi
  [ -f "$src" ] || die "missing source file: $src"
  tmp="$(dirname "$dest")/.$(basename "$dest").new.$$"
  install -m "$mode" "$src" "$tmp"
  chown "$own" "$tmp"
  mv -f "$tmp" "$dest"
}
# remove PATH...   rm -rf, but refuse anything that is not an absolute, non-trivial path.
remove() {
  local p
  for p in "$@"; do
    case "$p" in /|/usr|/etc|/var|/lib|/bin|/home|/Library|/System|'') die "refusing to remove '$p'";; /*) ;; *) die "refusing relative path '$p'";; esac
    if [ "$DRY" = 1 ]; then printf '+ rm -rf %s\n' "$p"; continue; fi
    rm -rf -- "$p"
  done
}
need_root() {
  [ "$DRY" = 1 ] && return 0
  [ "$(id -u)" = 0 ] || die "must run as root (try: sudo $0 ...)"
}
have() { command -v "$1" >/dev/null 2>&1; }
# Parse the flags every script shares. Sets DRY/YES, leaves the rest in ARGS.
parse_common() {
  ARGS=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --dry-run) DRY=1;;
      --yes|-y) YES=1;;
      *) ARGS+=("$1");;
    esac
    shift
  done
}
