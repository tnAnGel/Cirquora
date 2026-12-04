#!/usr/bin/env bash
# Cirquora macOS kill-switch LIVE TEST with automatic rollback. Run it yourself, in a terminal, with sudo, while you
# sit next to the machine:
#
#   sudo scripts/macos/live-test.sh --timeout 90          # the test
#   sudo scripts/macos/live-test.sh --test-watchdog       # only prove that the watchdog rolls back (no checks)
#   scripts/macos/live-test.sh --dry-run                  # prints the plan and every pfctl command, changes nothing
#   sudo scripts/macos/live-test.sh --restore             # EMERGENCY: roll back right now
#
# What it changes (and nothing else): the contents of ONE pf anchor (default com.apple/dev.cirquora, loaded with
# `pfctl -a <anchor> -f -`) and the pf enable reference (`pfctl -E` / `-X <token>`). It never edits /etc/pf.conf, never
# reloads the main ruleset, never touches Wi-Fi/Ethernet settings, DNS servers, routes or interfaces. The anchor name
# sits under com.apple/ on purpose: the stock main ruleset already evaluates `anchor "com.apple/*"`, so the test does
# not need to modify the main ruleset (the shipped helper does that with `pfctl -f -`; this test deliberately does not).
# The rules are the project's own: crates/cirquora-netd/src/macos/pfrules.rs via the `pf_anchor` example.
#
# Safety net: BEFORE any change a detached root watchdog (own session, survives this script, the terminal and
# kill -9) is started. It flushes only this anchor, releases the pf enable token, restores the pf enabled/disabled
# state from the snapshot and verifies it, after N seconds at the latest (--timeout, default 90), or at once when
# this script dies. See docs/macos-verification.md.
#
# Bash 3.2 compatible (macOS /bin/bash).
set -u
umask 077

SELF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

MOCK="${LIVETEST_MOCK:-0}"
BASE="${LIVETEST_BASE:-/var/tmp}"
if [ "$MOCK" = 1 ]; then
  MOCKDIR="${LIVETEST_MOCK_DIR:?LIVETEST_MOCK_DIR required in mock mode}"
  PATH="$MOCKDIR:/usr/bin:/bin:/usr/sbin:/sbin"
else
  PATH=/usr/bin:/bin:/usr/sbin:/sbin
fi
export PATH

DEFAULT_ANCHOR="com.apple/dev.cirquora"
ANCHOR="$DEFAULT_ANCHOR"
TIMEOUT=90
MODE=run          # run | dry | restore | watchdog-test | _watchdog
RESTORE_DIR=""
ENGINE_UID=""
SOCKS=""
ANCHOR_BIN="${CIRQUORA_PF_ANCHOR_BIN:-}"
CLI="${CIRQUORA_CLI:-}"
OWNER=""
YES=0
DO_ROTATE=1
DO_TORDOWN=1
WD_RUN=""

usage() { sed -n 2,24p "$SELF"; exit "${1:-0}"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --timeout) TIMEOUT="${2:?--timeout N}"; shift ;;
    --dry-run) MODE=dry ;;
    --restore) MODE=restore; if [ $# -gt 1 ] && [ "${2#-}" = "$2" ]; then RESTORE_DIR="$2"; shift; fi ;;
    --test-watchdog) MODE=watchdog-test ;;
    --engine-uid) ENGINE_UID="${2:?}"; shift ;;
    --socks) SOCKS="${2:?--socks HOST:PORT}"; shift ;;
    --anchor) ANCHOR="${2:?}"; shift ;;
    --anchor-bin) ANCHOR_BIN="${2:?}"; shift ;;
    --cli) CLI="${2:?}"; shift ;;
    --owner) OWNER="${2:?}"; shift ;;
    --no-rotate) DO_ROTATE=0 ;;
    --no-tor-down) DO_TORDOWN=0 ;;
    --yes|-y) YES=1 ;;
    --_watchdog) MODE=_watchdog; WD_RUN="${2:?}"; shift ;;
    -h|--help) usage 0 ;;
    *) echo "unknown argument: $1" >&2; usage 2 ;;
  esac
  shift
done

case "$TIMEOUT" in ''|*[!0-9]*) echo "--timeout must be a number of seconds" >&2; exit 2 ;; esac
if [ "$MODE" = watchdog-test ] && [ "$TIMEOUT" = 90 ]; then TIMEOUT=20; fi
[ "$TIMEOUT" -ge 10 ] 2>/dev/null || { echo "--timeout must be at least 10" >&2; exit 2; }
[ "$TIMEOUT" -le 600 ] || { echo "--timeout must be at most 600" >&2; exit 2; }
case "$ANCHOR" in
  com.apple/?*) ;;
  *) echo "--anchor must be below com.apple/ (so the stock 'anchor \"com.apple/*\"' evaluates it without editing the main ruleset)" >&2; exit 2 ;;
esac
case "$ANCHOR" in *[!A-Za-z0-9._/-]*|*..*|*//*) echo "bad anchor name" >&2; exit 2 ;; esac

# ---------------------------------------------------------------------------------------------------------------------
# small helpers
# ---------------------------------------------------------------------------------------------------------------------
RUN=""
now() { date +%s; }
say() { printf '%s\n' "$*"; if [ -n "$RUN" ] && [ -d "$RUN" ]; then printf '%s %s\n' "$(date '+%H:%M:%S')" "$*" >>"$RUN/main.log" 2>/dev/null; fi; }
die() { echo "ERROR: $*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

# as_user USER CMD...: run as another account (no-op wrapper in mock mode)
as_user() {
  local u="$1"; shift
  if [ "$MOCK" = 1 ] || [ "$(id -u)" != 0 ]; then "$@"; else sudo -n -u "$u" -H "$@"; fi
}
# as_owner CMD...: as the invoking human, with that user's per-user temp dir (the daemon socket lives there)
as_owner() {
  if [ "$MOCK" = 1 ] || [ "$(id -u)" != 0 ]; then "$@"; return; fi
  local tmpd; tmpd="$(sudo -n -u "$OWNER" -H getconf DARWIN_USER_TEMP_DIR 2>/dev/null)"
  sudo -n -u "$OWNER" -H env "TMPDIR=${tmpd:-/tmp/}" "$@"
}

pf_enabled() { # prints 1 or 0
  pfctl -si 2>/dev/null | awk '/^Status:/ { print ($2 == "Enabled") ? 1 : 0; f = 1; exit } END { if (!f) print 0 }'
}

# pf_fingerprint FILE: the parts of the pf state that must be identical before and after
pf_fingerprint() {
  {
    echo "status: $([ "$(pf_enabled)" = 1 ] && echo Enabled || echo Disabled)"
    echo "--- main rules (pfctl -sr)";            pfctl -sr 2>/dev/null
    echo "--- translation rules (pfctl -sn)";     pfctl -sn 2>/dev/null
    echo "--- anchor $ANCHOR (pfctl -a -sr)";     pfctl -a "$ANCHOR" -sr 2>/dev/null
  } >"$1"
}

net_snapshot_files() { # DIR PREFIX : DNS servers + routes (comparison only; this script never changes them)
  local d="$1" p="$2" svc
  networksetup -listallnetworkservices >"$d/${p}networkservices.txt" 2>&1
  : >"$d/${p}dns-servers.txt"
  networksetup -listallnetworkservices 2>/dev/null | sed '1d; s/^\*//' | while IFS= read -r svc; do
    [ -n "$svc" ] || continue
    printf '%s: ' "$svc" >>"$d/${p}dns-servers.txt"
    networksetup -getdnsservers "$svc" 2>&1 | tr '\n' ' ' >>"$d/${p}dns-servers.txt"
    echo >>"$d/${p}dns-servers.txt"
  done
  scutil --dns 2>&1 | grep -E 'nameserver\[|resolver #|domain' >"$d/${p}scutil-dns.txt"
  netstat -rn >"$d/${p}routes-full.txt" 2>&1
  # comparison form: drop the Expire column and dynamic neighbour/ARP clones (flag W), which come and go by themselves
  netstat -rn 2>/dev/null | awk 'NF >= 4 && $3 !~ /W/ { print $1, $2, $3, $4 }' | sort >"$d/${p}routes-cmp.txt"
}

# ---------------------------------------------------------------------------------------------------------------------
# rollback (used by the watchdog, by this script at the end / on signals, and by --restore). Idempotent.
# Needs: RUN, ANCHOR (loaded from $RUN/params in the watchdog).
# ---------------------------------------------------------------------------------------------------------------------
rb_log() { printf '%s %s\n' "$(date '+%F %T')" "$*" >>"$RUN/rollback.log" 2>/dev/null; [ "${RB_VERBOSE:-0}" = 1 ] && printf '  rollback: %s\n' "$*"; return 0; }

do_rollback() { # $1 = reason ; returns 0 when verified clean
  local why="$1" tok want now_en line
  rb_log "rollback start: $why"
  case "$ANCHOR" in com.apple/?*) ;; *) rb_log "REFUSING: bad anchor name '$ANCHOR'"; return 1 ;; esac
  # 1. the anchor (never `pfctl -F all` without -a: that would flush the user's own rules)
  if pfctl -a "$ANCHOR" -F all >>"$RUN/rollback.log" 2>&1; then rb_log "flushed anchor $ANCHOR"; else rb_log "flush of anchor $ANCHOR reported an error (anchor may not exist)"; fi
  # 2. routes / virtual interfaces this test added: none by design; honoured if a future version records any
  if [ -f "$RUN/routes-added" ]; then
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      # shellcheck disable=SC2086
      route -n delete $line >>"$RUN/rollback.log" 2>&1 && rb_log "deleted route: $line"
    done <"$RUN/routes-added"
  fi
  if [ -f "$RUN/utun-added" ]; then
    while IFS= read -r line; do
      case "$line" in utun[0-9]*) ifconfig "$line" destroy >>"$RUN/rollback.log" 2>&1 && rb_log "destroyed $line" ;; esac
    done <"$RUN/utun-added"
  fi
  # 3. release our pf enable reference (atomic rename: only one of the racing rollbacks releases it)
  if [ -f "$RUN/pf-token" ] && mv "$RUN/pf-token" "$RUN/pf-token.released" 2>/dev/null; then
    tok="$(cat "$RUN/pf-token.released")"
    if pfctl -X "$tok" >>"$RUN/rollback.log" 2>&1; then rb_log "released pf enable token $tok"; else rb_log "pfctl -X $tok failed"; fi
  fi
  # 4. make the enabled/disabled state equal to the snapshot (covers a lost token)
  want="$(cat "$RUN/snap/pf-enabled" 2>/dev/null || echo "")"
  now_en="$(pf_enabled)"
  if [ "$want" = 0 ] && [ "$now_en" = 1 ]; then
    rb_log "pf was DISABLED in the snapshot but is still enabled after releasing our reference: pfctl -d"
    pfctl -d >>"$RUN/rollback.log" 2>&1
  elif [ "$want" = 1 ] && [ "$now_en" = 0 ]; then
    rb_log "pf was ENABLED in the snapshot but is disabled now: pfctl -e"
    pfctl -e >>"$RUN/rollback.log" 2>&1
  fi
  # 5. bring back a Tor engine this test stopped (not a network change; best effort)
  if [ -f "$RUN/engine-stopped" ] && [ -f "$RUN/params" ]; then
    # shellcheck disable=SC1091
    . "$RUN/params"
    if [ -n "${CLI:-}" ] && [ -n "${OWNER:-}" ] && mv "$RUN/engine-stopped" "$RUN/engine-restart-attempted" 2>/dev/null; then
      # shellcheck disable=SC2046
      as_owner "$CLI" start $(cat "$RUN/engine-restart-attempted") --no-wait >>"$RUN/rollback.log" 2>&1 \
        && rb_log "restarted endpoints: $(cat "$RUN/engine-restart-attempted")" || rb_log "could not restart endpoints (start them yourself: cirquora start --all)"
    fi
  fi
  verify_clean
}

# verify_clean: writes $RUN/rolled-back only when pf is exactly as in the snapshot. Returns 0/1.
verify_clean() {
  local bad=0 n
  [ -d "$RUN/snap" ] || { rb_log "no snapshot: cannot verify"; return 1; }
  n="$(pfctl -a "$ANCHOR" -sr 2>/dev/null | grep -c .)"
  [ "$n" = 0 ] || { rb_log "VERIFY FAIL: anchor $ANCHOR still holds $n rule(s)"; bad=1; }
  pf_fingerprint "$RUN/after-fingerprint.txt"
  if ! diff -u "$RUN/snap/fingerprint.txt" "$RUN/after-fingerprint.txt" >"$RUN/fingerprint.diff" 2>&1; then
    rb_log "VERIFY FAIL: pf state differs from the snapshot (see $RUN/fingerprint.diff)"; bad=1
  fi
  if [ "$bad" = 0 ]; then date +%s >"$RUN/rolled-back"; rb_log "VERIFIED CLEAN: pf state equals the snapshot"; return 0; fi
  return 1
}

# ---------------------------------------------------------------------------------------------------------------------
# watchdog (hidden mode; runs from a copy of this script inside the run dir, in its own session)
# ---------------------------------------------------------------------------------------------------------------------
watchdog_main() {
  RUN="$WD_RUN"
  if [ "$MOCK" != 1 ]; then
    [ "$(id -u)" = 0 ] || exit 77
    [ "$(stat -f %u "$RUN" 2>/dev/null)" = 0 ] || exit 78   # only root-owned run dirs are trusted
  fi
  [ -f "$RUN/params" ] || exit 79
  # shellcheck disable=SC1091
  . "$RUN/params"
  trap '' HUP INT PIPE
  trap 'rb_log "watchdog got SIGTERM"; RB_VERBOSE=0 do_rollback "watchdog SIGTERM"; exit 0' TERM
  echo $$ >"$RUN/wd.pid"
  rb_log "watchdog $$ started: deadline $(date -r "$DEADLINE" '+%F %T') (in $((DEADLINE - $(now))) s), main pid $MAIN_PID"
  local t early_grace=0
  while :; do
    [ -f "$RUN/rolled-back" ] && { rb_log "watchdog: main script rolled back and verified; exiting"; exit 0; }
    t="$(now)"
    date +%s >"$RUN/wd.alive"
    if [ "$t" -ge "$DEADLINE" ]; then
      rb_log "watchdog: TIMEOUT reached, rolling back"
      RB_VERBOSE=0 do_rollback "timeout ${TIMEOUT}s"
      exit 0
    fi
    if [ "${LIVETEST_NO_MAINWATCH:-0}" != 1 ] && ! kill -0 "$MAIN_PID" 2>/dev/null; then
      # the main script is gone. Give a normal exit 2 s to finish its own rollback, then act.
      early_grace=$((early_grace + 1))
      if [ "$early_grace" -ge 2 ] && [ ! -f "$RUN/rolled-back" ]; then
        rb_log "watchdog: main script (pid $MAIN_PID) is gone without a verified rollback, rolling back now"
        RB_VERBOSE=0 do_rollback "main script died"
        [ -f "$RUN/rolled-back" ] && exit 0
        early_grace=-1000000   # failed: keep trying at the deadline, do not spin
      fi
    fi
    sleep 1
  done
}

if [ "$MODE" = _watchdog ]; then watchdog_main; exit 0; fi

# ---------------------------------------------------------------------------------------------------------------------
# --restore (manual immediate rollback of every unfinished run, plus a plain anchor flush)
# ---------------------------------------------------------------------------------------------------------------------
if [ "$MODE" = restore ]; then
  if [ "$MOCK" != 1 ] && [ "$(id -u)" != 0 ]; then echo "must run as root: sudo $SELF --restore" >&2; exit 77; fi
  rc=0; found=0
  dirs="$RESTORE_DIR"
  [ -n "$dirs" ] || dirs="$(ls -d "$BASE"/cirquora-live-test-* 2>/dev/null)"
  for RUN in $dirs; do
    [ -d "$RUN/snap" ] || continue
    if [ "$MOCK" != 1 ] && [ "$(stat -f %u "$RUN")" != 0 ]; then echo "skipping $RUN (not owned by root)"; continue; fi
    [ -f "$RUN/rolled-back" ] && { echo "$RUN: already rolled back and verified"; continue; }
    found=1
    # shellcheck disable=SC1091
    . "$RUN/params"
    echo "rolling back run $RUN"
    RB_VERBOSE=1
    if do_rollback "manual --restore"; then echo "  OK: pf state equals the snapshot of $RUN"; else echo "  NOT VERIFIED: see $RUN/rollback.log and $RUN/fingerprint.diff"; rc=1; fi
  done
  if [ "$found" = 0 ]; then
    echo "no unfinished run found; flushing anchor $ANCHOR only (nothing else is touched)"
    pfctl -a "$ANCHOR" -F all 2>&1
    echo "If pf was disabled before the test and is still on, and you are sure nothing else needs it: sudo pfctl -d"
  fi
  exit "$rc"
fi

# ---------------------------------------------------------------------------------------------------------------------
# root / sudo checks
# ---------------------------------------------------------------------------------------------------------------------
if [ "$MODE" != dry ]; then
  if [ "$MOCK" != 1 ]; then
    [ "$(uname -s)" = Darwin ] || die "macOS only"
    [ "$(id -u)" = 0 ] || { echo "This script must run under sudo:  sudo $SELF $*" >&2; exit 77; }
    [ -n "${SUDO_USER:-}" ] && [ "${SUDO_USER}" != root ] || die "run it with sudo from your normal user account (SUDO_USER is empty or root), or pass --owner USER"
  fi
fi
[ -n "$OWNER" ] || OWNER="${SUDO_USER:-$(id -un)}"
OWNER_UID="$(id -u "$OWNER" 2>/dev/null)" || die "no such user: $OWNER"
OWNER_HOME="$(eval echo "~$OWNER")"
[ "$MOCK" = 1 ] || have pfctl || die "pfctl not found"

# ---------------------------------------------------------------------------------------------------------------------
# locate helpers
# ---------------------------------------------------------------------------------------------------------------------
find_bin() { # NAME SUBPATH...
  local c d
  for d in "${CARGO_TARGET_DIR:-}" "$REPO/target" "$OWNER_HOME/.cache/cirquora-target" "$OWNER_HOME/.cache/cargo-target"; do
    [ -n "$d" ] || continue
    for c in "$d/release/$1" "$d/debug/$1"; do [ -x "$c" ] && { echo "$c"; return 0; }; done
  done
  return 1
}
if [ -z "$ANCHOR_BIN" ]; then ANCHOR_BIN="$(find_bin examples/pf_anchor || true)"; fi
if [ -z "$CLI" ]; then CLI="$(find_bin cirquora || true)"; fi
if [ -z "$CLI" ] && [ -x /usr/local/bin/cirquora ]; then CLI=/usr/local/bin/cirquora; fi

# ---------------------------------------------------------------------------------------------------------------------
# pre-flight facts (read-only)
# ---------------------------------------------------------------------------------------------------------------------
GW="$(route -n get default 2>/dev/null | awk '/gateway:/ { print $2; exit }')"
GW_IF="$(route -n get default 2>/dev/null | awk '/interface:/ { print $2; exit }')"

# connected IPv4 subnets (so a VM/OrbStack/Parallels bridge or a non-RFC1918 LAN stays reachable)
connected_subnets() {
  netstat -rn -f inet 2>/dev/null | awk 'NR > 4 && $1 != "default" && $3 ~ /C/ && $4 !~ /^lo/ { print $1 }' | while IFS= read -r d; do
    case "$d" in 127*|255.*|*[!0-9./]*) continue ;; esac
    base="${d%%/*}"; pfx=""
    case "$d" in */*) pfx="${d#*/}" ;; esac
    IFS=. read -r a b c e <<EOF
$base
EOF
    n=0; for o in "$a" "$b" "$c" "$e"; do [ -n "$o" ] && n=$((n + 1)); done
    [ "$n" -ge 2 ] || continue
    [ -n "$pfx" ] || pfx=$((n * 8))
    printf '%s.%s.%s.%s/%s\n' "$a" "${b:-0}" "${c:-0}" "${e:-0}" "$pfx"
  done | sort -u
}

LAN_ARGS=""
LAN_LIST=""
add_lan() { LAN_ARGS="$LAN_ARGS --lan $1"; LAN_LIST="$LAN_LIST $1"; }
add_lan 198.19.0.0/16          # OrbStack / vmnet shared networking
add_lan 100.64.0.0/10          # CGNAT / Tailscale
[ -n "$GW" ] && add_lan "$GW/32"
for s in $(connected_subnets); do add_lan "$s"; done

# SOCKS endpoint of a running Cirquora daemon (optional)
EP_ID=""; EP_PROTO="socks5"; SOCKS_HOST=""; SOCKS_PORT=""; ENDPOINT_IDS=""
if [ -n "$CLI" ] && [ "$MODE" != dry ]; then
  eps="$(as_owner "$CLI" --json list 2>/dev/null | perl -MJSON::PP -e 'local $/; my $t=<STDIN>; my $d=eval{decode_json($t)}; exit 0 unless $d; $d=$d->{items} if ref $d eq "HASH" && ref $d->{items}; for my $e (@$d){ my ($c,$s)=($e->{config},$e->{status}); print join("\t",$c->{id}//"",$c->{listen_ip}//"127.0.0.1",$c->{listen_port}//"",$c->{protocol}//"",$s->{state}//""),"\n" }' 2>/dev/null)"
  while IFS="$(printf '\t')" read -r id ip port proto st; do
    case "$st" in ready|healthy|degraded) ;; *) continue ;; esac
    ENDPOINT_IDS="$ENDPOINT_IDS $id"
    if [ -z "$EP_ID" ]; then EP_ID="$id"; SOCKS_HOST="$ip"; SOCKS_PORT="$port"; case "$proto" in *http*) EP_PROTO=http ;; esac; fi
  done <<EOF
$eps
EOF
fi
if [ -n "$SOCKS" ]; then SOCKS_HOST="${SOCKS%:*}"; SOCKS_PORT="${SOCKS##*:}"; fi
[ -n "$SOCKS_HOST" ] && [ "$SOCKS_HOST" = "0.0.0.0" ] && SOCKS_HOST=127.0.0.1

# engine uid: the account that runs the Tor engine = owner of the SOCKS listener, else the invoking user
if [ -z "$ENGINE_UID" ] && [ -n "$SOCKS_PORT" ] && have lsof; then
  ENGINE_UID="$(lsof -nP -iTCP:"$SOCKS_PORT" -sTCP:LISTEN -F u 2>/dev/null | sed -n 's/^u//p' | head -1)"
fi
[ -n "$ENGINE_UID" ] || ENGINE_UID="$OWNER_UID"
case "$ENGINE_UID" in ''|*[!0-9]*) die "bad --engine-uid" ;; esac
[ "$ENGINE_UID" != 0 ] || die "refusing engine uid 0 (the pass rule would exempt root, and the checks run as root)"

render_rules() {
  [ -n "$ANCHOR_BIN" ] && [ -x "$ANCHOR_BIN" ] || return 1
  # shellcheck disable=SC2086
  as_user "$OWNER" "$ANCHOR_BIN" --engine-uid "$ENGINE_UID" $LAN_ARGS
}

# ---------------------------------------------------------------------------------------------------------------------
# --dry-run
# ---------------------------------------------------------------------------------------------------------------------
if [ "$MODE" = dry ]; then
  echo "== DRY RUN: nothing is executed, nothing is changed =="
  echo "anchor:            $ANCHOR   (under com.apple/, evaluated by the stock main ruleset; /etc/pf.conf is never touched)"
  echo "engine uid:        $ENGINE_UID   (pass tcp user $ENGINE_UID; checks run as root and nobody)"
  echo "owner:             $OWNER"
  echo "default gateway:   ${GW:-?} via ${GW_IF:-?}"
  echo "extra LAN permits: ${LAN_LIST:-none}"
  echo "timeout:           ${TIMEOUT}s"
  echo "pf_anchor binary:  ${ANCHOR_BIN:-NOT FOUND (build: cargo build -p cirquora-netd --example pf_anchor)}"
  echo "cirquora CLI:      ${CLI:-not found (Tor checks b-d would be skipped)}"
  echo
  echo "Commands the real run executes, in order (as root, after a typed confirmation):"
  cat <<EOF
  # snapshot (read-only) into $BASE/cirquora-live-test-<timestamp>/snap
  + pfctl -si ; pfctl -sr ; pfctl -sn ; pfctl -sa ; pfctl -sA
  + networksetup -listallnetworkservices ; networksetup -getdnsservers <each service> ; scutil --dns ; netstat -rn
  # watchdog: detached root process (own session), started BEFORE any change; deadline = now + ${TIMEOUT}s
  + perl -MPOSIX -e '<fork; setsid>' bash <run dir>/live-test.sh --_watchdog <run dir>
  # arm
  + pfctl -E                                  # prints a token; stored in <run dir>/pf-token
  + pfctl -a $ANCHOR -n -f -                  # parse-only check of the rules below
  + pfctl -a $ANCHOR -f -                     # the project's rules, loaded atomically into the anchor
  # checks: curl --max-time 5 https://1.1.1.1 ; dig @1.1.1.1 (UDP and TCP) ; UDP/123 ; curl -6 ; ping gateway ;
  #         curl --socks5-hostname ${SOCKS_HOST:-127.0.0.1}:${SOCKS_PORT:-<port>} https://check.torproject.org/api/ip ; cirquora rotate ; cirquora stop ; ...
  # rollback (also what the watchdog runs)
  + pfctl -a $ANCHOR -F all
  + pfctl -X <token>
  + (only if the snapshot says pf was disabled and it is still enabled: pfctl -d)
  + pfctl -si ; pfctl -sr ; pfctl -sn ; pfctl -a $ANCHOR -sr    # must equal the snapshot
EOF
  echo
  echo "Rules that would be loaded (generated by crates/cirquora-netd/src/macos/pfrules.rs):"
  if rules="$(render_rules)"; then
    printf '%s\n' "$rules" | sed 's/^/  | /'
    if printf '%s\n' "$rules" | pfctl -a "$ANCHOR" -n -f - >/dev/null 2>&1; then
      echo "parse-only validation by the real /sbin/pfctl (-n, loads nothing): OK"
    else
      echo "parse-only validation by pfctl: FAILED"; printf '%s\n' "$rules" | pfctl -a "$ANCHOR" -n -f - 2>&1 | sed 's/^/  /'; exit 1
    fi
  else
    echo "  (cannot render: pf_anchor binary not found; build it with: cargo build --release -p cirquora-netd --example pf_anchor)"
  fi
  echo
  echo "Emergency command: sudo $SELF --restore"
  exit 0
fi

# ---------------------------------------------------------------------------------------------------------------------
# real run: pre-flight that must pass BEFORE anything is changed
# ---------------------------------------------------------------------------------------------------------------------
[ -n "$ANCHOR_BIN" ] && [ -x "$ANCHOR_BIN" ] || die "pf_anchor binary not found. Build it first (as your normal user): cargo build --release -p cirquora-netd --example pf_anchor   (or pass --anchor-bin)"
RULES="$(render_rules)" || die "could not render the rules"
[ -n "$RULES" ] || die "empty ruleset"
HASH="$(printf '%s\n' "$RULES" | tail -1 | sed -n 's/.*cirquora:deny:v1:\([0-9a-f]*\)".*/\1/p')"
[ -n "$HASH" ] || die "rendered rules lack the deny label"
printf '%s\n' "$RULES" | pfctl -a "$ANCHOR" -n -f - >/dev/null 2>&1 || die "pfctl rejects the rendered rules (parse-only check)"

# the stock main ruleset must already evaluate our anchor (we never edit the main ruleset)
MAIN_NOW="$(pfctl -sr 2>/dev/null)"
printf '%s\n' "$MAIN_NOW" | grep -Eq '^(@[0-9]+ )?anchor "com\.apple/\*"' || die "the running main pf ruleset has no 'anchor \"com.apple/*\"' line, so the anchor $ANCHOR would never be evaluated and the test would prove nothing. Nothing was changed. (Do not edit /etc/pf.conf for this test.)"
LEFT="$(pfctl -a "$ANCHOR" -sr 2>/dev/null | grep -c .)"
[ "$LEFT" = 0 ] || die "anchor $ANCHOR already holds $LEFT rule(s) (a previous run?). Run: sudo $SELF --restore"
for d in "$BASE"/cirquora-live-test-*; do
  [ -d "$d/snap" ] || continue
  [ -f "$d/rolled-back" ] || die "an earlier run ($d) has no verified rollback. Run: sudo $SELF --restore"
done

STAMP="$(date +%Y%m%d-%H%M%S)"
RUN="$BASE/cirquora-live-test-$STAMP"
mkdir -p "$RUN/snap" "$RUN/p" || die "cannot create $RUN"
chmod 700 "$RUN"

# ---------------------------------------------------------------------------------------------------------------------
# snapshot
# ---------------------------------------------------------------------------------------------------------------------
SNAP="$RUN/snap"
pfctl -si >"$SNAP/pfctl-si.txt" 2>&1
pfctl -sr >"$SNAP/pfctl-sr.txt" 2>&1
pfctl -sn >"$SNAP/pfctl-sn.txt" 2>&1
pfctl -sa >"$SNAP/pfctl-sa.txt" 2>&1
pfctl -sA >"$SNAP/pfctl-anchors.txt" 2>&1
pf_enabled >"$SNAP/pf-enabled"
pf_fingerprint "$SNAP/fingerprint.txt"
net_snapshot_files "$SNAP" ""
ifconfig -a >"$SNAP/ifconfig.txt" 2>&1
printf '%s\n' "$GW" >"$SNAP/gateway.txt"
PF_WAS="$(cat "$SNAP/pf-enabled")"

# ---------------------------------------------------------------------------------------------------------------------
# baseline (before any change): what is reachable directly, and the real IP
# ---------------------------------------------------------------------------------------------------------------------
NTP_IP=""
if [ "$MOCK" = 1 ]; then NTP_IP=192.0.2.123; else NTP_IP="$(perl -MSocket -e 'my $a=inet_aton("time.apple.com") or exit 1; print inet_ntoa($a)' 2>/dev/null || true)"; fi

udp_probe() { # IP : reachable when a NTP reply arrives
  if [ "$MOCK" = 1 ]; then "$MOCKDIR/udp-probe" "$1"; return; fi
  perl -MIO::Socket::INET -MIO::Select -e '
    my $s = IO::Socket::INET->new(PeerAddr => $ARGV[0], PeerPort => 123, Proto => "udp") or exit 1;
    $s->send("\x1b" . ("\0" x 47)) or exit 1;
    my $sel = IO::Select->new($s); exit 1 unless $sel->can_read(2);
    my $b; exit(($s->recv($b, 128) && length($b)) ? 0 : 1);' "$1"
}

PROBES="https4_root https4_nobody dns_udp_root dns_tcp_root udp_ntp_root https6_root"
probe_desc() {
  case "$1" in
    https4_root)   echo "direct HTTPS to 1.1.1.1 (curl --max-time 5, as root)" ;;
    https4_nobody) echo "direct HTTPS to 1.1.1.1 as an unprivileged account (nobody)" ;;
    dns_udp_root)  echo "DNS over UDP to 1.1.1.1:53" ;;
    dns_tcp_root)  echo "DNS over TCP to 1.1.1.1:53" ;;
    udp_ntp_root)  echo "UDP/123 (NTP) to ${NTP_IP:-time.apple.com}" ;;
    https6_root)   echo "direct IPv6 HTTPS to 2606:4700:4700::1111" ;;
  esac
}
probe() { # NAME -> 0 when the destination was reached
  case "$1" in
    https4_root)   curl -sS -o /dev/null --max-time 5 https://1.1.1.1/ ;;
    https4_nobody) as_user nobody curl -sS -o /dev/null --max-time 5 https://1.1.1.1/ ;;
    dns_udp_root)  [ -n "$(dig +time=2 +tries=1 +short @1.1.1.1 example.com A 2>/dev/null)" ] ;;
    dns_tcp_root)  [ -n "$(dig +tcp +time=2 +tries=1 +short @1.1.1.1 example.com A 2>/dev/null)" ] ;;
    udp_ntp_root)  [ -n "$NTP_IP" ] && udp_probe "$NTP_IP" ;;
    https6_root)   curl -6 -sS -o /dev/null --max-time 5 'https://[2606:4700:4700::1111]/' ;;
  esac
}
run_probes() { # PREFIX : all probes in parallel; rc files $RUN/p/PREFIX.name
  local n
  for n in $PROBES; do ( probe "$n" >/dev/null 2>&1; echo $? >"$RUN/p/$1.$n" ) & done
  ( ping -c 2 -t 4 "${GW:-127.0.0.1}" >/dev/null 2>&1; echo $? >"$RUN/p/$1.gateway" ) &
  ( ping -c 1 -t 2 127.0.0.1 >/dev/null 2>&1; echo $? >"$RUN/p/$1.loopback" ) &
  wait
}

tor_ip() { # prints the IP the Tor check page sees through the local Cirquora endpoint ("" on failure); raw answer in $RUN/tor.json
  local out
  if [ "$EP_PROTO" = http ]; then
    out="$(as_owner curl -sS --max-time 15 --proxy "http://$SOCKS_HOST:$SOCKS_PORT" https://check.torproject.org/api/ip 2>/dev/null)"
  else
    out="$(as_owner curl -sS --max-time 15 --socks5-hostname "$SOCKS_HOST:$SOCKS_PORT" https://check.torproject.org/api/ip 2>/dev/null)"
  fi
  printf '%s' "$out" >"$RUN/tor.json"
  printf '%s' "$out" | sed -n 's/.*"IP":"\([^"]*\)".*/\1/p'
}

echo "Measuring the baseline before any change (about 6 s) ..."
run_probes base
REAL_IP="$(curl -sS --max-time 8 https://check.torproject.org/api/ip 2>/dev/null | sed -n 's/.*"IP":"\([^"]*\)".*/\1/p')"
echo "$REAL_IP" >"$RUN/real-ip"

# ---------------------------------------------------------------------------------------------------------------------
# params for the watchdog + the confirmation
# ---------------------------------------------------------------------------------------------------------------------
DEADLINE=$(( $(now) + TIMEOUT + 8 ))   # +8: the confirmation-free arm phase is a few seconds; the clock starts here
{
  printf 'ANCHOR=%q\n' "$ANCHOR"
  printf 'TIMEOUT=%q\n' "$TIMEOUT"
  printf 'DEADLINE=%q\n' "$DEADLINE"
  printf 'MAIN_PID=%q\n' "$$"
  printf 'OWNER=%q\n' "$OWNER"
  printf 'CLI=%q\n' "$CLI"
} >"$RUN/params"
if [ "$PF_WAS" = 1 ]; then PF_FALLBACK="pf was ENABLED before the test. Do NOT run 'pfctl -d'."; else PF_FALLBACK="pf was DISABLED before the test; if it is still on afterwards: sudo /sbin/pfctl -d"; fi

banner() {
  cat <<EOF

################################################################################
#  CIRQUORA macOS KILL-SWITCH LIVE TEST          run dir: $RUN
#
#  EMERGENCY ROLLBACK (second terminal, or after this one hangs):
#       sudo $SELF --restore
#  If this file is gone:
#       sudo /sbin/pfctl -a $ANCHOR -F all
#       ($PF_FALLBACK)
#
#  Automatic rollback by a detached watchdog in at most ${TIMEOUT} s (it also fires at once if this
#  script is killed). Only anchor $ANCHOR is touched. Wi-Fi, DNS servers, routes,
#  /etc/pf.conf and your other pf rules are NOT changed.
#  While armed, apps of other accounts lose direct internet access and ALL accounts lose
#  UDP and DNS (apps of uid $ENGINE_UID keep TCP: that is the Tor engine's identity in this test).
################################################################################
EOF
}
banner
echo "engine uid $ENGINE_UID | gateway ${GW:-none} | extra LAN permits:${LAN_LIST} | real IP: ${REAL_IP:-unknown}"
if [ -n "$SOCKS_HOST" ]; then echo "Tor endpoint: $SOCKS_HOST:$SOCKS_PORT ($EP_PROTO)"; else echo "Tor endpoint: none (no daemon: checks b, c, d will be skipped)"; fi
if [ "$YES" != 1 ]; then
  printf 'Type "yes" to arm the kill switch for up to %s s: ' "$TIMEOUT"
  read -r ans
  [ "$ans" = yes ] || { echo "aborted, nothing was changed"; rm -rf "$RUN"; exit 1; }
fi
# the clock starts at the confirmation, not before it
DEADLINE=$(( $(now) + TIMEOUT ))
sed -i '' "s/^DEADLINE=.*/DEADLINE=$DEADLINE/" "$RUN/params"
echo "$$" >"$RUN/main.pid"

# ---------------------------------------------------------------------------------------------------------------------
# start the watchdog (before ANY change) and prove it is alive
# ---------------------------------------------------------------------------------------------------------------------
cp "$SELF" "$RUN/live-test.sh" && chmod 700 "$RUN/live-test.sh" || die "cannot copy the script"
have perl || die "perl is required to detach the watchdog (setsid)"
perl -MPOSIX -e '
  my $out = shift @ARGV;
  my $pid = fork(); die "fork: $!" unless defined $pid; exit 0 if $pid;
  POSIX::setsid() or die "setsid: $!";
  my $pid2 = fork(); die "fork: $!" unless defined $pid2; exit 0 if $pid2;
  open(STDIN, "<", "/dev/null"); open(STDOUT, ">>", $out); open(STDERR, ">&STDOUT");
  exec @ARGV or die "exec: $!";' "$RUN/watchdog.out" bash "$RUN/live-test.sh" --_watchdog "$RUN"
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -f "$RUN/wd.alive" ] && break; sleep 1; done
[ -f "$RUN/wd.alive" ] || { echo "ERROR: the watchdog did not start; nothing was changed. See $RUN/watchdog.out" >&2; exit 1; }
WD_PID="$(cat "$RUN/wd.pid" 2>/dev/null)"
kill -0 "$WD_PID" 2>/dev/null || { echo "ERROR: watchdog pid $WD_PID is not alive; nothing was changed" >&2; exit 1; }
say "watchdog running: pid $WD_PID, own session, rolls back at $(date -r "$DEADLINE" '+%H:%M:%S')"

# ---------------------------------------------------------------------------------------------------------------------
# results bookkeeping + cleanup trap
# ---------------------------------------------------------------------------------------------------------------------
PASSN=0; FAILN=0; WARNN=0; SKIPN=0
res() { # STATUS NAME [DETAIL]
  case "$1" in PASS) PASSN=$((PASSN + 1)) ;; FAIL) FAILN=$((FAILN + 1)) ;; WARN) WARNN=$((WARNN + 1)) ;; SKIP) SKIPN=$((SKIPN + 1)) ;; esac
  say "  [$1] $2${3:+ -- $3}"
}
remaining() { echo $(( DEADLINE - $(now) )); }
rolled_back_already() { [ -f "$RUN/rolled-back" ]; }

ARMED=0
on_exit() {
  local rc=$?
  trap - EXIT INT TERM HUP
  if [ "$ARMED" = 1 ] && ! rolled_back_already; then
    echo; echo "!! interrupted while armed: rolling back now"
    RB_VERBOSE=1 do_rollback "main script exiting (rc=$rc)" || echo "!! rollback NOT verified; the watchdog keeps trying; or run: sudo $SELF --restore"
  fi
  exit "$rc"
}
trap on_exit EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

# ---------------------------------------------------------------------------------------------------------------------
# ARM
# ---------------------------------------------------------------------------------------------------------------------
echo
say "== arming =="
ARMED=1
TOKOUT="$(pfctl -E 2>&1)"
TOK="$(printf '%s\n' "$TOKOUT" | awk -F: 'tolower($1) ~ /token/ { gsub(/[^0-9]/, "", $2); print $2; exit }')"
if [ -n "$TOK" ]; then echo "$TOK" >"$RUN/pf-token"; say "pf enable token $TOK (stored; released at rollback)"; else say "pfctl -E printed no token (rollback falls back to the snapshot state): $TOKOUT"; fi
if ! printf '%s\n' "$RULES" | pfctl -a "$ANCHOR" -f - >>"$RUN/main.log" 2>&1; then
  echo "ERROR: loading the anchor failed; rolling back"; exit 1
fi
INST="$(pfctl -a "$ANCHOR" -sr 2>/dev/null)"
if printf '%s\n' "$INST" | grep -q "cirquora:deny:v1:$HASH"; then res PASS "kill-switch ruleset is installed in $ANCHOR (deny hash $HASH matches the rendered rules)"; else res FAIL "installed rules do not match the rendered rules"; fi
[ "$(pf_enabled)" = 1 ] && res PASS "pf is enabled" || res FAIL "pf is not enabled after pfctl -E"
printf '%s\n' "$RULES" >"$RUN/rules.pf"

# ---------------------------------------------------------------------------------------------------------------------
# CHECKS
# ---------------------------------------------------------------------------------------------------------------------
eval_blocked() { # PREFIX-LABEL ; compares arm.* with base.*
  local n b a
  if rolled_back_already; then res WARN "block checks [$2]" "the watchdog had already rolled back (timeout): result not valid; rerun with a larger --timeout"; return; fi
  for n in $PROBES; do
    b="$(cat "$RUN/p/base.$n" 2>/dev/null || echo 9)"; a="$(cat "$RUN/p/$1.$n" 2>/dev/null || echo 9)"
    if [ "$b" != 0 ]; then
      res WARN "$(probe_desc "$n") [$2]" "inconclusive: it did not work before arming either, so a block cannot be proven"
    elif [ "$a" != 0 ]; then
      res PASS "BLOCKED: $(probe_desc "$n") [$2]"
    else
      res FAIL "LEAK: $(probe_desc "$n") was REACHABLE while armed [$2]"
    fi
  done
}
eval_reachable() { # PREFIX
  local n b a
  if rolled_back_already; then res WARN "LAN/loopback checks" "the watchdog had already rolled back (timeout): result not valid"; return; fi
  for n in gateway loopback; do
    b="$(cat "$RUN/p/base.$n" 2>/dev/null || echo 9)"; a="$(cat "$RUN/p/$1.$n" 2>/dev/null || echo 9)"
    if [ "$b" != 0 ]; then res WARN "$n reachability" "did not answer before arming (ICMP filtered?): not provable"
    elif [ "$a" = 0 ]; then res PASS "STILL REACHABLE: $n ${GW:+($GW)}"
    else res FAIL "$n became UNREACHABLE (the test would cut your LAN/loopback)"; fi
  done
}

if [ "$MODE" = watchdog-test ]; then
  say "== watchdog-only test: no checks; waiting for the watchdog to roll back (deadline in $(remaining) s) =="
  while ! rolled_back_already && [ "$(remaining)" -gt -30 ]; do sleep 1; done
  if rolled_back_already; then
    ARMED=0
    res PASS "the watchdog rolled back by itself (log: $RUN/rollback.log)"
  else
    res FAIL "the watchdog did not roll back within 30 s of the deadline"
  fi
else
  say "== (a) direct internet egress must be blocked =="
  run_probes arm
  eval_blocked arm "armed"
  eval_reachable arm
  # which rules counted packets (proof that the anchor is what blocked)
  pfctl -a "$ANCHOR" -sr -vv 2>/dev/null | awk '/^@/ { r = $0; next } /Evaluations:/ && r != "" { if ($0 !~ /Packets: 0 /) { sub(/^@[0-9]+ /, "", r); print "      rule hit: " substr(r, 1, 110) "  " $0 } r = "" }' | tee -a "$RUN/main.log" | head -8

  if [ "$ENGINE_UID" = "$OWNER_UID" ]; then
    say "  [INFO] engine uid == your uid: your own apps' TCP is exempt by design in this dev setup; the direct probes above ran as root/nobody"
  fi

  if [ -z "$SOCKS_PORT" ]; then
    res SKIP "(b) Tor through the local endpoint" "no running Cirquora daemon/endpoint found (start it, or pass --socks HOST:PORT and --engine-uid UID)"
    res SKIP "(c) new IP rotation" "no daemon"
    res SKIP "(d) Tor down (fail-closed)" "no daemon"
  else
    say "== (b) traffic through Cirquora ($SOCKS_HOST:$SOCKS_PORT) must still work, with a Tor exit IP =="
    if [ "$(remaining)" -lt 20 ]; then res SKIP "(b)" "only $(remaining) s left; rerun with a larger --timeout"; else
      IP1="$(tor_ip)"
      TOR_IS_TOR="$(sed -n 's/.*"IsTor":\([a-z]*\).*/\1/p' "$RUN/tor.json" 2>/dev/null)"
      if [ -z "$IP1" ]; then res FAIL "(b) no answer through $SOCKS_HOST:$SOCKS_PORT while armed (Tor engine egress blocked, or Tor not ready)"
      else
        [ "$TOR_IS_TOR" = true ] && res PASS "(b) check.torproject.org says IsTor=true through the endpoint, exit IP $IP1" || res FAIL "(b) exit IP $IP1 is NOT a Tor exit (IsTor=${TOR_IS_TOR:-?})"
        if [ -n "$REAL_IP" ]; then [ "$IP1" != "$REAL_IP" ] && res PASS "(b) exit IP differs from your real IP ($REAL_IP)" || res FAIL "(b) exit IP equals your real IP"; else res WARN "(b) real IP unknown" "could not measure it before arming"; fi
      fi

      say "== (c) new identity must give a different exit =="
      if [ "$DO_ROTATE" != 1 ]; then res SKIP "(c)" "--no-rotate"
      elif [ -z "$CLI" ] || [ -z "$EP_ID" ]; then res SKIP "(c)" "needs the cirquora CLI and a daemon-managed endpoint"
      elif [ "$(remaining)" -lt 45 ]; then res SKIP "(c)" "only $(remaining) s left; rerun with a larger --timeout"
      else
        as_owner "$CLI" --timeout 25 rotate "$EP_ID" >>"$RUN/main.log" 2>&1; say "      cirquora rotate $EP_ID -> rc $?"
        IP2="$(tor_ip)"
        if [ -z "$IP2" ]; then res FAIL "(c) no answer after rotate"
        elif [ "$IP2" != "$IP1" ]; then res PASS "(c) exit changed: $IP1 -> $IP2"
        else res FAIL "(c) exit did not change ($IP2); Tor decides exits, rerun once to be sure"; fi
      fi

      say "== (d) Tor down: still no direct egress (fail-closed) =="
      if [ "$DO_TORDOWN" != 1 ]; then res SKIP "(d)" "--no-tor-down"
      elif [ -z "$CLI" ] || [ -z "$ENDPOINT_IDS" ]; then res SKIP "(d)" "needs the cirquora CLI and running endpoints"
      elif [ "$(remaining)" -lt 25 ]; then res SKIP "(d)" "only $(remaining) s left; rerun with a larger --timeout"
      else
        echo "$ENDPOINT_IDS" >"$RUN/engine-stopped"     # the rollback/watchdog restarts them if we do not
        as_owner "$CLI" --timeout 15 stop $ENDPOINT_IDS --force >>"$RUN/main.log" 2>&1; say "      cirquora stop$ENDPOINT_IDS -> rc $?"
        IP3="$(tor_ip)"
        [ -z "$IP3" ] && res PASS "(d) the endpoint is down: no traffic through it" || res WARN "(d) endpoint still answered ($IP3)" "stop may have been refused; fail-closed probes below still apply"
        run_probes down
        eval_blocked down "Tor stopped"
        eval_reachable down
      fi
    fi
  fi
fi

# ---------------------------------------------------------------------------------------------------------------------
# ROLLBACK + (e)
# ---------------------------------------------------------------------------------------------------------------------
echo
say "== (e) rollback: connectivity returns and pf equals the snapshot =="
if ! rolled_back_already; then
  RB_VERBOSE=1
  do_rollback "end of test" >/dev/null 2>&1
  RB_VERBOSE=0
fi
ARMED=0
if rolled_back_already; then res PASS "(e) pf state equals the snapshot (status, main rules, translation rules, anchor empty): $RUN/rollback.log"; else res FAIL "(e) pf state differs from the snapshot: see $RUN/fingerprint.diff (run: sudo $SELF --restore)"; fi
run_probes after
for n in $PROBES; do
  b="$(cat "$RUN/p/base.$n" 2>/dev/null || echo 9)"; a="$(cat "$RUN/p/after.$n" 2>/dev/null || echo 9)"
  if [ "$b" = 0 ] && [ "$a" = 0 ]; then res PASS "(e) reachable again: $(probe_desc "$n")"
  elif [ "$b" = 0 ]; then res FAIL "(e) NOT reachable after rollback: $(probe_desc "$n")"
  else res SKIP "(e) $(probe_desc "$n")" "was not reachable before either"; fi
done
IPA="$(curl -sS --max-time 8 https://check.torproject.org/api/ip 2>/dev/null | sed -n 's/.*"IP":"\([^"]*\)".*/\1/p')"
[ -n "$IPA" ] && [ "$IPA" = "$REAL_IP" ] && res PASS "(e) direct IP is your real IP again ($IPA)" || res WARN "(e) direct IP after rollback: '${IPA:-none}' (before: '${REAL_IP:-none}')"
net_snapshot_files "$RUN" "after-"
cmp -s "$SNAP/networkservices.txt" "$RUN/after-networkservices.txt" && cmp -s "$SNAP/dns-servers.txt" "$RUN/after-dns-servers.txt" \
  && res PASS "(e) network services and DNS servers unchanged (never touched)" || res FAIL "(e) network services/DNS servers differ from the snapshot"
if cmp -s "$SNAP/routes-cmp.txt" "$RUN/after-routes-cmp.txt"; then res PASS "(e) routing table unchanged (never touched)"; else res WARN "(e) routing table differs" "$(diff "$SNAP/routes-cmp.txt" "$RUN/after-routes-cmp.txt" | head -4 | tr '\n' ';')"; fi
[ "$(pf_enabled)" = "$PF_WAS" ] && res PASS "(e) pf enabled state equals the snapshot ($([ "$PF_WAS" = 1 ] && echo enabled || echo disabled))" || res FAIL "(e) pf enabled state differs from the snapshot"
# bring a Tor engine back that check (d) stopped (the rollback already tried; this is a no-op then)
if [ -f "$RUN/engine-stopped" ] && [ -n "$CLI" ]; then
  mv "$RUN/engine-stopped" "$RUN/engine-restart-attempted"
  # shellcheck disable=SC2046
  as_owner "$CLI" --timeout 60 start $(cat "$RUN/engine-restart-attempted") >>"$RUN/main.log" 2>&1 && say "  restarted endpoints:$(cat "$RUN/engine-restart-attempted")" || say "  could not restart endpoints; run: cirquora start --all"
fi

echo
echo "================ SUMMARY: $PASSN pass, $FAILN FAIL, $WARNN warn, $SKIPN skipped ================"
echo "snapshot and logs: $RUN"
[ "$FAILN" = 0 ] && echo "RESULT: PASS" || echo "RESULT: FAIL (see the [FAIL] lines above; the network was rolled back either way)"
trap - EXIT
[ "$FAILN" = 0 ]
exit $?
