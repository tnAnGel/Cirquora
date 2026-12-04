#!/bin/sh
# Constant elevated stager of the helper installer (Linux pkexec / macOS osascript). Embedded into the app by
# `include_str!` and passed as `/bin/sh -c <this text> cirquora-stage ARGS...`; it is NEVER read from the bundle.
#
# Why: the app verifies the bundle, but verification and use are separate opens (TOCTOU). Here the ROOT process
# copies every listed file out of the (untrusted) source directory into a fresh root-only directory, refusing
# symbolic links, and checks the SHA-256 of the COPY against the hashes the app baked in. Only then does it run the
# installer from the copy. Whatever a user-level process does to the source after the copy has no effect.
#
# ARGS: <stage-base-dir> <source-dir> <user> <install|uninstall> <script-rel> <binary-dir-rel|-> HASH:REL...
set -eu
umask 077
PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH
base=$1 src=$2 user=$3 kind=$4 script=$5 bindir=$6
shift 6
die() { echo "cirquora-stage: $2" >&2; exit "$1"; }
case "$base" in /*) ;; *) die 64 "stage base must be absolute" ;; esac
case "$src" in /*) ;; *) die 64 "source must be absolute" ;; esac
case "$user" in '' | -* | *[!A-Za-z0-9_.-]*) die 64 "bad user name" ;; esac
case "$kind" in install | uninstall) ;; *) die 64 "bad operation" ;; esac
safe() { # a relative path of plain components only
  case "$1" in '' | /* | *..* | *//* | */ | *[!A-Za-z0-9._/-]*) return 1 ;; esac
}
safe "$script" || die 64 "bad script path"
[ "$bindir" = "-" ] || safe "$bindir" || die 64 "bad binary directory"
sha() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
[ -d "$base" ] && [ ! -L "$base" ] || die 70 "stage base $base is not a plain directory"
stage=$(mktemp -d "$base/cirquora-stage.XXXXXX") || die 70 "cannot create the staging directory"
[ -d "$stage" ] && [ ! -L "$stage" ] || die 70 "staging directory is not a plain directory"
trap 'rm -rf "$stage"' EXIT HUP INT TERM
found=0
for e in "$@"; do
  h=${e%%:*}
  rel=${e#*:}
  safe "$rel" || die 65 "unsafe path in the manifest: $rel"
  case "$h" in *[!0-9a-f]* | '') die 65 "bad hash for $rel" ;; esac
  [ "${#h}" -eq 64 ] || die 65 "bad hash length for $rel"
  mkdir -p "$stage/$(dirname "$rel")"
  [ ! -L "$src/$rel" ] || die 66 "$rel is a symbolic link"
  cp -P "$src/$rel" "$stage/$rel" || die 66 "cannot copy $rel"
  { [ -f "$stage/$rel" ] && [ ! -L "$stage/$rel" ]; } || die 66 "$rel did not copy as a regular file"
  [ "$(sha "$stage/$rel")" = "$h" ] || die 67 "$rel does not match the recorded hash"
  [ "$rel" != "$script" ] || found=1
done
[ "$found" = 1 ] || die 65 "the installer script is not in the manifest"
chmod -R go-w "$stage"
find "$stage" -name '*.sh' -exec chmod 0755 {} +
set +e
if [ "$kind" = install ]; then
  [ "$bindir" != "-" ] || die 64 "install needs a binary directory"
  "$stage/$script" --user "$user" --bin-dir "$stage/$bindir"
else
  "$stage/$script" --yes
fi
rc=$?
exit "$rc"
