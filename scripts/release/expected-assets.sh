#!/usr/bin/env bash
# Prints the release asset file names, one per line, prefixed "required " or "optional ".
#   scripts/release/expected-assets.sh VERSION
# This list is the single source of truth for the release workflow (the assemble job refuses to publish when a
# "required" file is missing) and for docs/installing.md. Naming scheme (VERSION has no leading v):
#   desktop installers   cirquora-VERSION-<os>-<arch>.<ext>      os: macos|linux|windows  arch: arm64|x86_64
#   CLI + daemon archive cirquora-cli-VERSION-<os>-<arch>.tar.gz  (.zip on Windows)
# An MSI cannot carry a pre-release suffix (WiX needs a numeric version), so for 0.9.8-beta.1 the Windows MSI is not built.
set -euo pipefail
v="${1:?usage: expected-assets.sh VERSION}"
suffix=0; case "$v" in *-*) suffix=1 ;; esac
r() { echo "required $1"; }
o() { echo "optional $1"; }
for p in linux-x86_64 linux-arm64 macos-arm64 macos-x86_64; do r "cirquora-cli-$v-$p.tar.gz"; done
r "cirquora-cli-$v-windows-x86_64.zip"
o "cirquora-cli-$v-windows-arm64.zip"
for p in macos-arm64 macos-x86_64; do r "cirquora-$v-$p.dmg"; r "cirquora-$v-$p.app.tar.gz"; done
for p in linux-x86_64 linux-arm64; do r "cirquora-$v-$p.deb"; r "cirquora-$v-$p.rpm"; r "cirquora-$v-$p.AppImage"; done
r "cirquora-$v-windows-x86_64-setup.exe"
if [ "$suffix" = 0 ]; then r "cirquora-$v-windows-x86_64.msi"; fi
o "cirquora-$v-windows-arm64-setup.exe"
if [ "$suffix" = 0 ]; then o "cirquora-$v-windows-arm64.msi"; fi
o "cirquora-$v-sbom.tar.gz"
r "SHA256SUMS"
