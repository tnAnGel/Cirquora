#!/usr/bin/env bash
# systemd unit checks: (1) systemd-analyze verify, (2) actually boot systemd in a container and start the unit.
# Needs prebuilt binaries in volume cqx86-out:/out/bin (02-build-test.sh release).
. "$(dirname "$0")/common.sh"
C="$P-systemd"; docker rm -f "$C" >/dev/null 2>&1 || true
IMG="$P-systemd-img"
docker build --platform "$PLAT" -t "$IMG" - <<'DF'
FROM debian:12
RUN apt-get update && apt-get install -y --no-install-recommends systemd systemd-sysv dbus curl python3 ca-certificates procps iproute2 \
    && rm -rf /var/lib/apt/lists/* && useradd --system --home-dir /var/lib/cirquora --shell /usr/sbin/nologin cirquora
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
DF
echo "== systemd-analyze verify (static)"
docker run --rm --platform "$PLAT" -v "$OUT_VOL:/out:ro" -v "$ROOT/deploy:/deploy:ro" "$IMG" bash -c '
  cp /out/bin/* /usr/local/bin/; cp /deploy/cirquora.service /etc/systemd/system/
  systemd-analyze --version | head -1
  systemd-analyze verify /etc/systemd/system/cirquora.service; echo "verify exit=$?"
  systemd-analyze security --no-pager --offline=true /etc/systemd/system/cirquora.service 2>&1 | tail -4 || true'
echo "== boot systemd and start the unit"
docker run -d --name "$C" --platform "$PLAT" --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock \
  -v "$OUT_VOL:/out:ro" -v "$ROOT/deploy:/deploy:ro" -v "$(cd "$(dirname "$0")" && pwd):/scripts:ro" "$IMG" >/dev/null
sleep 15
docker exec "$C" systemctl is-system-running || true
# Under Rosetta (amd64 on Apple Silicon) the emulator itself reads /proc/sys/vm/mmap_min_addr, which the unit's
# ProcSubset=pid / ProtectKernelTunables hides: the daemon then dies with SIGTRAP ("Unable to open
# /proc/sys/vm/mmap_min_addr", VMAllocationTracker). That is an emulation artifact, not a unit bug; set
# ROSETTA_DROPIN=0 on real hardware to test the unit exactly as shipped.
docker exec -e RD="${ROSETTA_DROPIN:-1}" "$C" bash -c 'cp /out/bin/* /usr/local/bin/; cp /deploy/cirquora.service /etc/systemd/system/
  if [ "$RD" = 1 ]; then mkdir -p /etc/systemd/system/cirquora.service.d; printf "[Service]\nProcSubset=all\nProtectProc=default\nProtectKernelTunables=no\n" > /etc/systemd/system/cirquora.service.d/rosetta.conf; fi
  systemctl daemon-reload; systemctl start cirquora; sleep 8; systemctl status cirquora --no-pager | head -15; ls -ld /run/cirquora /var/lib/cirquora; ls -l /run/cirquora'
docker exec "$C" bash -c 'sudo -n true 2>/dev/null; su -s /bin/bash cirquora -c "/usr/local/bin/cirquora --socket /run/cirquora/cirquora.sock status"' || true
docker exec "$C" bash -c 'journalctl -u cirquora --no-pager | tail -10; systemctl stop cirquora; systemctl is-active cirquora; journalctl -u cirquora --no-pager | tail -4'
docker rm -f "$C" >/dev/null; docker rmi "$IMG" >/dev/null
