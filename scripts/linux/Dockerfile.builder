# Linux x86_64 build/verification image (run with --platform linux/amd64).
FROM rust:1-bookworm
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
      libgtk-3-dev libssl-dev libxdo-dev patchelf rpm file curl ca-certificates xz-utils git \
      xvfb xauth desktop-file-utils squashfs-tools python3 binutils dpkg-dev \
    && curl -fsSL https://nodejs.org/dist/v22.14.0/node-v22.14.0-linux-x64.tar.xz | tar -xJ -C /usr/local --strip-components=1 \
    && rm -rf /var/lib/apt/lists/*
