#!/usr/bin/env bash
# DEVELOPER install of the Cirquora privileged helper on macOS (sudo, launchd system daemon).
# Production installs use SMAppService from the signed app (see docs/system-mode-install.md); this script is the
# manual equivalent for developers. NEVER run it on a machine whose network you cannot afford to lose.
#   sudo install-macos.sh --user NAME [--bin-dir DIR] [--dry-run] [--reset-config]
# Installs the helper (root), the CONTROLLER daemon dev.cirquora.gateway (_cirquora_gw: the helper's only peer) and the
# ENGINE daemon dev.cirquora.engine (_cirquora: the pf-exempt identity, NOT a helper peer); the interactive user only
# uses them (group _cirquora_ipc). Three distinct identities; netd.json and service.json are written with
# DISTINCT allowed/engine identities and checked by cirquora-svc-check. Needs cirquora-netd, cirquora-restore,
# cirquora-gateway, cirquora-daemon and cirquora-svc-check in --bin-dir.
# Idempotent. --dry-run prints every command and changes nothing (also runs unprivileged).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
USER_NAME=""; BIN_DIR=""; RESET_CFG=0
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
while [ $# -gt 0 ]; do
  case "$1" in --user) USER_NAME="${2:?}"; shift;; --bin-dir) BIN_DIR="${2:?}"; shift;; --reset-config) RESET_CFG=1;;
    -h|--help) sed -n 2,8p "$0"; exit 0;; *) die "unknown argument: $1";; esac; shift
done
[ "$(uname -s)" = Darwin ] || die "macOS only"
need_root
DEPLOY="${DEPLOY_DIR:-$HERE/../../deploy/netd}"
for f in dev.cirquora.netd.plist dev.cirquora.gateway.plist dev.cirquora.engine.plist; do [ -f "$DEPLOY/$f" ] || die "plist template $f not found in $DEPLOY"; done
if [ -z "$BIN_DIR" ]; then for d in "$HERE" "$HERE/../bin" "$HERE/../../target/release"; do [ -f "$d/cirquora-netd" ] && BIN_DIR="$d" && break; done; fi
for b in cirquora-netd cirquora-restore cirquora-gateway cirquora-daemon cirquora-svc-check; do
  [ -f "${BIN_DIR:-/nonexistent}/$b" ] || die "$b not found in the binary directory (use --bin-dir): the privilege-separated service needs all five binaries"
done
[ -n "$USER_NAME" ] || USER_NAME="${SUDO_USER:-}"
[ -n "$USER_NAME" ] || die "--user is required"
UID_N="$(id -u "$USER_NAME")" || die "no such user: $USER_NAME"
[ "$UID_N" != 0 ] || die "--user must not be root"
for t in /sbin/pfctl /sbin/route /sbin/ifconfig /usr/sbin/networksetup; do [ -x "$t" ] || die "required tool missing: $t"; done
if [ "$DRY" != 1 ] && [ "$(sw_vers -productVersion | cut -d. -f1)" -lt 12 ]; then die "macOS 12 or newer required"; fi

LABEL=dev.cirquora.netd
HELPER=/Library/PrivilegedHelperTools/$LABEL
PLIST=/Library/LaunchDaemons/$LABEL.plist
APPSUP="/Library/Application Support/Cirquora"
CFG="$APPSUP/netd.json"
LOG=/var/log/cirquora-netd.log

# mkaccount NAME REALNAME   create a hidden system user + same-named primary group with a free id in 200..399.
mkaccount() {
  local name="$1" real="$2" id_n=""
  if [ "$DRY" = 1 ]; then
    log "+ dscl . -create /Groups/$name PrimaryGroupID <free gid 200..399>; dscl . -create /Users/$name UniqueID <same id> PrimaryGroupID <same id> UserShell /usr/bin/false NFSHomeDirectory /var/empty RealName '$real' IsHidden 1   (skipped if it exists)"
    return 0
  fi
  dscl . -read "/Users/$name" >/dev/null 2>&1 && return 0
  for i in $(seq 200 399); do
    dscl . -search /Users UniqueID "$i" 2>/dev/null | grep -q . && continue
    dscl . -search /Groups PrimaryGroupID "$i" 2>/dev/null | grep -q . && continue
    id_n="$i"; break
  done
  [ -n "$id_n" ] || die "no free system id in 200..399"
  dscl . -create "/Groups/$name"; dscl . -create "/Groups/$name" PrimaryGroupID "$id_n"; dscl . -create "/Groups/$name" RealName "$real"
  dscl . -create "/Users/$name"; dscl . -create "/Users/$name" UniqueID "$id_n"; dscl . -create "/Users/$name" PrimaryGroupID "$id_n"
  dscl . -create "/Users/$name" UserShell /usr/bin/false; dscl . -create "/Users/$name" RealName "$real"
  dscl . -create "/Users/$name" NFSHomeDirectory /var/empty; dscl . -create "/Users/$name" IsHidden 1
  dscl . -create "/Users/$name" Password '*'
}
# mkgroup NAME REALNAME   a plain group (no user), free gid in 200..399.
mkgroup() {
  local name="$1" real="$2" id_n=""
  if [ "$DRY" = 1 ]; then log "+ dscl . -create /Groups/$name PrimaryGroupID <free gid 200..399> RealName '$real'   (skipped if it exists)"; return 0; fi
  dscl . -read "/Groups/$name" >/dev/null 2>&1 && return 0
  for i in $(seq 200 399); do
    dscl . -search /Users UniqueID "$i" 2>/dev/null | grep -q . && continue
    dscl . -search /Groups PrimaryGroupID "$i" 2>/dev/null | grep -q . && continue
    id_n="$i"; break
  done
  [ -n "$id_n" ] || die "no free system id in 200..399"
  dscl . -create "/Groups/$name"; dscl . -create "/Groups/$name" PrimaryGroupID "$id_n"; dscl . -create "/Groups/$name" RealName "$real"
}
log "== accounts: _cirquora = ENGINE (pf 'user _cirquora'), _cirquora_gw = CONTROLLER (sole helper peer), group _cirquora_ipc = users of the service"
mkaccount _cirquora "Cirquora Tor engine"
mkaccount _cirquora_gw "Cirquora controller"
mkgroup _cirquora_ipc "Cirquora service users"
if [ "$DRY" = 1 ]; then ENG_UID=998; CTL_UID=997; else ENG_UID="$(id -u _cirquora)"; CTL_UID="$(id -u _cirquora_gw)"; fi
[ "$UID_N" != "$ENG_UID" ] && [ "$UID_N" != "$CTL_UID" ] || die "--user $USER_NAME is one of the Cirquora service accounts; it must be the interactive user"
[ "$ENG_UID" != "$CTL_UID" ] && [ "$ENG_UID" != 0 ] && [ "$CTL_UID" != 0 ] || die "engine and controller accounts must be two different non-root accounts"
log "identities: engine _cirquora=$ENG_UID, controller _cirquora_gw=$CTL_UID, interactive user $USER_NAME=$UID_N"
if [ "$DRY" = 1 ]; then
  log "+ dseditgroup -o edit -a $USER_NAME -t user _cirquora_ipc        (the user may use the service)"
  log "+ dseditgroup -o edit -a _cirquora -t user _cirquora_gw          (the engine reaches the gateway socket only)"
else
  dseditgroup -o edit -a "$USER_NAME" -t user _cirquora_ipc
  dseditgroup -o edit -a _cirquora -t user _cirquora_gw
fi

log "== files"
run install -d -m 0755 -o root -g wheel /Library/PrivilegedHelperTools "$APPSUP" /usr/local/sbin
put 0755 root:wheel "$BIN_DIR/cirquora-netd" "$HELPER"
put 0755 root:wheel "$BIN_DIR/cirquora-restore" /usr/local/sbin/cirquora-restore
GW_BIN=/Library/PrivilegedHelperTools/dev.cirquora.gateway
ENG_BIN=/Library/PrivilegedHelperTools/dev.cirquora.engine
put 0755 root:wheel "$BIN_DIR/cirquora-gateway" "$GW_BIN"
put 0755 root:wheel "$BIN_DIR/cirquora-daemon" "$ENG_BIN"
put 0755 root:wheel "$BIN_DIR/cirquora-svc-check" /usr/local/sbin/cirquora-svc-check
# Persistent socket directories (/var/run is rebuilt at boot and a service account cannot create one there).
# Sockets inherit the directory's group on BSD, so the group is what restricts access.
SVC_CFG="$APPSUP/service.json"
run install -d -m 0750 -o _cirquora_gw -g _cirquora_gw "$APPSUP/gateway"
run install -d -m 0750 -o _cirquora_gw -g _cirquora_ipc "$APPSUP/control"
run install -d -m 0750 -o _cirquora -g _cirquora_ipc "$APPSUP/engine"
run install -d -m 0700 -o _cirquora -g _cirquora "$APPSUP/engine-data"
if [ "$DRY" = 1 ]; then log "+ codesign --verify --strict $HELPER   (warning only: developer builds may be ad-hoc signed)"; else
  codesign --verify --strict "$HELPER" 2>/dev/null || warn "$HELPER is not validly signed: fine for development, NOT for release (Developer ID required)"
fi
# Socket and state live in $APPSUP (root:wheel 0755, the helper tightens a group/other-writable state dir to 0700 only when it must): /var/run is wiped at boot.
if [ "$DRY" = 1 ]; then
  log "+ write $CFG (socket=$APPSUP/netd.sock, allowed_uids=[$CTL_UID] = controller, engine_uids=[$ENG_UID] = engine; kept if present unless --reset-config)"
  log "+ write $SVC_CFG (engine_uids=[$ENG_UID] controller_uids=[$CTL_UID] user_uids=[$UID_N]; existing users are kept)"
else
  if [ ! -e "$CFG" ] || [ "$RESET_CFG" = 1 ]; then
    tmp="$(mktemp "$APPSUP/.netd.json.XXXXXX")"
    # The helper's only peer is the CONTROLLER; the pinned engine identity is the ENGINE account. Never the user.
    printf '{\n  "socket": "%s/netd.sock",\n  "allowed_uids": [%s],\n  "state_dir": "%s",\n  "audit_log": "%s/audit.log",\n  "engine_uids": [%s],\n  "require_off_confirmation": false,\n  "reconcile_secs": 10\n}\n' "$APPSUP" "$CTL_UID" "$APPSUP" "$APPSUP" "$ENG_UID" > "$tmp"
    chown root:wheel "$tmp"; chmod 0644 "$tmp"; mv -f "$tmp" "$CFG"
  fi
  USERS="$UID_N"
  if [ -e "$SVC_CFG" ] && [ "$RESET_CFG" != 1 ]; then
    OLD="$(sed -n 's/.*"user_uids": *\[\([0-9, ]*\)\].*/\1/p' "$SVC_CFG" | tr -d ' ')"
    [ -z "$OLD" ] || USERS="$(printf '%s,%s' "$OLD" "$UID_N" | tr ',' '\n' | grep -v '^$' | sort -nu | paste -sd, -)"
  fi
  tmp="$(mktemp "$APPSUP/.service.json.XXXXXX")"
  printf '{\n  "engine_uids": [%s],\n  "controller_uids": [%s],\n  "user_uids": [%s],\n  "netd_config": "%s",\n  "ipc_socket": "%s/engine/daemon.sock",\n  "gateway_socket": "%s/gateway/gateway.sock",\n  "control_socket": "%s/control/control.sock",\n  "netd_socket": "%s/netd.sock"\n}\n' "$ENG_UID" "$CTL_UID" "$USERS" "$CFG" "$APPSUP" "$APPSUP" "$APPSUP" "$APPSUP" > "$tmp"
  chown root:wheel "$tmp"; chmod 0644 "$tmp"; mv -f "$tmp" "$SVC_CFG"
  /usr/local/sbin/cirquora-svc-check config --service "$SVC_CFG" || die "$CFG and $SVC_CFG violate the privilege-separation invariant (see above); fix them or re-run with --reset-config"
fi

log "== launchd daemon"
TMP_PLIST="$(mktemp -t cirquora-plist)"; trap 'rm -f "$TMP_PLIST"' EXIT
sed -e "s|@BIN@|$HELPER|g" -e "s|@CONFIG@|$CFG|g" -e "s|@LOG@|$LOG|g" "$DEPLOY/dev.cirquora.netd.plist" > "$TMP_PLIST"
plutil -lint "$TMP_PLIST" >/dev/null || die "generated plist is invalid"
put 0644 root:wheel "$TMP_PLIST" "$PLIST"
# loaded already = this is an update: swap done above is atomic, kickstart -k restarts only the process.
load_job() { # LABEL PLIST
  local label="$1" plist="$2"
  if [ "$DRY" = 1 ]; then log "+ launchctl bootstrap system $plist   (if already loaded: launchctl kickstart -k system/$label instead = update)"; return 0; fi
  if launchctl print "system/$label" >/dev/null 2>&1; then log "$label already loaded: restarting it onto the new binary"; launchctl kickstart -k "system/$label"; else launchctl bootstrap system "$plist"; fi
  launchctl enable "system/$label" || true
}
load_job "$LABEL" "$PLIST"
GW_LABEL=dev.cirquora.gateway; ENG_LABEL=dev.cirquora.engine
GW_PLIST=/Library/LaunchDaemons/$GW_LABEL.plist; ENG_PLIST=/Library/LaunchDaemons/$ENG_LABEL.plist
for pair in "$GW_LABEL:$GW_BIN:$GW_PLIST:/var/log/cirquora-gateway.log" "$ENG_LABEL:$ENG_BIN:$ENG_PLIST:/var/log/cirquora-engine.log"; do
  IFS=: read -r lb bin pl lg <<<"$pair"
  sed -e "s|@BIN@|$bin|g" -e "s|@SERVICE_CONFIG@|$SVC_CFG|g" -e "s|@DATA_DIR@|$APPSUP/engine-data|g" -e "s|@LOG@|$lg|g" "$DEPLOY/$lb.plist" > "$TMP_PLIST"
  plutil -lint "$TMP_PLIST" >/dev/null || die "generated plist $lb is invalid"
  put 0644 root:wheel "$TMP_PLIST" "$pl"
done
load_job "$GW_LABEL" "$GW_PLIST"
load_job "$ENG_LABEL" "$ENG_PLIST"
log "== done. Emergency restore: sudo /usr/local/sbin/cirquora-restore"
