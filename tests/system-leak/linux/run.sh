#!/bin/sh
# Linux leak lab. Needs Docker (OrbStack/Docker Desktop/Linux). Everything runs in containers with their own
# network namespaces on `--internal` networks: the host's routes, firewall and DNS are never touched.
#   ./run.sh                 build, run all tests, clean up
#   ./run.sh --no-build      reuse tests/system-leak/linux/bin/*
#   ./run.sh --only LT-ORD   run selected tests
#   ./run.sh --keep          leave the containers for debugging; remove with ./run.sh --cleanup
set -eu
cd "$(dirname "$0")"
exec python3 leaklab.py "$@"
