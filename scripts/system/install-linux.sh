#!/usr/bin/env bash
# Install the Cirquora network helper on Linux (systemd). Idempotent. Needs root (pkexec/sudo).
#
#   install-linux.sh --user NAME [--bin-dir DIR] [--dry-run] [--reset-config] [--no-start]
#
# --user      the desktop user who may USE the service (added to group `cirquora`, listed in service.json user_uids).
#             The user is NOT a peer of the helper and NOT the engine (three distinct identities).
# --bin-dir   directory holding cirquora-netd, cirquora-restore, cirquora-gateway, cirquora-daemon and
#             cirquora-svc-check (default: directory of this script, then ../bin)
# --dry-run   print every step, change nothing
# Installs: /usr/lib/cirquora/{cirquora-netd,cirquora-restore,cirquora-gateway,cirquora-daemon,cirquora-svc-check,
#           system/*.sh}, /usr/sbin/cirquora-restore, units cirquora-netd(+reapply), cirquora-gateway and
#           cirquora-engine, sysusers (cirquora-tor = engine, cirquora-ctl = controller, groups cirquora and
#           cirquora-gw), polkit actions, /etc/cirquora/{netd,service}.json (DISTINCT allowed vs engine identities,
#           checked by cirquora-svc-check), /var/lib/cirquora-netd, /var/lib/cirquora-engine (by the unit).
# The user has to log in again for the new group membership to take effect.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
USER_NAME=""; BIN_DIR=""; RESET_CFG=0; START=1
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
while [ $# -gt 0 ]; do
  case "$1" in
    --user) USER_NAME="${2:?--user needs a name}"; shift;;
    --bin-dir) BIN_DIR="${2:?}"; shift;;
    --reset-config) RESET_CFG=1;;
    --no-start) START=0;;
    -h|--help) sed -n 2,10p "$0"; exit 0;;
    *) die "unknown argument: $1";;
  esac
  shift
done
[ "$(uname -s)" = Linux ] || die "Linux only"
need_root
DEPLOY="${DEPLOY_DIR:-}"
if [ -z "$DEPLOY" ]; then for d in "$HERE/../../deploy/netd" "$HERE/deploy" "$HERE/../deploy/netd"; do [ -f "$d/cirquora-netd.service" ] && DEPLOY="$d" && break; done; fi
[ -n "$DEPLOY" ] || die "cannot find the deploy/netd files (set DEPLOY_DIR)"
if [ -z "$BIN_DIR" ]; then for d in "$HERE" "$HERE/../bin" "$HERE/../../target/release"; do [ -f "$d/cirquora-netd" ] && [ -f "$d/cirquora-gateway" ] && BIN_DIR="$d" && break; done; fi
for b in cirquora-netd cirquora-restore cirquora-gateway cirquora-daemon cirquora-svc-check; do
  [ -f "${BIN_DIR:-/nonexistent}/$b" ] || die "$b not found in the binary directory (use --bin-dir): the privilege-separated service needs all five binaries"
done
[ -n "$USER_NAME" ] || USER_NAME="${SUDO_USER:-${PKEXEC_UID:+$(id -nu "$PKEXEC_UID")}}"
[ -n "$USER_NAME" ] || die "--user is required (the desktop user that may control the helper)"
UID_N="$(id -u "$USER_NAME")" || die "no such user: $USER_NAME"
[ "$UID_N" != 0 ] || die "--user must not be root"

# Preflight: the backend needs these (BACKENDS.md: capabilities). Refuse early instead of installing a dead helper.
for t in nft ip; do
  have "$t" || [ -x "/usr/sbin/$t" ] || [ -x "/sbin/$t" ] || die "required tool missing: $t (install nftables and iproute2)"
done
have systemctl || die "systemd is required"

LIB=/usr/lib/cirquora
log "== users (engine, controller, groups)"
if [ "$DRY" = 1 ]; then
  log "+ systemd-sysusers $DEPLOY/cirquora-sysusers.conf   (cirquora-tor=engine, cirquora-ctl=controller, groups cirquora, cirquora-gw)"
elif ! have systemd-sysusers; then
  for g in cirquora-tor cirquora-ctl cirquora cirquora-gw; do getent group "$g" >/dev/null || groupadd --system "$g"; done
  getent passwd cirquora-tor >/dev/null || useradd --system --gid cirquora-tor --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin cirquora-tor
  getent passwd cirquora-ctl >/dev/null || useradd --system --gid cirquora-ctl --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin cirquora-ctl
  usermod -aG cirquora-gw cirquora-ctl
else
  put 0644 root:root "$DEPLOY/cirquora-sysusers.conf" /usr/lib/sysusers.d/cirquora.conf
  run systemd-sysusers /usr/lib/sysusers.d/cirquora.conf
fi
if [ "$DRY" = 1 ]; then
  # accounts that do not exist yet get placeholder ids (dry-run creates nothing); existing ones are checked for real
  TOR_UID="$(id -u cirquora-tor 2>/dev/null || echo 998)"; CTL_UID="$(id -u cirquora-ctl 2>/dev/null || echo 997)"
else
  TOR_UID="$(id -u cirquora-tor)"; CTL_UID="$(id -u cirquora-ctl)"
fi
# The identities must be three different accounts, none of them root: refuse before anything else is written.
[ "$UID_N" != "$TOR_UID" ] && [ "$UID_N" != "$CTL_UID" ] || die "--user $USER_NAME is one of the Cirquora service accounts; it must be the interactive user"
[ "$TOR_UID" != "$CTL_UID" ] && [ "$TOR_UID" != 0 ] && [ "$CTL_UID" != 0 ] || die "engine and controller accounts must be two different non-root accounts"
log "identities: engine cirquora-tor=$TOR_UID, controller cirquora-ctl=$CTL_UID, interactive user $USER_NAME=$UID_N"
log "+ usermod -aG cirquora $USER_NAME   (group of the users of the service; log in again to pick it up)"
[ "$DRY" = 1 ] || usermod -aG cirquora "$USER_NAME"

log "== files"
run install -d -m 0755 -o root -g root "$LIB" "$LIB/system" /etc/cirquora
run install -d -m 0700 -o root -g root /var/lib/cirquora-netd
# Atomic replace: a running helper keeps its old inode; the new one is used at the next (re)start.
put 0755 root:root "$BIN_DIR/cirquora-netd" "$LIB/cirquora-netd"
put 0755 root:root "$BIN_DIR/cirquora-restore" "$LIB/cirquora-restore"
put 0755 root:root "$BIN_DIR/cirquora-restore" /usr/sbin/cirquora-restore
put 0755 root:root "$BIN_DIR/cirquora-gateway" "$LIB/cirquora-gateway"
put 0755 root:root "$BIN_DIR/cirquora-daemon" "$LIB/cirquora-daemon"
put 0755 root:root "$BIN_DIR/cirquora-svc-check" "$LIB/cirquora-svc-check"
for s in lib.sh install-linux.sh uninstall-linux.sh restore-linux.sh update-linux.sh verify-clean.sh; do
  if [ -f "$HERE/$s" ]; then put 0755 root:root "$HERE/$s" "$LIB/system/$s"; fi
done
if [ "$DRY" = 1 ] || [ -f "$DEPLOY/RESTORE.txt" ]; then put 0644 root:root "$DEPLOY/RESTORE.txt" "$LIB/RESTORE.txt"; fi

log "== config (netd.json: allowed = controller, pin = engine; service.json: the three roles)"
CFG=/etc/cirquora/netd.json
SVC=/etc/cirquora/service.json
if [ "$DRY" = 1 ]; then
  log "+ write $CFG  allowed_uids=[$CTL_UID] (controller)  engine_uids=[$TOR_UID] (engine)   (kept if it exists, unless --reset-config)"
  log "+ write $SVC  engine_uids=[$TOR_UID] controller_uids=[$CTL_UID] user_uids=[$UID_N]   (existing users are kept)"
else
  if [ ! -e "$CFG" ] || [ "$RESET_CFG" = 1 ]; then
    tmp="$(mktemp /etc/cirquora/.netd.json.XXXXXX)"
    # The helper's only peer is the CONTROLLER; the pinned engine identity is the ENGINE account. Never the user.
    # require_off_confirmation=false: the helper's peer is the gateway, which already refuses disarm/restore without a
    # grant from an interactive user (peer-credential checked on its control socket); the root-minted one-time token of
    # `cirquora-netd confirm` would make every Disconnect an OS authentication prompt. Set it to true and hand the token
    # over (CLI: CIRQUORA_OFF_TOKEN) for a hardened deployment. Rationale: docs/design-notes.md, whole-system mode.
    printf '{\n  "socket": "/run/cirquora-netd/netd.sock",\n  "allowed_uids": [%s],\n  "state_dir": "/var/lib/cirquora-netd",\n  "audit_log": "/var/lib/cirquora-netd/audit.log",\n  "engine_uids": [%s],\n  "require_off_confirmation": false,\n  "reconcile_secs": 10\n}\n' "$CTL_UID" "$TOR_UID" > "$tmp"
    chown root:root "$tmp"; chmod 0644 "$tmp"; mv -f "$tmp" "$CFG"
  fi
  USERS="$UID_N"
  if [ -e "$SVC" ] && [ "$RESET_CFG" != 1 ]; then
    OLD="$(sed -n 's/.*"user_uids": *\[\([0-9, ]*\)\].*/\1/p' "$SVC" | tr -d ' ')"
    [ -z "$OLD" ] || USERS="$(printf '%s,%s' "$OLD" "$UID_N" | tr ',' '\n' | grep -v '^$' | sort -nu | paste -sd, -)"
  fi
  tmp="$(mktemp /etc/cirquora/.service.json.XXXXXX)"
  printf '{\n  "engine_uids": [%s],\n  "controller_uids": [%s],\n  "user_uids": [%s],\n  "netd_config": "%s",\n  "ipc_socket": "/run/cirquora/daemon.sock",\n  "gateway_socket": "/run/cirquora-gateway/gateway.sock",\n  "control_socket": "/run/cirquora-control/control.sock",\n  "netd_socket": "/run/cirquora-netd/netd.sock"\n}\n' "$TOR_UID" "$CTL_UID" "$USERS" "$CFG" > "$tmp"
  chown root:root "$tmp"; chmod 0644 "$tmp"; mv -f "$tmp" "$SVC"
  # The invariant: distinct identities, helper peers = controller only, pin = engine only. Refuse otherwise (an old
  # netd.json that lists the user as a helper peer, or pins the user as the engine, fails here).
  "$LIB/cirquora-svc-check" config || die "$CFG and $SVC violate the privilege-separation invariant (see above); fix them or re-run with --reset-config"
fi

log "== systemd units and polkit"
put 0644 root:root "$DEPLOY/cirquora-netd.service" /etc/systemd/system/cirquora-netd.service
put 0644 root:root "$DEPLOY/cirquora-netd-reapply.service" /etc/systemd/system/cirquora-netd-reapply.service
put 0644 root:root "$DEPLOY/cirquora-tmpfiles.conf" /usr/lib/tmpfiles.d/cirquora.conf
run systemd-tmpfiles --create /usr/lib/tmpfiles.d/cirquora.conf
put 0644 root:root "$DEPLOY/cirquora-gateway.service" /etc/systemd/system/cirquora-gateway.service
put 0644 root:root "$DEPLOY/cirquora-engine.service" /etc/systemd/system/cirquora-engine.service
if [ "$DRY" = 1 ] || [ -d /usr/share/polkit-1/actions ]; then
  run install -d -m 0755 /usr/share/polkit-1/actions
  put 0644 root:root "$DEPLOY/dev.cirquora.netd.policy" /usr/share/polkit-1/actions/dev.cirquora.netd.policy
else
  warn "polkit not installed: GUI prompts will not work; use sudo (see $DEPLOY/cirquora-restore.sudoers)"
fi
run systemctl daemon-reload
run systemctl enable cirquora-netd-reapply.service cirquora-netd.service cirquora-gateway.service cirquora-engine.service
if [ "$START" = 1 ]; then
  # `start` (not restart) of the helper: if it already runs (re-install) its rules and connections stay as they are.
  run systemctl start cirquora-netd-reapply.service
  run systemctl start cirquora-netd.service
  # controller first, then the engine (which reaches the helper only through the gateway)
  run systemctl start cirquora-gateway.service
  run systemctl start cirquora-engine.service
fi
log "== done: helper and background service installed. Log in again (group cirquora).  Emergency restore: sudo cirquora-restore (see $LIB/RESTORE.txt)"
