#!/usr/bin/env bash
# Install the Tauri bundles (volume cqx86-out:/out/bundles) in clean distro containers and run the prebuilt
# daemon + CLI (volume cqx86-out:/out/bin) through the live Arti smoke test.
# Usage: 04-install-tests.sh [debian12|ubuntu2404|fedora|appimage|all]
. "$(dirname "$0")/common.sh"
HERE="$(cd "$(dirname "$0")" && pwd)"
run_c() { docker run --rm --platform "$PLAT" -v "$OUT_VOL:/out:ro" -v "$HERE:/scripts:ro" "$@"; }
deb_test() {  # $1 image
  run_c "$1" bash -c '
    set -e; export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq && apt-get install -y -qq curl python3 ca-certificates >/dev/null
    apt-get install -y ./$(ls /out/bundles/*.deb | head -1) 2>&1 | tail -25
    echo "--- dpkg -I"; dpkg -I /out/bundles/*.deb | sed -n 1,30p
    echo "--- files"; dpkg -L cirquora | head -30
    echo "--- desktop"; cat /usr/share/applications/*irquora*.desktop; apt-get install -y -qq desktop-file-utils >/dev/null; desktop-file-validate /usr/share/applications/*irquora*.desktop && echo desktop-valid
    echo "--- ldd missing"; ldd /usr/bin/* 2>/dev/null | grep "not found" || echo none
    echo "--- desktop app under xvfb (12s, no D-Bus session)"; apt-get install -y -qq xvfb xauth >/dev/null
    (useradd -m u 2>/dev/null; su u -c "RUST_LOG=info timeout 12 xvfb-run -a /usr/bin/cirquora-desktop" 2>&1 | tail -12; echo "app exit=${PIPESTATUS[0]} (124 = still running at timeout)")
    echo "--- daemon+cli smoke"; cp /out/bin/* /usr/local/bin/ && /scripts/live-smoke-bin.sh /usr/local/bin'
}
fedora_test() {
  run_c fedora:latest bash -c '
    set -e; dnf -y -q install curl python3 desktop-file-utils >/dev/null
    rpm -qpi /out/bundles/*.rpm; echo "--- requires"; rpm -qpR /out/bundles/*.rpm
    dnf -y install /out/bundles/*.rpm 2>&1 | tail -15
    rpm -ql cirquora | head -20; desktop-file-validate /usr/share/applications/*irquora*.desktop && echo desktop-valid
    ldd /usr/bin/cirquora* 2>/dev/null | grep "not found" || echo "ldd: none missing"
    cp /out/bin/* /usr/local/bin/ && /scripts/live-smoke-bin.sh /usr/local/bin'
}
appimage_test() {
  run_c debian:12 bash -c '
    set -e; apt-get update -qq && apt-get install -y -qq file xvfb xauth libwebkit2gtk-4.1-0 libayatana-appindicator3-1 libgtk-3-0 >/dev/null
    cp /out/bundles/*.AppImage /tmp/c.AppImage && cd /tmp && chmod +x c.AppImage && ./c.AppImage --appimage-extract >/dev/null
    ls squashfs-root; cat squashfs-root/*.desktop; file squashfs-root/usr/bin/* | head
    ldd squashfs-root/usr/bin/cirquora-desktop 2>/dev/null | grep "not found" || echo "ldd: none missing"
    (set +e; APPIMAGE_EXTRACT_AND_RUN=1 timeout 15 xvfb-run -a ./c.AppImage; echo "appimage exit=$? (124 = still running at timeout)") 2>&1 | tail -15'
}
w="${1:-all}"
{ [ "$w" = debian12 ] || [ "$w" = all ]; } && { echo "######## Debian 12"; deb_test debian:12; }
{ [ "$w" = ubuntu2404 ] || [ "$w" = all ]; } && { echo "######## Ubuntu 24.04"; deb_test ubuntu:24.04; }
{ [ "$w" = fedora ] || [ "$w" = all ]; } && { echo "######## Fedora"; fedora_test; }
{ [ "$w" = appimage ] || [ "$w" = all ]; } && { echo "######## AppImage (extracted)"; appimage_test; }
true
