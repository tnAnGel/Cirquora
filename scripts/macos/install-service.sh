#!/usr/bin/env bash
# Install the Cirquora daemon as a per-user launchd LaunchAgent (macOS).
# Env overrides: LABEL, BIN, DATA_DIR, SOCKET, LOG_DIR, PLIST_DIR.
# Usage: scripts/macos/install-service.sh [--bin /path/to/cirquora-daemon]
set -euo pipefail
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 2; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TEMPLATE="${TEMPLATE:-$HERE/../../deploy/dev.cirquora.daemon.plist}"
LABEL="${LABEL:-dev.cirquora.daemon}"
BIN="${BIN:-}"
while [ $# -gt 0 ]; do
  case "$1" in
    --bin) BIN="$2"; shift 2;;
    -h|--help) sed -n 2,5p "$0"; exit 0;;
    *) echo "unknown argument: $1" >&2; exit 2;;
  esac
done
[ -n "$BIN" ] || for c in /usr/local/bin/cirquora-daemon /opt/homebrew/bin/cirquora-daemon "$(command -v cirquora-daemon || true)"; do
  [ -n "$c" ] && [ -x "$c" ] && BIN="$c" && break
done
[ -n "$BIN" ] && [ -x "$BIN" ] || { echo "cirquora-daemon not found; pass --bin or BIN=" >&2; exit 3; }
DATA_DIR="${DATA_DIR:-$HOME/Library/Application Support/dev.cirquora.daemon}"
SOCKET="${SOCKET:-$DATA_DIR/cirquora.sock}"
LOG_DIR="${LOG_DIR:-$HOME/Library/Logs/Cirquora}"
PLIST_DIR="${PLIST_DIR:-$HOME/Library/LaunchAgents}"
PLIST="$PLIST_DIR/$LABEL.plist"
case "$BIN$DATA_DIR$SOCKET$LOG_DIR$LABEL" in *'&'*|*'|'*|*'<'*|*'>'*) echo "paths must not contain & | < >" >&2; exit 2;; esac
# sun_path limit is 104 bytes on macOS
[ "${#SOCKET}" -lt 100 ] || { echo "socket path too long (${#SOCKET}); set SOCKET= to a shorter path" >&2; exit 2; }

mkdir -p "$DATA_DIR" "$LOG_DIR" "$PLIST_DIR"
chmod 700 "$DATA_DIR"
sed -e "s|@LABEL@|$LABEL|g" -e "s|@BIN@|$BIN|g" -e "s|@DATA_DIR@|$DATA_DIR|g" \
    -e "s|@SOCKET@|$SOCKET|g" -e "s|@LOG_DIR@|$LOG_DIR|g" "$TEMPLATE" > "$PLIST"
plutil -lint "$PLIST" >/dev/null
DOM="gui/$(id -u)"
launchctl bootout "$DOM/$LABEL" 2>/dev/null || true
launchctl bootstrap "$DOM" "$PLIST"
launchctl enable "$DOM/$LABEL" 2>/dev/null || true
launchctl kickstart "$DOM/$LABEL" >/dev/null 2>&1 || true
echo "installed $LABEL"
echo "  plist:  $PLIST"
echo "  data:   $DATA_DIR"
echo "  socket: $SOCKET"
echo "  log:    $LOG_DIR/$LABEL.log"
echo "  status: launchctl print $DOM/$LABEL | head -20"
