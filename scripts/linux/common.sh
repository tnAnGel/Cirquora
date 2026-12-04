#!/usr/bin/env bash
# Shared settings for the Linux x86_64 (emulated) verification scripts.
# Everything lives in docker objects prefixed "cqx86-"; run ./cleanup.sh to remove them.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PLAT="${PLAT:-linux/amd64}"           # use linux/arm64 to repeat natively on Apple Silicon
P="${PFX:-cqx86}"
BUILDER="$P-builder"
SRC_VOL="$P-src"; TGT_VOL="$P-target"; REG_VOL="$P-cargo"; RUSTUP_VOL="$P-rustup"; OUT_VOL="$P-out"; TAURI_VOL="$P-tauri-target"
# Run a command inside the builder with source/target/registry volumes mounted.
brun() {
  docker run --rm --platform "$PLAT" \
    -v "$SRC_VOL:/src" -v "$TGT_VOL:/target" -v "$TAURI_VOL:/tauri-target" -v "$REG_VOL:/usr/local/cargo/registry" -v "$RUSTUP_VOL:/usr/local/rustup" -v "$OUT_VOL:/out" \
    -e CARGO_TARGET_DIR=/target -e CARGO_TERM_COLOR=never -e CIRQUORA_TEST_TIMEOUT_SCALE=${CIRQUORA_TEST_TIMEOUT_SCALE:-4} -e APPIMAGE_EXTRACT_AND_RUN=1 -e NO_STRIP=true \
    -w /src "$@"
}
