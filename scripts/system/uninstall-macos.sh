#!/usr/bin/env bash
# Uninstall the developer-installed helper (macOS). Same contract as uninstall-linux.sh: restore first, refuse
# to remove anything if the network could not be cleaned.
#   sudo uninstall-macos.sh [--yes] [--dry-run] [--purge]      (--purge also deletes the _cirquora account)
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
PURGE=0
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
for a in "$@"; do case "$a" in --purge) PURGE=1;; -h|--help) sed -n 2,5p "$0"; exit 0;; *) die "unknown argument: $a";; esac; done
[ "$(uname -s)" = Darwin ] || die "macOS only"
need_root
LABEL=dev.cirquora.netd
RB=/usr/local/sbin/cirquora-restore; [ -x "$RB" ] || RB="$HERE/cirquora-restore"
# no explicit --state-dir: the code default, and cirquora-restore refuses an explicit one under sudo/pkexec
RF=(); [ "$DRY" = 1 ] && RF+=(--dry-run)
if [ "$YES" != 1 ] && [ "$DRY" != 1 ]; then
  printf 'This removes the helper AND all Cirquora network protection. Type yes: '; read -r a; [ "$a" = yes ] || die aborted
fi
RF+=(--yes)
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
for f in lib.sh verify-clean.sh; do [ -f "$HERE/$f" ] && cp "$HERE/$f" "$WORK/$f"; done; chmod +x "$WORK"/*.sh

log "== 1/4 restore (nothing is removed if this fails)"
[ -x "$RB" ] || [ "$DRY" = 1 ] || die "cirquora-restore not found; cannot clean the network safely"
run "$RB" ${RF[@]+"${RF[@]}"} || die "restore failed: NOT uninstalling"
log "== 2/4 unload daemon, restore again"
# engine and controller first (stopping them never touches the pf rules), then the helper
for l in dev.cirquora.engine dev.cirquora.gateway "$LABEL"; do run launchctl bootout "system/$l" 2>/dev/null || true; done
run "$RB" ${RF[@]+"${RF[@]}"} || die "second restore failed; daemon unloaded, files kept"
log "== 3/4 verify"
VF=(--runtime-only); [ "$DRY" = 1 ] && VF+=(--dry-run)
"$WORK/verify-clean.sh" "${VF[@]}" || die "network not clean; files kept"
log "== 4/4 remove"
remove /Library/LaunchDaemons/$LABEL.plist /Library/LaunchDaemons/dev.cirquora.gateway.plist /Library/LaunchDaemons/dev.cirquora.engine.plist \
       /Library/PrivilegedHelperTools/$LABEL /Library/PrivilegedHelperTools/dev.cirquora.gateway /Library/PrivilegedHelperTools/dev.cirquora.engine \
       /usr/local/sbin/cirquora-svc-check /var/log/cirquora-gateway.log /var/log/cirquora-engine.log "/Library/Application Support/Cirquora" \
       /var/log/cirquora-netd.log /var/log/cirquora-netd-rearm.log /usr/local/sbin/cirquora-restore
if [ "$PURGE" = 1 ]; then
  for a in _cirquora _cirquora_gw; do run dscl . -delete "/Users/$a" || true; run dscl . -delete "/Groups/$a" || true; done
  run dscl . -delete /Groups/_cirquora_ipc || true
fi
KU=(--keep-user); [ "$PURGE" = 1 ] && KU=()
if [ "$DRY" != 1 ]; then "$WORK/verify-clean.sh" "${KU[@]+"${KU[@]}"}" || warn "leftovers remain"; fi
log "== uninstalled"
