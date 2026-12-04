#!/usr/bin/env bash
# Print the SHA-256 of a wintun.dll in the exact form to paste into crates/cirquora-netd/src/windows/pin.rs (WINTUN_PINS).
# Build-time check only: it changes nothing, needs no network and no root. The pin table in the repository is EMPTY on purpose;
# the helper refuses to create the Wintun adapter (can_tun = false) until it is filled in. See docs/system-mode-windows.md,
# section "Wintun pin procedure".
#
#   scripts/system/wintun-pin.sh <wintun.dll> [x86_64|aarch64]
#   scripts/system/wintun-pin.sh --check <wintun.dll> <x86_64|aarch64>      # exit 0 only when the DLL equals the compiled-in pin
#
# The architecture is detected from the PE header (machine 0x8664 = x86_64, 0xAA64 = aarch64); a mismatch with the optional
# second argument is an error (a pin for the wrong architecture would be silently useless).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PIN_RS="$HERE/../../crates/cirquora-netd/src/windows/pin.rs"
CHECK=0
if [ "${1:-}" = "--check" ]; then CHECK=1; shift; fi
DLL="${1:?usage: wintun-pin.sh [--check] <wintun.dll> [x86_64|aarch64]}"
WANT="${2:-}"
[ -f "$DLL" ] && [ ! -L "$DLL" ] || { echo "not a plain file: $DLL" >&2; exit 2; }
SIZE="$(wc -c < "$DLL" | tr -d ' ')"
[ "$SIZE" -le 4194304 ] || { echo "refusing: $SIZE bytes > 4 MiB (the helper refuses such a file too)" >&2; exit 2; }
[ "$(head -c 2 "$DLL")" = "MZ" ] || { echo "not a PE file (no MZ header): $DLL" >&2; exit 2; }
# PE machine type: e_lfanew at 0x3c (u32 LE), then "PE\0\0", then the u16 LE machine
off=$(od -An -tu4 -j 60 -N 4 "$DLL" | tr -d ' ')
[ "$(dd if="$DLL" bs=1 skip="$off" count=4 2>/dev/null | od -An -c | tr -d ' \n')" = 'PE\0\0' ] || { echo "bad PE signature" >&2; exit 2; }
mach=$(od -An -tx2 -j $((off + 4)) -N 2 "$DLL" | tr -d ' ')
case "$mach" in
  8664) ARCH=x86_64;;
  aa64) ARCH=aarch64;;
  *) echo "unsupported PE machine type 0x$mach (the helper pins x86_64 and aarch64 only)" >&2; exit 2;;
esac
[ -z "$WANT" ] || [ "$WANT" = "$ARCH" ] || { echo "architecture mismatch: the DLL is $ARCH, you asked for $WANT" >&2; exit 2; }
if command -v sha256sum >/dev/null 2>&1; then SUM="$(sha256sum "$DLL" | cut -d' ' -f1)"; else SUM="$(shasum -a 256 "$DLL" | cut -d' ' -f1)"; fi
SUM="$(printf '%s' "$SUM" | tr 'A-F' 'a-f')"
if [ "$CHECK" = 1 ]; then
  grep -q "(\"$ARCH\", \"$SUM\")" "$PIN_RS" && { echo "OK: $DLL ($ARCH) matches the pin in $PIN_RS"; exit 0; }
  echo "NOT PINNED: $DLL ($ARCH, sha256 $SUM) is not in $PIN_RS" >&2; exit 1
fi
cat <<MSG
file:     $DLL
size:     $SIZE bytes
machine:  $ARCH
sha256:   $SUM

1. Compare this hash with the one published for the exact release you downloaded from https://www.wintun.net/ (and check the
   Authenticode signer is "WireGuard LLC"). Never pin a file you did not obtain and check yourself.
2. Paste into crates/cirquora-netd/src/windows/pin.rs, inside WINTUN_PINS (one line per architecture):

    ("$ARCH", "$SUM"),

3. Rebuild cirquora-netd for that target; ship the same DLL next to cirquora-netd.exe together with a file wintun.dll.sha256
   containing the line above's hash (the installer checks it before placing the DLL).
MSG
