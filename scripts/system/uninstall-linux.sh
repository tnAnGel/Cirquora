#!/usr/bin/env bash
# Uninstall the Cirquora helper on Linux. Refuses to leave rules behind (threat model V23):
#   1. cirquora-restore FIRST while the helper is still installed; if it fails nothing is removed.
#   2. stop/disable units (the helper's watchdog could re-arm), restore again, verify the network is clean.
#   3. only then remove files, units, config, state, polkit action (and with --purge the cirquora-tor account).
#   uninstall-linux.sh [--yes] [--dry-run] [--purge]
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
PURGE=0
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
for a in "$@"; do case "$a" in --purge) PURGE=1;; -h|--help) sed -n 2,7p "$0"; exit 0;; *) die "unknown argument: $a";; esac; done
need_root
[ "$(uname -s)" = Linux ] || die "Linux only"
RFLAGS=(); [ "$DRY" = 1 ] && RFLAGS+=(--dry-run); [ "$YES" = 1 ] && RFLAGS+=(--yes)
if [ "$YES" != 1 ] && [ "$DRY" != 1 ]; then
  printf 'This removes the helper AND all Cirquora network protection. Continue? Type yes: '; read -r a; [ "$a" = yes ] || die aborted
  RFLAGS+=(--yes)
fi
# Work from a private copy: the last steps delete /usr/lib/cirquora, where these scripts usually live.
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
for f in lib.sh restore-linux.sh verify-clean.sh; do [ -f "$HERE/$f" ] && cp "$HERE/$f" "$WORK/$f"; done
chmod +x "$WORK"/*.sh
HERE="$WORK"
RESTORE="$HERE/restore-linux.sh"

log "== 1/4 restore network (nothing is removed if this fails)"
"$RESTORE" "${RFLAGS[@]}" || die "restore failed: NOT uninstalling; the helper stays so you can retry. Run: sudo cirquora-restore"
log "== 2/4 stop and disable units, restore again"
# engine first, then the controller (stopping them never touches the kernel rules), then the helper
for u in cirquora-engine.service cirquora-gateway.service cirquora-netd.service cirquora-netd-reapply.service; do
  run systemctl disable --now "$u" 2>/dev/null || true
done
"$RESTORE" "${RFLAGS[@]}" || die "second restore failed; units are disabled, files kept"
log "== 3/4 verify"
if [ -x "$HERE/verify-clean.sh" ]; then
  VF=(--runtime-only); [ "$DRY" = 1 ] && VF+=(--dry-run)
  "$HERE/verify-clean.sh" "${VF[@]}" || die "network is not clean after restore; files kept. Investigate before removing."
fi
log "== 4/4 remove"
remove /etc/systemd/system/cirquora-netd.service /etc/systemd/system/cirquora-netd-reapply.service \
       /etc/systemd/system/cirquora-gateway.service /etc/systemd/system/cirquora-engine.service \
       /var/lib/cirquora-engine /run/cirquora /run/cirquora-gateway /run/cirquora-control /etc/cirquora/service.json \
       /usr/share/polkit-1/actions/dev.cirquora.netd.policy /usr/lib/sysusers.d/cirquora.conf /usr/lib/tmpfiles.d/cirquora.conf /etc/sudoers.d/cirquora-restore \
       /usr/sbin/cirquora-restore /var/lib/cirquora-netd /run/cirquora-netd /etc/cirquora/netd.json
run systemctl daemon-reload
[ "$DRY" = 1 ] || { rmdir /etc/cirquora 2>/dev/null || true; }
if [ "$PURGE" = 1 ]; then
  for a in cirquora-tor cirquora-ctl; do run userdel "$a" 2>/dev/null || true; done
  for g in cirquora-tor cirquora-ctl cirquora cirquora-gw; do run groupdel "$g" 2>/dev/null || true; done
  remove /var/lib/cirquora-tor
fi
# Last: the scripts and binaries themselves (this script lives in /usr/lib/cirquora/system when run from there).
remove /usr/lib/cirquora
if [ "$DRY" != 1 ]; then
  KU=(--keep-user); [ "$PURGE" = 1 ] && KU=()
  if [ -x "$HERE/verify-clean.sh" ]; then "$HERE/verify-clean.sh" "${KU[@]+"${KU[@]}"}" || warn "leftovers remain (see above)"; fi
fi
log "== uninstalled"
