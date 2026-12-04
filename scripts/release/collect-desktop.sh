#!/usr/bin/env bash
# Copies the Tauri bundles of one platform to their stable release names and fails when an expected one is missing.
#   scripts/release/collect-desktop.sh VERSION PLATFORM BUNDLE_DIR OUT_DIR BUNDLES
# BUNDLE_DIR is <src-tauri target>/<triple>/release/bundle; BUNDLES is the comma list given to `tauri build --bundles`
# (dmg,app | deb,rpm,appimage | nsis,msi). Names: see scripts/release/expected-assets.sh.
set -euo pipefail
v="${1:?version}"; platform="${2:?platform}"; bdir="${3:?bundle dir}"; out="${4:?out dir}"; bundles="${5:?bundles}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"   # absolute: the app branch below changes directory
one() { # glob-dir pattern dest-name
  local dir="$1" pat="$2" dest="$3" f n=0 found=""
  for f in "$bdir/$dir"/$pat; do [ -f "$f" ] && { found="$f"; n=$((n + 1)); }; done
  [ "$n" -eq 1 ] || { echo "::error::expected exactly one $dir/$pat under $bdir, found $n"; find "$bdir" -maxdepth 2 | head -50; exit 1; }
  cp "$found" "$out/$dest"; echo "collected $dest  <-  $found"
}
for b in $(echo "$bundles" | tr ',' ' '); do
  case "$b" in
    dmg) one dmg '*.dmg' "cirquora-$v-$platform.dmg" ;;
    app)
      [ -d "$bdir/macos/Cirquora.app" ] || { echo "::error::$bdir/macos/Cirquora.app not found"; exit 1; }
      (cd "$bdir/macos" && COPYFILE_DISABLE=1 tar -czf "$out/cirquora-$v-$platform.app.tar.gz" Cirquora.app)
      echo "collected cirquora-$v-$platform.app.tar.gz" ;;
    deb) one deb '*.deb' "cirquora-$v-$platform.deb" ;;
    rpm) one rpm '*.rpm' "cirquora-$v-$platform.rpm" ;;
    appimage) one appimage '*.AppImage' "cirquora-$v-$platform.AppImage" ;;
    nsis) one nsis '*-setup.exe' "cirquora-$v-$platform-setup.exe" ;;
    msi) one msi '*.msi' "cirquora-$v-$platform.msi" ;;
    *) echo "::error::unknown bundle $b"; exit 1 ;;
  esac
done
