#!/usr/bin/env bash
# Remove every docker object created by the Linux verification scripts (containers, cqx86-* volumes/images, pulled base images, build cache).
set -u
P="${PFX:-cqx86}"
docker ps -aq --filter "name=$P" | xargs -r docker rm -f >/dev/null 2>&1
docker volume ls -q | grep -E "^($P-|tb$)" | xargs -r docker volume rm >/dev/null 2>&1
docker images --format '{{.Repository}}:{{.Tag}}' | grep -E "^$P-" | xargs -r docker rmi -f >/dev/null 2>&1
for i in alpine:latest debian:12 debian:bookworm-slim ubuntu:24.04 fedora:latest rust:1-bookworm; do docker rmi "$i" >/dev/null 2>&1 || true; done
docker builder prune -f >/dev/null 2>&1
echo "cleaned"
