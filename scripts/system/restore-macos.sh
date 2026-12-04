#!/usr/bin/env bash
# Emergency restore (macOS): runs cirquora-restore; plain pfctl fallback if the binary is gone.
#   sudo restore-macos.sh [--yes] [--dry-run]
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
parse_common "$@"
need_root
RB=""; for c in /usr/local/sbin/cirquora-restore "$HERE/cirquora-restore" "$HERE/../bin/cirquora-restore"; do [ -x "$c" ] && RB="$c" && break; done
APPSUP="/Library/Application Support/Cirquora"
# no explicit --state-dir: it is the code default and cirquora-restore refuses an explicit one under sudo/pkexec
F=(); [ "$DRY" = 1 ] && F+=(--dry-run); [ "$YES" = 1 ] && F+=(--yes)
if [ -n "$RB" ]; then exec "$RB" ${F[@]+"${F[@]}"}; fi
warn "cirquora-restore not found: plain pfctl fallback"
if [ "$DRY" != 1 ] && [ "$YES" != 1 ]; then printf 'Type yes to remove all Cirquora protection: '; read -r a; [ "$a" = yes ] || die aborted; fi
run /sbin/pfctl -a com.cirquora -F all
run rm -f /etc/pf.anchors/com.cirquora "$APPSUP/protection.json" "$APPSUP/EMERGENCY-BLOCK.txt"
run launchctl bootout system/dev.cirquora.netd
echo "pf anchor flushed. If a TUN (utunN) from Cirquora is still up it disappears when the helper process exits."
echo "If the main pf ruleset still references the anchor, run: sudo pfctl -f /etc/pf.conf   (system default) or sudo pfctl -d"
