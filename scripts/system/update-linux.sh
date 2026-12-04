#!/usr/bin/env bash
# Update the helper binaries WITHOUT a leak window (threat model V25, LT-L-UPDATE).
#   update-linux.sh --bin-dir DIR [--dry-run] [--skip-plan-check]
#
# Why it is safe: the kill switch is kernel state (nft table `inet cirquora`), independent of any Cirquora
# process (invariant I5). Replacing the binary and restarting the helper never touches it, so the sequence below
# contains no `restore`, no `disarm`, no `systemctl stop` of the reapply unit, and no `nft` write at all.
#   1. snapshot   `nft list table inet cirquora` (if present)
#   2. preflight  new files exist and are ELF; new cirquora-restore dry-runs; new helper can parse the persisted
#                 plan (a plan it cannot parse would NOT be re-armed at the next boot = fail-open)
#   3. swap       atomic rename of the new binaries (old kept as *.prev)
#   4. restart    cirquora-netd.service only; the helper re-reads the plan, serves again
#   5. compare    the nft table must still exist with policy drop (fatal if not); a differing dump is reported
#   6. rollback   if the new helper does not become active, put *.prev back and restart; rules stayed throughout.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
BIN_DIR=""; SKIP_PLAN=0
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
while [ $# -gt 0 ]; do
  case "$1" in --bin-dir) BIN_DIR="${2:?}"; shift;; --skip-plan-check) SKIP_PLAN=1;; -h|--help) sed -n 2,5p "$0"; exit 0;; *) die "unknown argument: $1";; esac; shift
done
need_root
[ -f "${BIN_DIR:-/nonexistent}/cirquora-netd" ] && [ -f "$BIN_DIR/cirquora-restore" ] || die "--bin-dir must hold cirquora-netd and cirquora-restore"
LIB="${LIB_DIR:-/usr/lib/cirquora}"
[ -x "$LIB/cirquora-netd" ] || die "helper is not installed ($LIB/cirquora-netd); use install-linux.sh"

is_elf() { [ "$(head -c4 "$1" | od -An -tx1 | tr -d ' \n')" = 7f454c46 ]; }
snap() { if have nft && nft list table inet cirquora >/dev/null 2>&1; then nft list table inet cirquora; else echo "<no table>"; fi; }

log "== 1/6 snapshot"
if [ "$DRY" = 1 ]; then log "+ nft list table inet cirquora > snapshot"; BEFORE="<dry>"; else BEFORE="$(snap)"; fi
log "== 2/6 preflight"
if [ "$DRY" != 1 ]; then
  is_elf "$BIN_DIR/cirquora-netd" || die "$BIN_DIR/cirquora-netd is not an ELF executable"
  is_elf "$BIN_DIR/cirquora-restore" || die "$BIN_DIR/cirquora-restore is not an ELF executable"
  "$BIN_DIR/cirquora-restore" --dry-run --platform linux >/dev/null || die "new cirquora-restore does not run"
  if [ "$SKIP_PLAN" = 0 ] && [ -f /var/lib/cirquora-netd/protection.json ]; then
    # Version/epoch/format gate (downgrade and rollback refusal, V25) and the fail-closed re-arm in dry-run: a non-zero exit of
    # either means the new helper could not re-arm the persisted plan at the next boot (it would install the emergency
    # default-deny and fail the boot unit), so the update is refused BEFORE anything is swapped.
    out="$("$BIN_DIR/cirquora-netd" --check-state --config /etc/cirquora/netd.json 2>&1)" \
      || die "new helper refuses the persisted state (older than the state, rolled-back or newer-format plan): $out"
    out="$("$BIN_DIR/cirquora-netd" --reapply-only --dry-run --config /etc/cirquora/netd.json 2>&1)" \
      || die "new helper cannot re-arm the persisted plan: $out"
  fi
else log "+ verify ELF, run new cirquora-restore --dry-run, run new cirquora-netd --check-state and --reapply-only --dry-run"; fi
log "== 3/6 swap (atomic rename; running helper keeps its old inode)"
for b in cirquora-netd cirquora-restore; do
  if [ "$DRY" = 1 ]; then log "+ cp $LIB/$b $LIB/$b.prev; install new $b; mv -f (atomic)"; else
    cp -p "$LIB/$b" "$LIB/$b.prev"
    put 0755 root:root "$BIN_DIR/$b" "$LIB/$b"
  fi
done
put 0755 root:root "$BIN_DIR/cirquora-restore" /usr/sbin/cirquora-restore
log "== 4/6 restart helper only"
run systemctl restart cirquora-netd.service
if [ "$DRY" = 1 ]; then log "+ wait until cirquora-netd.service is active (<=15 s)"; else
  ok=0; for _ in $(seq 1 30); do systemctl is-active --quiet cirquora-netd.service && { ok=1; break; }; sleep 0.5; done
  sleep 1; systemctl is-active --quiet cirquora-netd.service || ok=0
  if [ "$ok" != 1 ]; then
    warn "new helper did not start: rolling back (rules were never touched)"
    for b in cirquora-netd cirquora-restore; do [ -f "$LIB/$b.prev" ] && mv -f "$LIB/$b.prev" "$LIB/$b"; done
    cp -p "$LIB/cirquora-restore" /usr/sbin/cirquora-restore
    systemctl restart cirquora-netd.service || true
    die "update failed; previous version restored"
  fi
fi
log "== 5/6 compare firewall state"
if [ "$DRY" = 1 ]; then log "+ nft list table inet cirquora | diff snapshot"; else
  AFTER="$(snap)"
  if [ "$BEFORE" != "<no table>" ] && [ "$AFTER" = "<no table>" ]; then die "firewall table DISAPPEARED during update: run cirquora-restore or reconnect; this is a bug"; fi
  if [ "$BEFORE" != "<no table>" ] && ! printf '%s' "$AFTER" | grep -q 'policy drop'; then die "firewall table lost its default-drop policy during update"; fi
  if [ "$BEFORE" != "$AFTER" ]; then
    printf '%s\n' "$BEFORE" > /var/lib/cirquora-netd/update-before.nft; printf '%s\n' "$AFTER" > /var/lib/cirquora-netd/update-after.nft
    warn "firewall table differs (still default-drop). The helper re-arms the persisted plan at start (posture Blocking); see /var/lib/cirquora-netd/update-{before,after}.nft"
  else
    log "firewall table identical before and after"
  fi
fi
log "== 6/6 done"
