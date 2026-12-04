#!/usr/bin/env bash
# Build the Tauri shell bundles (deb, rpm, appimage) inside the builder; outputs go to volume cqx86-out:/out/bundles.
. "$(dirname "$0")/common.sh"
brun -e CARGO_TARGET_DIR=/tauri-target "$BUILDER" bash -c '
  set -x
  (cd apps/desktop/ui && npm ci --no-audit --no-fund && npm run build) 2>&1 | tail -5
  export CARGO_INSTALL_ROOT=/tauri-target/tools PATH=/tauri-target/tools/bin:$PATH
  command -v cargo-tauri >/dev/null || cargo install tauri-cli --version "^2" --locked 2>&1 | tail -3
  cd apps/desktop/src-tauri
  cargo tauri build --bundles deb,rpm,appimage 2>&1 | tee /out/tauri.log | tail -40
  mkdir -p /out/bundles && find /tauri-target/release/bundle -maxdepth 2 -type f \( -name "*.deb" -o -name "*.rpm" -o -name "*.AppImage" \) -exec cp -v -t /out/bundles {} +
  ls -la /out/bundles'
