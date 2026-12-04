#!/usr/bin/env bash
# Checks that every place that declares the product version agrees, and (with a tag argument) that the release tag
# equals that version.
#   scripts/release/check-version.sh [TAG]
# TAG is a git tag WITHOUT a leading "v": MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-prerelease (0.9.8, 0.9.8-beta.1).
# Declared places: root Cargo.toml [workspace.package], apps/desktop/src-tauri/Cargo.toml and tauri.conf.json,
# apps/desktop/ui/package.json and package-lock.json, docs/openapi.yaml, the standalone crates (benchmarks, tests/e2e,
# tests/fuzzlike), every first-party package in the five Cargo.lock files, and a "## [VERSION]" heading in CHANGELOG.md
# (only checked when TAG is given). Read-only; needs bash, awk, sed and python3 (for JSON).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

tag="${1:-}"
semver='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$'
fail=0
bad() { echo "::error::$*"; fail=1; }

toml_ws_version() { awk '/^\[workspace\.package\]/{s=1;next} /^\[/{s=0} s && /^version[ ]*=/{gsub(/.*= *"|".*/,"");print;exit}' "$1"; }
toml_pkg_version() { awk '/^\[package\]/{s=1;next} /^\[/{s=0} s && /^version[ ]*=/{gsub(/.*= *"|".*/,"");print;exit}' "$1"; }
json_version() { python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$1"; }
lock_versions() { awk 'BEGIN{RS="";FS="\n"} $0 ~ /name = "cirquora/ && $0 !~ /source =/ {v=$3; gsub(/.*= *"|".*/,"",v); print v}' "$1" | sort -u; }

want="${tag:-$(toml_ws_version Cargo.toml)}"
[[ "$want" =~ $semver ]] || { echo "::error::'$want' is not MAJOR.MINOR.PATCH[-prerelease] (no leading v)"; exit 1; }

check() { # label actual
  if [ "$2" != "$want" ]; then bad "$1 declares '$2', expected '$want'"; else echo "ok   $1 = $2"; fi
}

check "Cargo.toml [workspace.package]" "$(toml_ws_version Cargo.toml)"
check "apps/desktop/src-tauri/Cargo.toml" "$(toml_pkg_version apps/desktop/src-tauri/Cargo.toml)"
for m in benchmarks tests/e2e tests/fuzzlike; do check "$m/Cargo.toml" "$(toml_pkg_version "$m/Cargo.toml")"; done
check "apps/desktop/src-tauri/tauri.conf.json" "$(json_version apps/desktop/src-tauri/tauri.conf.json)"
check "apps/desktop/ui/package.json" "$(json_version apps/desktop/ui/package.json)"
check "apps/desktop/ui/package-lock.json" "$(json_version apps/desktop/ui/package-lock.json)"
check "docs/openapi.yaml info.version" "$(sed -n 's/^  version: *//p' docs/openapi.yaml | head -n1 | tr -d "\"' ")"
for lock in Cargo.lock apps/desktop/src-tauri/Cargo.lock benchmarks/Cargo.lock tests/e2e/Cargo.lock tests/fuzzlike/Cargo.lock; do
  vs="$(lock_versions "$lock")"
  if [ "$vs" != "$want" ]; then bad "$lock has first-party package versions: $(echo "$vs" | tr '\n' ' ') (expected only '$want'; run cargo update --workspace)"; else echo "ok   $lock first-party packages = $want"; fi
done

if [ -n "$tag" ]; then
  if grep -Fq "## [$want]" CHANGELOG.md; then echo "ok   CHANGELOG.md has a [$want] section"; else bad "CHANGELOG.md has no '## [$want]' section"; fi
fi

if [ "$fail" -ne 0 ]; then echo "Version check FAILED."; exit 1; fi
echo "Version check passed: $want"
