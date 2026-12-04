#!/usr/bin/env bash
# Verify that nothing of Cirquora's system mode remains. Read-only. Exit 0 = clean, 1 = leftovers, 2 = usage.
#   verify-clean.sh [--runtime-only] [--keep-user] [--dry-run]
# --runtime-only  check only live network state (rules, routes, TUN, resolver) + the persisted plan; use after
#                 `cirquora-restore`. Without it also checks units, files, state dir, polkit, accounts (after uninstall).
# --keep-user     do not flag the cirquora-tor / _cirquora account (uninstall without --purge).
# Needs root to read the firewall (nft/pfctl). Linux and macOS.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"
RUNTIME_ONLY=0; KEEP_USER=0
parse_common "$@"; set -- "${ARGS[@]+"${ARGS[@]}"}"
for a in "$@"; do case "$a" in --runtime-only) RUNTIME_ONLY=1;; --keep-user) KEEP_USER=1;; *) echo "unknown argument: $a" >&2; exit 2;; esac; done
BAD=0
fail() { printf 'LEFTOVER: %s\n' "$*"; BAD=1; }
ok()   { printf 'ok: %s\n' "$*"; }
chk()  { # chk DESCRIPTION -- cmd...   (cmd succeeds => leftover is present)
  local d="$1"; shift
  if [ "$DRY" = 1 ]; then printf '+ check %s: %s\n' "$d" "$*"; return; fi
  if "$@" >/dev/null 2>&1; then fail "$d"; else ok "no $d"; fi
}
exists() { [ -e "$1" ] || [ -L "$1" ]; }
OS="$(uname -s)"
[ "$DRY" = 1 ] || [ "$(id -u)" = 0 ] || { echo "run as root: the firewall cannot be read otherwise (a false 'clean' would be worse)" >&2; exit 2; }

if [ "$OS" = Linux ]; then
  if have nft || [ "$DRY" = 1 ]; then
    chk "nft table inet cirquora" nft list table inet cirquora
    for f in ip ip6 bridge arp; do chk "nft table $f cirquora" nft list table "$f" cirquora; done
    if [ "$DRY" != 1 ] && nft list ruleset 2>/dev/null | grep -qi cirquora; then fail "nft ruleset mentions cirquora"; fi
  else warn "nft not installed: firewall state not checked"; fi
  if have ip || [ "$DRY" = 1 ]; then
    if [ "$DRY" = 1 ]; then echo "+ check TUN/routes/ip rules: ip -o link; ip route; ip -6 route; ip rule"; else
      if ip -o link show | grep -qE '^[0-9]+: (cirquora|cqtun)'; then fail "network interface cirquora*/cqtun*"; else ok "no cirquora TUN interface"; fi
      if { ip route show table all; ip -6 route show table all; } 2>/dev/null | grep -qE 'dev (cirquora|cqtun)'; then fail "route via cirquora TUN"; else ok "no cirquora routes"; fi
      if { ip rule show; ip -6 rule show; } 2>/dev/null | grep -qi cirquora; then fail "ip rule mentioning cirquora"; else ok "no cirquora ip rules"; fi
    fi
  fi
  chk "resolver override in /etc/resolv.conf" grep -qi cirquora /etc/resolv.conf
  chk "persisted protection plan (would re-arm at boot)" test -e /var/lib/cirquora-netd/protection.json
  chk "resolver backup in state dir" test -e /var/lib/cirquora-netd/resolv.saved
  if have resolvectl; then chk "systemd-resolved link config for cirquora*" bash -c "resolvectl status 2>/dev/null | grep -Ei '^Link [0-9]+ \((cirquora|cqtun)'"; fi
  if [ "$RUNTIME_ONLY" = 0 ]; then
    for u in cirquora-netd.service cirquora-netd-reapply.service cirquora-gateway.service cirquora-engine.service; do
      chk "systemd unit $u" bash -c "systemctl list-unit-files '$u' --no-legend 2>/dev/null | grep -q '$u'"
      chk "running/active $u" systemctl is-active --quiet "$u"
      chk "unit file for $u" test -e "/etc/systemd/system/$u"
      chk "enable symlink for $u" bash -c "ls /etc/systemd/system/*.wants/$u >/dev/null 2>&1"
    done
    for p in /usr/lib/cirquora /usr/sbin/cirquora-restore /var/lib/cirquora-netd /etc/cirquora /run/cirquora-netd /var/lib/cirquora-engine /run/cirquora /run/cirquora-gateway /run/cirquora-control \
             /usr/share/polkit-1/actions/dev.cirquora.netd.policy /usr/lib/sysusers.d/cirquora.conf /usr/lib/tmpfiles.d/cirquora.conf /etc/sudoers.d/cirquora-restore; do
      chk "path $p" test -e "$p"
    done
    if [ "$KEEP_USER" = 0 ]; then for a in cirquora-tor cirquora-ctl; do chk "account $a" getent passwd "$a"; chk "group $a" getent group "$a"; done; chk "group cirquora" getent group cirquora; chk "group cirquora-gw" getent group cirquora-gw; fi
  fi
elif [ "$OS" = Darwin ]; then
  if [ "$DRY" = 1 ]; then
    echo "+ pfctl -a com.cirquora -sr; pfctl -a com.cirquora -sn; pfctl -sr | grep com.cirquora; ifconfig -l; netstat -rn | grep cirquora; scutil --dns"
  else
    if pfctl -a com.cirquora -sr 2>/dev/null | grep -q .; then fail "pf rules in anchor com.cirquora"; else ok "pf anchor com.cirquora empty"; fi
    if pfctl -sr 2>/dev/null | grep -q 'com.cirquora'; then fail "main pf ruleset references anchor com.cirquora"; else ok "main ruleset has no cirquora anchor"; fi
    exists /etc/pf.anchors/com.cirquora && fail "/etc/pf.anchors/com.cirquora"
    MAC_STATE="/Library/Application Support/Cirquora"
    if [ -f "$MAC_STATE/tun.name" ]; then
      t="$(cat "$MAC_STATE/tun.name")"; ifconfig "$t" >/dev/null 2>&1 && fail "TUN interface $t"
    fi
    chk "persisted protection plan" test -e "$MAC_STATE/protection.json"
    chk "emergency-block marker" test -e "$MAC_STATE/EMERGENCY-BLOCK.txt"
    chk "resolver backup in state dir" test -e "$MAC_STATE/resolv.saved"
    [ "$(networksetup -listallnetworkservices >/dev/null 2>&1; echo $?)" = 0 ] || warn "cannot list network services"
  fi
  if [ "$RUNTIME_ONLY" = 0 ]; then
    chk "launchd job dev.cirquora.netd" launchctl print system/dev.cirquora.netd
    for p in /Library/LaunchDaemons/dev.cirquora.netd.plist /Library/PrivilegedHelperTools/dev.cirquora.netd /usr/local/sbin/cirquora-restore \
             "/Library/Application Support/Cirquora" /var/log/cirquora-netd.log; do
      chk "path $p" test -e "$p"
    done
    if [ "$KEEP_USER" = 0 ]; then for a in _cirquora _cirquora_gw; do chk "account $a" dscl . -read "/Users/$a"; done; chk "group _cirquora_ipc" dscl . -read /Groups/_cirquora_ipc; fi
  fi
else
  echo "unsupported OS: $OS (Windows: verify-clean.ps1)" >&2; exit 2
fi
if [ "$DRY" = 1 ]; then echo "(dry-run: nothing was checked)"; exit 0; fi
[ "$BAD" = 0 ] && echo "CLEAN: nothing of Cirquora system mode remains" || echo "NOT CLEAN: see LEFTOVER lines above"
exit "$BAD"
