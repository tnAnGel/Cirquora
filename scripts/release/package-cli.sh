#!/usr/bin/env bash
# Packs the standalone `cirquora` CLI and `cirquora-daemon` of one platform into the release archive.
#   scripts/release/package-cli.sh VERSION PLATFORM BIN_DIR OUT_DIR [--smoke]
# PLATFORM is <os>-<arch> (linux-x86_64, linux-arm64, macos-arm64, macos-x86_64, windows-x86_64, windows-arm64).
# BIN_DIR holds the release binaries (target/<triple>/release). Produces OUT_DIR/cirquora-cli-VERSION-PLATFORM.tar.gz
# (.zip for Windows). --smoke runs `--version` of both binaries from the unpacked archive and requires VERSION in the
# output (only for platforms the runner can execute).
set -euo pipefail
v="${1:?version}"; platform="${2:?platform}"; bin="${3:?bin dir}"; out="${4:?out dir}"; smoke="${5:-}"
case "$platform" in windows-*) ext=".exe"; zip=1 ;; *) ext=""; zip=0 ;; esac
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
name="cirquora-cli-$v-$platform"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
mkdir -p "$work/$name" "$out"
for b in cirquora cirquora-daemon; do
  [ -f "$bin/$b$ext" ] || { echo "::error::missing binary $bin/$b$ext"; exit 1; }
  cp "$bin/$b$ext" "$work/$name/"
done
cp "$root/README.md" "$root/LICENSE" "$root/CHANGELOG.md" "$work/$name/"
out="$(cd "$out" && pwd)"
if [ "$zip" = 1 ]; then
  if command -v 7z >/dev/null 2>&1; then (cd "$work" && 7z a -tzip -bso0 "$out/$name.zip" "$name")
  else (cd "$work" && zip -qr "$out/$name.zip" "$name"); fi
  archive="$out/$name.zip"
else
  (cd "$work" && COPYFILE_DISABLE=1 tar -czf "$out/$name.tar.gz" "$name")
  archive="$out/$name.tar.gz"
fi
echo "packed $archive"
if [ "$smoke" = "--smoke" ]; then
  chk="$(mktemp -d)"; trap 'rm -rf "$work" "$chk"' EXIT
  if [ "$zip" = 1 ]; then (cd "$chk" && 7z x -bso0 "$archive"); else tar -xzf "$archive" -C "$chk"; fi
  for b in cirquora cirquora-daemon; do
    o="$("$chk/$name/$b$ext" --version)"; echo "$o"
    case "$o" in *"$v"*) ;; *) echo "::error::$b --version does not report $v"; exit 1 ;; esac
  done
fi
