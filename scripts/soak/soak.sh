#!/usr/bin/env bash
# One-command capacity ramp + soak on the REAL Tor network (Arti engine). NOT run in CI.
#   scripts/soak/soak.sh                      # ramp 10,25,50(,100) then a 60 min soak with 50 endpoints
#   scripts/soak/soak.sh --hours 24           # the long soak (machine must stay awake)
#   scripts/soak/soak.sh --skip-capacity --minutes 5 --soak-endpoints 5   # quick smoke
# All options: python3 scripts/soak/soak.py --help. Results: scripts/soak/results/<timestamp>/ (CSV + summary).
# Env: CARGO_TARGET_DIR, LIVE_PROFILE (release|debug), NO_BUILD=1 to skip cargo build.
# Tip: on macOS wrap with `caffeinate -i` for long runs.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE="${LIVE_PROFILE:-release}"
command -v python3 >/dev/null && command -v lsof >/dev/null || { echo "python3 and lsof required" >&2; exit 2; }
# a few hundred sockets (100 endpoints + clients): raise the soft fd limit as far as allowed
ulimit -n "$(ulimit -Hn | sed 's/unlimited/65536/')" 2>/dev/null || ulimit -n 10240 2>/dev/null || true
if [ -z "${NO_BUILD:-}" ]; then
  FLAGS=(); [ "$PROFILE" = release ] && FLAGS+=(--release)
  (cd "$ROOT" && cargo build ${FLAGS[@]+"${FLAGS[@]}"} -p cirquora-daemon -p cirquora-cli) >&2
fi
exec python3 "$ROOT/scripts/soak/soak.py" "$@"
