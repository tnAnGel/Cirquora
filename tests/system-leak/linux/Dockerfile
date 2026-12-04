# Leak-lab image: the "machine under test" and the "internet" use the same image (different roles).
# cirquora-netd / cirquora-restore are built separately (see run.sh `build`) and copied into ./bin.
FROM debian:bookworm-slim
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      nftables iproute2 iputils-ping python3 tcpdump bind9-dnsutils util-linux procps \
      netcat-openbsd curl ca-certificates libc-bin conntrack \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -u 4711 -m cirquora \
    && useradd -u 4712 -m appuser \
    && useradd -u 4713 -m cirqctl
COPY bin/cirquora-netd bin/cirquora-restore /usr/local/bin/
COPY lib/ /lab/lib/
COPY cirquora-netd-reapply.service netd.json /lab/
WORKDIR /lab
CMD ["sleep", "infinity"]
