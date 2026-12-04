#!/usr/bin/env bash
# Isolated cross-compilation toolchain for scripts/build.sh (bash 3.2+, macOS/Linux).
#
# Installs rustup + the Rust targets + cargo-zigbuild + cargo-xwin + zig (PyPI "ziglang") under ONE
# directory (default ~/.cache/cirquora-rustup) without touching the system / Homebrew Rust.
#
#   scripts/lib/cross-toolchain.sh install        # download and install everything (idempotent)
#   eval "$(scripts/lib/cross-toolchain.sh env)"  # put it first in PATH of this shell
#   scripts/build.sh all --yes
#
# Override the location with CIRQUORA_TOOLCHAIN_HOME. See docs/cross-compilation.md.
# shellcheck disable=SC2016
set -euo pipefail

PREFIX=${CIRQUORA_TOOLCHAIN_HOME:-$HOME/.cache/cirquora-rustup}
TARGETS="x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-pc-windows-msvc x86_64-apple-darwin aarch64-apple-darwin"

emit_env() {
  printf 'export RUSTUP_HOME=%s\n' "'$PREFIX/rustup'"
  printf 'export CARGO_HOME=%s\n' "'$PREFIX/cargo'"
  printf 'export PATH=%s:%s:"$PATH"\n' "'$PREFIX/cargo/bin'" "'$PREFIX/venv/bin'"
}

install_all() {
  mkdir -p "$PREFIX"
  export RUSTUP_HOME=$PREFIX/rustup CARGO_HOME=$PREFIX/cargo
  export PATH=$CARGO_HOME/bin:$PREFIX/venv/bin:$PATH
  if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
    echo "== installing rustup into $PREFIX"
    tmp=$(mktemp "${TMPDIR:-/tmp}/rustup-init.XXXXXX")
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o "$tmp"
    sh "$tmp" -y --no-modify-path --profile minimal -c rustfmt,clippy
    rm -f "$tmp"
  fi
  echo "== rust targets"
  # shellcheck disable=SC2086
  rustup target add $TARGETS
  echo "== zig (PyPI ziglang)"
  if [ ! -x "$PREFIX/venv/bin/python3" ]; then python3 -m venv "$PREFIX/venv"; fi
  "$PREFIX/venv/bin/python3" -m pip install -q --upgrade ziglang
  "$PREFIX/venv/bin/python3" -m ziglang version
  echo "== cargo-zigbuild, cargo-xwin"
  unset CARGO_TARGET_DIR
  cargo install cargo-zigbuild cargo-xwin --locked
  echo
  echo "Done. Activate with:  eval \"\$($0 env)\""
  if ! command -v clang >/dev/null 2>&1; then
    echo "note: Windows targets also need clang/LLVM (macOS: brew install llvm; Debian: apt install clang lld)."
  fi
}

case ${1:-} in
  install) install_all ;;
  env) emit_env ;;
  *) echo "usage: $0 install | env" >&2; exit 2 ;;
esac
