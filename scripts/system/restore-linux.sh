#!/usr/bin/env bash
# Emergency restore of the network (Linux). Removes every Cirquora rule, route, TUN device and DNS override.
# Works without the helper and without the app. Idempotent.
#   restore-linux.sh [--yes] [--dry-run] [--state-dir DIR]
# Uses cirquora-restore (preferred); if it is missing, falls back to plain nft/ip commands.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
# Only passed on when the caller gave one: cirquora-restore REFUSES an explicit --state-dir under sudo/pkexec,
# which is exactly how this script and uninstall-linux.sh normally run (found on a real Linux VM: sudo uninstall aborted).
STATE_DIR=""
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
while [ $# -gt 0 ]; do
  case "$1" in --state-dir) STATE_DIR="${2:?}"; shift;; *) die "unknown argument: $1";; esac; shift
done
need_root
RB=""
for c in /usr/sbin/cirquora-restore /usr/lib/cirquora/cirquora-restore "$HERE/cirquora-restore" "$HERE/../bin/cirquora-restore"; do [ -x "$c" ] && RB="$c" && break; done
FLAGS=()
[ -n "$STATE_DIR" ] && FLAGS+=(--state-dir "$STATE_DIR")
STATE_DIR="${STATE_DIR:-/var/lib/cirquora-netd}"
[ "$DRY" = 1 ] && FLAGS+=(--dry-run)
[ "$YES" = 1 ] && FLAGS+=(--yes)
if [ -n "$RB" ]; then
  "$RB" "${FLAGS[@]}"
  exit $?
fi
warn "cirquora-restore not found: using the plain nft/ip fallback"
if [ "$DRY" != 1 ] && [ "$YES" != 1 ]; then
  printf 'This removes ALL Cirquora network protection. Type yes to continue: '; read -r a; [ "$a" = yes ] || die aborted
fi
have nft || die "nft not found; cannot remove the firewall table"
rc=0
if [ "$DRY" = 1 ]; then run nft delete table inet cirquora
elif nft list table inet cirquora >/dev/null 2>&1; then nft delete table inet cirquora || rc=1; fi
if have ip; then
  for l in $(ip -o link show 2>/dev/null | sed -n 's/^[0-9]*: \([^:@]*\).*/\1/p' | grep -E '^(cirquora|cqtun)' || true); do
    run ip link del "$l" || rc=1
  done
fi
run rm -f "$STATE_DIR/protection.json" "$STATE_DIR/tun.name"
exit $rc
