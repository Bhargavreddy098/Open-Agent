# Digest-pinned Debian sandbox toolchain for OpenAgent bash execution.
# Build: docker build -f apps/sidecar/src/sandbox/toolchain.Dockerfile -t openagent-sandbox-toolchain .
# The runtime image is referenced by @sha256 digest only (see backend.ts).
FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash \
        ca-certificates \
        coreutils \
        curl \
        gawk \
        git \
        jq \
        nodejs \
        python3 \
        ripgrep \
        sed \
        unzip \
    && rm -rf /var/lib/apt/lists/*

RUN curl -fsSL https://bun.sh/install | BUN_INSTALL=/usr/local bash \
    && chmod 755 /usr/local/bin/bun

RUN groupadd --gid 1000 openagent \
    && useradd --uid 1000 --gid 1000 --create-home --shell /bin/bash openagent

USER 1000:1000
WORKDIR /workspace
CMD ["/bin/sh", "-c", "while true; do sleep 60; done"]
