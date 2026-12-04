#!/usr/bin/env bash
# Prints the body of the "## [VERSION]" section of CHANGELOG.md (without the heading line) to stdout.
#   scripts/release/extract-notes.sh VERSION
# Fails (exit 1) when the section is missing or empty.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
v="${1:?usage: extract-notes.sh VERSION}"
out="$(awk -v v="$v" '
  index($0, "## [" v "]") == 1 { grab = 1; next }
  grab && /^## \[/ { exit }
  grab { print }
' CHANGELOG.md)"
if [ -z "$(printf '%s' "$out" | tr -d '[:space:]')" ]; then
  echo "CHANGELOG.md has no (or an empty) section '## [$v]'" >&2
  exit 1
fi
printf '%s\n' "$out"
