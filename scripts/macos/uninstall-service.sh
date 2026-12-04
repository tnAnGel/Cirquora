#!/usr/bin/env bash
# Remove the Cirquora LaunchAgent. Keeps data and logs unless PURGE=1.
# Env overrides: LABEL, DATA_DIR, LOG_DIR, PLIST_DIR (same as install-service.sh).
set -euo pipefail
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 2; }
LABEL="${LABEL:-dev.cirquora.daemon}"
DATA_DIR="${DATA_DIR:-$HOME/Library/Application Support/dev.cirquora.daemon}"
LOG_DIR="${LOG_DIR:-$HOME/Library/Logs/Cirquora}"
PLIST_DIR="${PLIST_DIR:-$HOME/Library/LaunchAgents}"
PLIST="$PLIST_DIR/$LABEL.plist"
DOM="gui/$(id -u)"
launchctl bootout "$DOM/$LABEL" 2>/dev/null || true
rm -f "$PLIST"
if [ "${PURGE:-0}" = 1 ]; then
  rm -rf "$DATA_DIR"; rm -f "$LOG_DIR/$LABEL.log"; rmdir "$LOG_DIR" 2>/dev/null || true
  echo "removed $LABEL, its data and log"
else
  echo "removed $LABEL (data kept: $DATA_DIR; PURGE=1 deletes data and log)"
fi
