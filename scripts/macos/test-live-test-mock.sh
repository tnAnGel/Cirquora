#!/usr/bin/env bash
# Proves the rollback logic of live-test.sh against a MOCK pfctl (no privileges, no network change, nothing real is
# touched): rollback at the timeout, rollback when the main script is SIGKILLed (also its whole process group),
# rollback when the watchdog itself is gone (--restore), restoration of the previous pf enabled state, and a complete
# happy-path run with every check.  Usage: scripts/macos/test-live-test-mock.sh
set -u
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LT="$HERE/live-test.sh"
MOCK_DIR="$HERE/testdata/livetest-mock"
T="$(mktemp -d /tmp/livetest-mock.XXXXXX)"
trap 'pkill -f "$T" 2>/dev/null; rm -rf "$T"' EXIT
PASS=0; FAIL=0
ok()  { PASS=$((PASS + 1)); echo "  ok   $*"; }
bad() { FAIL=$((FAIL + 1)); echo "  FAIL $*"; }
chk() { if eval "$2"; then ok "$1"; else bad "$1  [$2]"; fi; }

# env for one scenario: fresh state + base dirs
setup() { # NAME [initial-enabled] [initial-refs]
  S="$T/$1/state"; B="$T/$1/base"; mkdir -p "$S" "$B"
  export MOCK_STATE="$S" LIVETEST_MOCK=1 LIVETEST_MOCK_DIR="$MOCK_DIR" LIVETEST_BASE="$B"
  export MOCK_PF_INITIAL_ENABLED="${2:-0}" MOCK_PF_INITIAL_REFS="${3:-0}"
  unset LIVETEST_NO_MAINWATCH
}
common=(--yes --anchor-bin "$MOCK_DIR/pf_anchor" --cli "$MOCK_DIR/cirquora")
armed() { ls "$MOCK_STATE"/anchor.* >/dev/null 2>&1; }
wait_for() { local n=$2; while [ "$n" -gt 0 ]; do eval "$1" && return 0; sleep 0.5; n=$((n - 1)); done; return 1; }
rundir() { ls -d "$LIVETEST_BASE"/cirquora-live-test-* 2>/dev/null | head -1; }
pfstate() { echo "enabled=$(cat "$MOCK_STATE/enabled") refs=$(cat "$MOCK_STATE/refs") anchor=$(armed && echo loaded || echo empty)"; }
# a process in its own session/process group (like a terminal job), pid printed
# (SIGINT is reset to default: a background job of a non-interactive shell would otherwise ignore it)
spawn_group() { perl -MPOSIX -e 'my $p = fork(); exit 0 if $p; POSIX::setsid(); $SIG{INT} = "DEFAULT"; exec @ARGV' "$@"; }

echo "== 1. happy path: every check, final state equals the snapshot"
setup t1
bash "$LT" "${common[@]}" --timeout 60 >"$T/t1.out" 2>&1; rc=$?
chk "exit code 0"                       "[ $rc = 0 ]"
chk "RESULT: PASS printed"              "grep -q 'RESULT: PASS' $T/t1.out"
chk "direct curl/dns/udp reported BLOCKED" "[ \$(grep -c 'BLOCKED:' $T/t1.out) -ge 10 ]"
chk "Tor exit IsTor=true check passed"  "grep -q '(b) check.torproject.org says IsTor=true' $T/t1.out"
chk "rotate gives a different exit"     "grep -q '(c) exit changed' $T/t1.out"
chk "fail-closed with Tor stopped"      "grep -q '(d) the endpoint is down' $T/t1.out"
chk "pf state equals the snapshot (e)"  "grep -q '(e) pf state equals the snapshot' $T/t1.out"
chk "mock pf back to initial"           "[ \"\$(pfstate)\" = 'enabled=0 refs=0 anchor=empty' ]"
chk "engine restarted after check d"    "[ ! -f $MOCK_STATE/engine-down ]"
chk "calls: -E, anchor load, -F all, -X" "grep -q 'pfctl -E' $S/calls.log && grep -q 'pfctl -a com.apple/dev.cirquora -f -' $S/calls.log && grep -q 'pfctl -a com.apple/dev.cirquora -F all' $S/calls.log && grep -q 'pfctl -X' $S/calls.log"
chk "never touched main ruleset / -f without -a" "! grep -E '^pfctl (-f|-F|-n -f)' $S/calls.log"
chk "snapshot dir holds si/sr/sa/anchors/dns/routes" "[ -f $(rundir)/snap/pfctl-si.txt ] && [ -f $(rundir)/snap/pfctl-sr.txt ] && [ -f $(rundir)/snap/pfctl-sa.txt ] && [ -f $(rundir)/snap/dns-servers.txt ] && [ -f $(rundir)/snap/routes-full.txt ]"

echo "== 2. watchdog fires on TIMEOUT while the main script is still alive (early-fire disabled)"
setup t2
export LIVETEST_NO_MAINWATCH=1
t0=$(date +%s)
bash "$LT" "${common[@]}" --test-watchdog --timeout 10 >"$T/t2.out" 2>&1 &
MAIN=$!
wait_for armed 20 && ok "armed (anchor loaded)" || bad "never armed"
chk "kill switch active while waiting"  "armed && [ \"\$(cat $MOCK_STATE/enabled)\" = 1 ]"
wait "$MAIN"; t1=$(date +%s)
el=$((t1 - t0))
chk "rolled back near the timeout (elapsed ${el}s, 8..16)" "[ $el -ge 8 ] && [ $el -le 16 ]"
chk "state restored by the watchdog"    "[ \"\$(pfstate)\" = 'enabled=0 refs=0 anchor=empty' ]"
chk "watchdog logged TIMEOUT"           "grep -q 'TIMEOUT reached' $(rundir)/rollback.log"
chk "rolled-back marker written"        "[ -f $(rundir)/rolled-back ]"

echo "== 3. main script SIGKILLed (whole process group): the watchdog survives and rolls back at the TIMEOUT"
setup t3
export LIVETEST_NO_MAINWATCH=1
spawn_group bash "$LT" "${common[@]}" --test-watchdog --timeout 12 >"$T/t3.out" 2>&1
wait_for armed 20 && ok "armed" || bad "never armed"
t0=$(date +%s)
MP=$(cat "$(rundir)/main.pid"); PG=$(ps -o pgid= -p "$MP" | tr -d ' ')
kill -9 -- "-$PG" 2>/dev/null
sleep 1
chk "main script is dead"               "! kill -0 $MP 2>/dev/null"
chk "kill switch still loaded right after the kill (that is the failure being simulated)" "armed"
WP=$(cat "$(rundir)/wd.pid")
chk "watchdog alive in another session/group (pid $WP, pgid $(ps -o pgid= -p "$WP" | tr -d ' ') != $PG)" "kill -0 $WP && [ \"\$(ps -o pgid= -p $WP | tr -d ' ')\" != '$PG' ]"
wait_for "[ -f $(rundir)/rolled-back ]" 40 && ok "rolled back" || bad "no rollback"
el=$(( $(date +%s) - t0 ))
chk "at the deadline (elapsed ${el}s, 7..16)" "[ $el -ge 7 ] && [ $el -le 16 ]"
chk "pf state restored"                 "[ \"\$(pfstate)\" = 'enabled=0 refs=0 anchor=empty' ]"
sleep 2; chk "watchdog exited afterwards" "! kill -0 $WP 2>/dev/null"

echo "== 4. main script SIGKILLed: the watchdog also notices and rolls back at once (before the timeout)"
setup t4
spawn_group bash "$LT" "${common[@]}" --test-watchdog --timeout 120 >"$T/t4.out" 2>&1
wait_for armed 20 && ok "armed" || bad "never armed"
MP=$(cat "$(rundir)/main.pid"); PG=$(ps -o pgid= -p "$MP" | tr -d ' ')
t0=$(date +%s); kill -9 -- "-$PG" 2>/dev/null
wait_for "[ -f $(rundir)/rolled-back ]" 30 && ok "rolled back" || bad "no rollback"
el=$(( $(date +%s) - t0 ))
chk "within ~6 s of the kill (elapsed ${el}s, far below the 120 s timeout)" "[ $el -le 8 ]"
chk "pf state restored"                 "[ \"\$(pfstate)\" = 'enabled=0 refs=0 anchor=empty' ]"
chk "log says main script died"         "grep -q 'main script' $(rundir)/rollback.log"

echo "== 5. SIGINT (Ctrl-C) during the run: the script rolls back itself"
setup t5
spawn_group bash "$LT" "${common[@]}" --test-watchdog --timeout 120 >"$T/t5.out" 2>&1
wait_for armed 20 && ok "armed" || bad "never armed"
MAIN=$(cat "$(rundir)/main.pid"); kill -INT "$MAIN"; wait_for "! kill -0 $MAIN 2>/dev/null" 20
chk "pf state restored after SIGINT"    "[ \"\$(pfstate)\" = 'enabled=0 refs=0 anchor=empty' ]"
sleep 3
chk "watchdog stopped by the verified marker" "! kill -0 \$(cat $(rundir)/wd.pid) 2>/dev/null"

echo "== 6. both main script AND watchdog killed: manual --restore"
setup t6
spawn_group bash "$LT" "${common[@]}" --test-watchdog --timeout 300 >"$T/t6.out" 2>&1
wait_for armed 20 && ok "armed" || bad "never armed"
MP=$(cat "$(rundir)/main.pid"); PG=$(ps -o pgid= -p "$MP" | tr -d ' '); WP=$(cat "$(rundir)/wd.pid")
kill -9 "$WP"; kill -9 -- "-$PG" 2>/dev/null; sleep 1
chk "stuck: kill switch loaded, nobody to roll back" "armed"
bash "$LT" --restore >"$T/t6.restore" 2>&1; rc=$?
chk "--restore exit 0"                  "[ $rc = 0 ]"
chk "pf state restored by --restore"    "[ \"\$(pfstate)\" = 'enabled=0 refs=0 anchor=empty' ]"
bash "$LT" --restore >"$T/t6.restore2" 2>&1
chk "second --restore is a harmless no-op" "grep -q 'already rolled back' $T/t6.restore2"

echo "== 7. pf was already ENABLED (another reference) before the test: it must stay enabled"
setup t7 1 1
bash "$LT" "${common[@]}" --timeout 60 >"$T/t7.out" 2>&1
chk "run passed"                        "grep -q 'RESULT: PASS' $T/t7.out"
chk "still enabled, original reference only" "[ \"\$(pfstate)\" = 'enabled=1 refs=1 anchor=empty' ]"
chk "pfctl -d never called"             "! grep -q '^pfctl -d' $S/calls.log"

echo "== 8. lost token: rollback still returns pf to DISABLED via the snapshot"
setup t8
export LIVETEST_NO_MAINWATCH=1
bash "$LT" "${common[@]}" --test-watchdog --timeout 10 >"$T/t8.out" 2>&1 &
MAIN=$!
wait_for armed 20 && ok "armed" || bad "never armed"
rm -f "$(rundir)/pf-token"
wait "$MAIN"
chk "pf disabled again (fallback pfctl -d, snapshot said disabled)" "[ \"\$(cat $MOCK_STATE/enabled)\" = 0 ] && ! armed"

echo
echo "mock rollback tests: $PASS ok, $FAIL FAILED"
[ "$FAIL" = 0 ]
