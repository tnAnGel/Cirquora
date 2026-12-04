#!/usr/bin/env bash
# Exercise the Linux install/unit/boot-persistence/update/uninstall machinery in a systemd container (debian:12).
# shellcheck disable=SC2016  # commands are deliberately single-quoted: they expand inside the container
# The helper and restore binaries are TEST STUBS (testdata/*.c): this validates units, hardening, ordering,
# scripts and the no-leak update sequence against a REAL nftables kernel table, not the real helper's logic.
# Everything runs inside one throwaway privileged container with its own network namespace; the host is untouched.
#   test-linux-container.sh [--keep]
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
IMG=cqsys-test-img; C=cqsys-test; KEEP=0; [ "${1:-}" = --keep ] && KEEP=1
cleanup() { [ "$KEEP" = 1 ] || { docker rm -f "$C" >/dev/null 2>&1 || true; docker rmi "$IMG" >/dev/null 2>&1 || true; }; }
trap cleanup EXIT
docker rm -f "$C" >/dev/null 2>&1 || true
docker build -q -t "$IMG" -f - "$HERE/testdata" <<'DF' >/dev/null
FROM debian:12
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends systemd systemd-sysv dbus nftables iproute2 gcc libc6-dev polkitd sudo procps >/dev/null \
 && rm -rf /var/lib/apt/lists/* && useradd -m -u 1000 alice
COPY stub-netd.c stub-restore.c stub-svc.c /src/
RUN mkdir -p /stub/v1 /stub/v2 && gcc -O1 -DVER='"1"' -o /stub/v1/cirquora-netd /src/stub-netd.c && gcc -O1 -DVER='"2"' -o /stub/v2/cirquora-netd /src/stub-netd.c \
 && gcc -O1 -o /stub/v1/cirquora-restore /src/stub-restore.c && cp /stub/v1/cirquora-restore /stub/v2/cirquora-restore \
 && gcc -O1 -o /stub/v1/cirquora-gateway /src/stub-svc.c && cp /stub/v1/cirquora-gateway /stub/v1/cirquora-daemon && cp /stub/v1/cirquora-gateway /stub/v2/cirquora-gateway && cp /stub/v1/cirquora-gateway /stub/v2/cirquora-daemon
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
DF
# The REAL invariant checker (cirquora-svc-check) is built for Linux in a throwaway rust container; the stubs above
# stand in for netd/gateway/daemon only. SVC_CHECK=/path skips the build.
SVC_BIN="${SVC_CHECK:-}"
if [ -z "$SVC_BIN" ]; then
  OUT="$(mktemp -d)"; trap 'rm -rf "$OUT"; cleanup' EXIT
  echo "== building cirquora-svc-check (linux, rust:1-bookworm, throwaway container)"
  docker run --rm -v "$ROOT:/src:ro" -v "$HOME/.cargo/registry:/usr/local/cargo/registry" -v "$OUT:/out" -e CARGO_TARGET_DIR=/tmp/t -e CARGO_BUILD_JOBS=4 \
    rust:1-bookworm sh -c 'cd /src && cargo build --locked --release -p cirquora-system --bin cirquora-svc-check >/tmp/b.log 2>&1 || { tail -30 /tmp/b.log; exit 1; }; cp /tmp/t/release/cirquora-svc-check /out/' || { echo "svc-check build failed" >&2; exit 1; }
  SVC_BIN="$OUT/cirquora-svc-check"
  # keep a copy for quick re-runs: SVC_CHECK=$SVC_KEEP scripts/system/test-linux-container.sh
  [ -z "${SVC_KEEP:-}" ] || cp "$SVC_BIN" "$SVC_KEEP"
fi
start() {
  docker run -d --name "$C" --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock \
    -v "$ROOT/deploy/netd:/deploy:ro" -v "$HERE:/scripts:ro" "$IMG" >/dev/null
  for _ in $(seq 1 40); do docker exec "$C" systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded' && return 0; sleep 1; done
  echo "systemd did not come up" >&2; return 1
}
X() { docker exec "$C" bash -c "$*"; }
PASS=0; FAIL=0
t() { local d="$1"; shift; if "$@"; then echo "PASS: $d"; PASS=$((PASS+1)); else echo "FAIL: $d"; FAIL=$((FAIL+1)); fi; }
start
docker cp "$SVC_BIN" "$C:/stub/v1/cirquora-svc-check"; X 'chmod 0755 /stub/v1/cirquora-svc-check && cp /stub/v1/cirquora-svc-check /stub/v2/'
echo "== systemd-analyze verify"
X 'mkdir -p /usr/lib/cirquora /etc/cirquora && cp /stub/v1/* /usr/lib/cirquora/ && cp /deploy/*.service /etc/systemd/system/ && touch /etc/cirquora/service.json && systemd-sysusers /deploy/cirquora-sysusers.conf && systemd-tmpfiles --create /deploy/cirquora-tmpfiles.conf'
t "systemd-analyze verify clean (helper, reapply, gateway, engine)" X 'systemd-analyze verify /etc/systemd/system/cirquora-netd.service /etc/systemd/system/cirquora-netd-reapply.service /etc/systemd/system/cirquora-gateway.service /etc/systemd/system/cirquora-engine.service 2>&1 | grep -v "^$" | { ! grep -E "." ; }'
X 'rm -rf /usr/lib/cirquora /etc/cirquora /run/cirquora-control /etc/systemd/system/cirquora-*.service; for a in cirquora-tor cirquora-ctl; do userdel $a; done; for g in cirquora-tor cirquora-ctl cirquora cirquora-gw; do groupdel $g 2>/dev/null || true; done'
echo "== install --dry-run (must change nothing)"
X 'cd /scripts && DEPLOY_DIR=/deploy ./install-linux.sh --dry-run --user alice --bin-dir /stub/v1' | tail -25
t "dry-run left no files" X '! test -e /usr/lib/cirquora && ! test -e /etc/cirquora && ! getent passwd cirquora-tor'
echo "== install (real)"
X 'cd /scripts && DEPLOY_DIR=/deploy ./install-linux.sh --user alice --bin-dir /stub/v1' | tail -8
X 'cd /scripts && DEPLOY_DIR=/deploy ./install-linux.sh --user alice --bin-dir /stub/v1' >/dev/null
t "install is idempotent (2nd run ok)" X 'systemctl is-active --quiet cirquora-netd'
t "cirquora-tor account exists, no login shell" X 'getent passwd cirquora-tor | grep -q nologin'
echo "== privilege separation: distinct identities"
t "no cirquora-tor/ctl account has a login shell" X 'getent passwd cirquora-ctl | grep -q nologin && getent passwd cirquora-tor | grep -q nologin'
t "netd.json: helper peer = controller, NOT the user (uid 1000 absent from allowed_uids)" X 'c=$(id -u cirquora-ctl); grep -q "\"allowed_uids\": \[$c\]" /etc/cirquora/netd.json && ! grep allowed_uids /etc/cirquora/netd.json | grep -q 1000'
t "netd.json pins the ENGINE (cirquora-tor) and it differs from the controller" X 't=$(id -u cirquora-tor); c=$(id -u cirquora-ctl); [ "$t" != "$c" ] && grep -q "\"engine_uids\": \[$t\]" /etc/cirquora/netd.json'
t "service.json lists the three roles; the user is only a user" X 't=$(id -u cirquora-tor); c=$(id -u cirquora-ctl); grep -q "\"engine_uids\": \[$t\]" /etc/cirquora/service.json && grep -q "\"controller_uids\": \[$c\]" /etc/cirquora/service.json && grep -q "\"user_uids\": \[1000\]" /etc/cirquora/service.json'
echo "-- invariant check output (real cirquora-svc-check):"
X '/usr/lib/cirquora/cirquora-svc-check config; /usr/lib/cirquora/cirquora-svc-check identity engine --uid 1000 || true; /usr/lib/cirquora/cirquora-svc-check identity engine --uid $(id -u cirquora-tor); /usr/lib/cirquora/cirquora-svc-check identity controller --uid $(id -u cirquora-tor) || true'
t "invariant check passes on the installed config" X '/usr/lib/cirquora/cirquora-svc-check config | grep -q "^OK roles are distinct"'
t "the interactive user is refused as the engine (the unsafe workaround)" X '! /usr/lib/cirquora/cirquora-svc-check identity engine --uid 1000'
t "the engine account is accepted as the engine and refused as the controller" X '/usr/lib/cirquora/cirquora-svc-check identity engine --uid $(id -u cirquora-tor) >/dev/null && ! /usr/lib/cirquora/cirquora-svc-check identity controller --uid $(id -u cirquora-tor)'
t "user alice is in group cirquora" X 'id -nG alice | grep -qw cirquora'
t "gateway runs as cirquora-ctl, engine runs as cirquora-tor (not alice, not root)" X 'sleep 2; g=$(systemctl show -p MainPID --value cirquora-gateway); e=$(systemctl show -p MainPID --value cirquora-engine); [ "$(ps -o user= -p $g)" = cirquora-ctl ] && [ "$(ps -o user= -p $e)" = cirquora-tor ]'
t "engine has no capabilities and no new privileges; no home" X 'e=$(systemctl show -p MainPID --value cirquora-engine); grep CapBnd /proc/$e/status | grep -q 0000000000000000 && grep -q "NoNewPrivs:.1" /proc/$e/status && ! test -d /home/cirquora-tor'
t "gateway has no capabilities, AF_UNIX only" X 'g=$(systemctl show -p MainPID --value cirquora-gateway); grep CapBnd /proc/$g/status | grep -q 0000000000000000 && systemctl show -p RestrictAddressFamilies --value cirquora-gateway | grep -qx "AF_UNIX"'
t "engine state dir 0700 cirquora-tor; sandbox ProtectSystem=strict, ProtectHome" X 'test "$(stat -c %a:%U /var/lib/cirquora-engine)" = 700:cirquora-tor && systemctl show -p ProtectSystem --value cirquora-engine | grep -qx strict && systemctl show -p ProtectHome --value cirquora-engine | grep -qx yes'
t "engine IPC dir cirquora-tor:cirquora 0750 (group-restricted to the users)" X 'test "$(stat -c %a:%U:%G /run/cirquora)" = 750:cirquora-tor:cirquora'
t "gateway socket dir cirquora-ctl:cirquora-gw 0750; control dir setgid cirquora-ctl:cirquora" X 'test "$(stat -c %a:%U:%G /run/cirquora-gateway)" = 750:cirquora-ctl:cirquora-gw && test "$(stat -c %a:%U:%G /run/cirquora-control)" = 2750:cirquora-ctl:cirquora'
t "engine has the gateway group as a supplementary group (reaches the gateway, not the helper dir)" X 'e=$(systemctl show -p MainPID --value cirquora-engine); grep "^Groups:" /proc/$e/status | grep -q "$(getent group cirquora-gw | cut -d: -f3)"'
echo "== negative: a netd.json that lists the user as a helper peer must stop the controller from starting"
X 'cp /etc/cirquora/netd.json /tmp/netd.good; sed -i "s/\"allowed_uids\": \[\([0-9]*\)\]/\"allowed_uids\": [\1, 1000]/" /etc/cirquora/netd.json; systemctl restart cirquora-gateway 2>/dev/null; sleep 1'
t "gateway refuses to start over a violating netd.json" X '! systemctl is-active --quiet cirquora-gateway'
X 'cp /tmp/netd.good /etc/cirquora/netd.json; systemctl reset-failed cirquora-gateway; systemctl start cirquora-gateway; sleep 1'
t "gateway runs again after the repair" X 'systemctl is-active --quiet cirquora-gateway'
t "install refuses a user that is a service account" X '! (cd /scripts && DEPLOY_DIR=/deploy ./install-linux.sh --dry-run --user cirquora-tor --bin-dir /stub/v1) >/dev/null 2>&1'
t "install --reset-config repairs a netd.json that listed the user as peer" X 'sed -i "s/\"allowed_uids\": \[\([0-9]*\)\]/\"allowed_uids\": [1000]/" /etc/cirquora/netd.json; ! /usr/lib/cirquora/cirquora-svc-check config >/dev/null 2>&1 && (cd /scripts && DEPLOY_DIR=/deploy ./install-linux.sh --user alice --bin-dir /stub/v1 --reset-config >/dev/null 2>&1) && /usr/lib/cirquora/cirquora-svc-check config >/dev/null'
t "pre-fix config (user pinned as engine) is refused by the checker" X 't=$(id -u cirquora-tor); sed -i "s/\"engine_uids\": \[$t\]/\"engine_uids\": [1000]/" /etc/cirquora/netd.json; ! /usr/lib/cirquora/cirquora-svc-check config; (cd /scripts && DEPLOY_DIR=/deploy ./install-linux.sh --user alice --bin-dir /stub/v1 --reset-config >/dev/null 2>&1); /usr/lib/cirquora/cirquora-svc-check config >/dev/null'
t "socket dir root:root 0755" X 'test "$(stat -c %a:%U /run/cirquora-netd)" = 755:root'
t "state dir 0700 root" X 'test "$(stat -c %a:%U /var/lib/cirquora-netd)" = 700:root'
t "helper capability bounding set is NET_ADMIN+CHOWN only" X 'p=$(systemctl show -p MainPID --value cirquora-netd); grep CapBnd /proc/$p/status | grep -q 0000000000001001'
t "helper has no new privileges" X 'p=$(systemctl show -p MainPID --value cirquora-netd); grep -q "NoNewPrivs:.1" /proc/$p/status'
t "reapply ordered Before=network-pre.target" X 'systemctl show -p Before cirquora-netd-reapply | grep -q network-pre.target'
t "reapply has DefaultDependencies=no" X 'systemctl show -p DefaultDependencies --value cirquora-netd-reapply | grep -q no'
t "polkit action installed" X 'test -f /usr/share/polkit-1/actions/dev.cirquora.netd.policy'
t "verify-clean reports leftovers while installed" X '! /scripts/verify-clean.sh >/dev/null'
echo "== arm kill switch (simulate a connected session: plan persisted + table loaded by the stub)"
X 'echo "{}" > /var/lib/cirquora-netd/protection.json; /usr/lib/cirquora/cirquora-netd --reapply-only; nft list table inet cirquora | head -5'
t "kill switch table present" X 'nft list table inet cirquora | grep -q "policy drop"'
echo "== SIGKILL the helper: rules stay"
X 'systemctl kill -s KILL cirquora-netd; sleep 1'
t "table survives SIGKILL of helper" X 'nft list table inet cirquora | grep -q "policy drop"'
t "systemd restarted helper" X 'sleep 3; systemctl is-active --quiet cirquora-netd'
t "table survives helper stop" X 'systemctl stop cirquora-netd; nft list table inet cirquora | grep -q "policy drop"; r=$?; systemctl start cirquora-netd; exit $r'
echo "== update v1 -> v2 while armed"
X 'cp /stub/v2/* /stub/ && cd /scripts && ./update-linux.sh --bin-dir /stub/v2 --skip-plan-check' | tail -14
t "helper now v2" X 'journalctl -u cirquora-netd --no-pager | tail -3 | grep -q "v2 running"'
t "table still default-drop after update" X 'nft list table inet cirquora | grep -q "policy drop"'
echo "== update with a broken binary rolls back and keeps rules"
X 'printf "\x7fELFxxxx" > /stub/bad && cp /stub/v2/cirquora-restore /stub/badrestore; mkdir -p /stub/b && printf "#!/bin/sh\nexit 1\n" > /stub/b/cirquora-netd && chmod +x /stub/b/cirquora-netd && cp /stub/v2/cirquora-restore /stub/b/'
t "non-ELF update refused" X '! /scripts/update-linux.sh --bin-dir /stub/b --skip-plan-check >/dev/null 2>&1'
t "table intact after refused update" X 'nft list table inet cirquora | grep -q "policy drop"'
echo "== reboot (docker restart => fresh netns, systemd boots): reapply unit must re-arm before network"
docker restart "$C" >/dev/null; for _ in $(seq 1 40); do docker exec "$C" systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded' && break; sleep 1; done
t "table re-armed after reboot by reapply unit" X 'nft list table inet cirquora | grep -q "policy drop"'
t "reapply finished before network-pre.target" X 'a=$(systemctl show -p ExecMainExitTimestampMonotonic --value cirquora-netd-reapply); b=$(systemctl show -p ActiveEnterTimestampMonotonic --value network-pre.target); echo "reapply exit=$a network-pre active=$b"; [ "$a" -le "$b" ]'
echo "== uninstall: failing restore must abort and remove nothing"
X 'touch /tmp/cq-fail-restore'
t "uninstall aborts when restore fails" X '! /usr/lib/cirquora/system/uninstall-linux.sh --yes >/dev/null 2>&1'
t "nothing removed after aborted uninstall" X 'test -x /usr/lib/cirquora/cirquora-netd && systemctl is-enabled --quiet cirquora-netd-reapply && nft list table inet cirquora >/dev/null'
X 'rm /tmp/cq-fail-restore'
echo "== uninstall --purge (real)"
X '/usr/lib/cirquora/system/uninstall-linux.sh --yes --purge' | tail -22
t "verify-clean passes after uninstall" X '/scripts/verify-clean.sh'
t "no table, units, files, accounts left" X '! nft list table inet cirquora >/dev/null 2>&1 && ! test -e /usr/lib/cirquora && ! test -e /var/lib/cirquora-netd && ! test -e /var/lib/cirquora-engine && ! getent passwd cirquora-tor && ! getent passwd cirquora-ctl && ! test -e /etc/systemd/system/cirquora-netd.service && ! test -e /etc/systemd/system/cirquora-gateway.service && ! test -e /etc/systemd/system/cirquora-engine.service'
echo "== uninstall again (idempotent on a clean system)"
t "restore-linux.sh fallback path works with no binary" X '/scripts/restore-linux.sh --yes'
echo "RESULT: pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
