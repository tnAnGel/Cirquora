# syntax=docker/dockerfile:1
# Headless Cirquora daemon image.
# Builds `cirquora-daemon` (real Arti engine by default; pass `--engine mock` for a Tor-free smoke run)
# and the `cirquora` CLI, which the HEALTHCHECK uses to query the daemon over its IPC socket.

ARG RUST_VERSION=1
ARG DEBIAN_RELEASE=bookworm

FROM rust:${RUST_VERSION}-${DEBIAN_RELEASE} AS build
WORKDIR /src
# Copy manifests first for better layer caching, then sources.
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p cirquora-daemon -p cirquora-cli \
    && install -D target/release/cirquora-daemon /out/cirquora-daemon \
    && install -D target/release/cirquora /out/cirquora

FROM debian:${DEBIAN_RELEASE}-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 cirquora \
    && useradd --system --uid 10001 --gid cirquora --home-dir /var/lib/cirquora --shell /usr/sbin/nologin cirquora \
    && install -d -o cirquora -g cirquora -m 0700 /var/lib/cirquora /run/cirquora
COPY --from=build /out/cirquora-daemon /out/cirquora /usr/local/bin/
USER 10001:10001
WORKDIR /var/lib/cirquora
VOLUME ["/var/lib/cirquora"]
# Proxy endpoints listen on loopback by default, which is NOT reachable from outside the container.
# Publishing endpoint ports requires the explicit external-access opt-in with authentication.
ENV CIRQUORA_DATA_DIR=/var/lib/cirquora \
    CIRQUORA_SOCKET=/run/cirquora/cirquora.sock
HEALTHCHECK --interval=30s --timeout=10s --start-period=20s --retries=3 \
    CMD ["/usr/local/bin/cirquora", "--socket", "/run/cirquora/cirquora.sock", "--quiet", "status"]
ENTRYPOINT ["/usr/local/bin/cirquora-daemon"]
CMD ["--data-dir", "/var/lib/cirquora", "--socket", "/run/cirquora/cirquora.sock"]
