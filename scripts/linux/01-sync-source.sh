#!/usr/bin/env bash
# Copy the source into the docker volume cqx86-src.
# Default: `git archive HEAD` (a consistent committed snapshot). SYNC_MODE=worktree copies the working tree instead
# (without target/node_modules/.git; may be inconsistent while others are editing).
. "$(dirname "$0")/common.sh"
for v in "$SRC_VOL" "$TGT_VOL" "$TAURI_VOL" "$REG_VOL" "$OUT_VOL"; do docker volume create "$v" >/dev/null; done
docker run --rm --platform "$PLAT" -v "$SRC_VOL:/src" alpine sh -c 'rm -rf /src/* /src/.[!.]* 2>/dev/null; true'
if [ "${SYNC_MODE:-head}" = worktree ]; then
  COPYFILE_DISABLE=1 tar -C "$ROOT" --no-xattrs --no-mac-metadata --exclude="._*" --exclude=./target --exclude=node_modules \
    --exclude=./.git --exclude=./dist --exclude=./benchmarks/target --exclude=./tests/e2e/target \
    --exclude=./apps/desktop/src-tauri/target --exclude=./.codegraph --exclude=.DS_Store -cf - . \
    | docker run --rm -i --platform "$PLAT" -v "$SRC_VOL:/src" alpine tar -C /src -xf -
else
  git -C "$ROOT" archive HEAD | docker run --rm -i --platform "$PLAT" -v "$SRC_VOL:/src" alpine tar -C /src -xf -
fi
echo "source synced to volume $SRC_VOL ($(git -C "$ROOT" rev-parse --short HEAD), mode=${SYNC_MODE:-head})"
