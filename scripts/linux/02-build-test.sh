#!/usr/bin/env bash
# Build + test the root workspace (all features) and build release daemon + CLI. Long under emulation.
# Usage: 02-build-test.sh [test|release|all]   (logs: docker volume cqx86-out, /out/*.log)
. "$(dirname "$0")/common.sh"
what="${1:-all}"
if [ "$what" = test ] || [ "$what" = all ]; then
  brun "$BUILDER" bash -c 'cargo test --workspace --all-features --no-fail-fast 2>&1 | tee /out/test.log | grep -E "^test result|FAILED|panicked|^error" ; echo "exit=${PIPESTATUS[0]}"'
fi
if [ "$what" = release ] || [ "$what" = all ]; then
  brun "$BUILDER" bash -c 'cargo build --release --locked -p cirquora-daemon -p cirquora-cli 2>&1 | tee /out/release.log | tail -5
    mkdir -p /out/bin && cp /target/release/cirquora /target/release/cirquora-daemon /out/bin/ && file /out/bin/*'
fi
