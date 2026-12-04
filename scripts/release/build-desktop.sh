#!/usr/bin/env bash
# Builds the desktop installers of one target, with the whole-system helper binaries bundled where possible.
#   scripts/release/build-desktop.sh TRIPLE BUNDLES [EXTRA_TAURI_CONFIG_JSON]
# Run from anywhere; needs Node dependencies of apps/desktop/ui installed (`npm ci`) and the Tauri CLI as `tauri`
# (or set TAURI_CMD="cargo tauri"). Output: apps/desktop/src-tauri/target/<TRIPLE>/release/bundle (or $CARGO_TARGET_DIR).
#
# Linux and macOS: scripts/system/stage-helper-bins.sh builds the five helper binaries for TRIPLE (--locked, release)
#   and tauri.helper-bin.conf.json puts them into the bundle, so the in-app "Install background service" works.
# Windows: built WITHOUT the helper binaries. They need a wintun.dll whose SHA-256 is pinned in
#   crates/cirquora-netd/src/windows/pin.rs (the table is empty on purpose); without the pin the helper refuses to
#   create the adapter anyway. scripts/build.bat does the same. The release notes say so.
# Signing: macOS bundles are ad-hoc signed ("-", tauri.macos.conf.json). When APPLE_* variables carry real values
#   (CI secrets) tauri signs with them (and notarizes when APPLE_ID/APPLE_PASSWORD/APPLE_TEAM_ID are set). Variables
#   that are empty strings (an absent secret) are unset here so tauri never sees them.
set -euo pipefail
triple="${1:?target triple}"; bundles="${2:?bundles}"; extra="${3:-}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tauri="${TAURI_CMD:-tauri}"

for v in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID \
         TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD; do
  if [ -z "${!v:-}" ]; then unset "$v"; fi
done

os="$(uname -s)"
cfg=()
case "$os" in
  MINGW* | MSYS* | CYGWIN* | *_NT*)
    echo "note: Windows build WITHOUT the whole-system helper binaries (Wintun is not pinned)" ;;
  *)
    rm -rf "$root/apps/desktop/src-tauri/helper-bin"
    "$root/scripts/system/stage-helper-bins.sh" --target "$triple"
    cfg+=(--config tauri.helper-bin.conf.json) ;;
esac
[ -z "$extra" ] || cfg+=(--config "$extra")

cd "$root/apps/desktop/src-tauri"
# NOTE: never pass --features mock-engine: release bundles use the real engines.
# shellcheck disable=SC2086  # TAURI_CMD may be "cargo tauri"
# (bash 3.2 on macOS cannot expand an empty array under `set -u`, hence the two branches)
if [ "${#cfg[@]}" -gt 0 ]; then
  $tauri build --target "$triple" --bundles "$bundles" --ci "${cfg[@]}"
else
  $tauri build --target "$triple" --bundles "$bundles" --ci
fi
