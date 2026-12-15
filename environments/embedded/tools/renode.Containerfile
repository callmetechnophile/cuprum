FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="renode" org.cuprum.category="embedded_firmware"

ARG TOOL_VERSION=1.17.1
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for renode portable release" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl tar gzip libicu76 libstdc++6 zlib1g ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && VER_TAG="$(printf '%s' "${TOOL_VERSION}" | sed 's/^v//')" \
    && curl -fsSL "https://github.com/renode/renode/releases/download/v${VER_TAG}/renode-${VER_TAG}.linux-portable.tar.gz" -o /tmp/renode.tar.gz \
    && mkdir -p /opt/renode \
    && tar -xzf /tmp/renode.tar.gz -C /opt/renode --strip-components=1 \
    && ln -sf /opt/renode/renode /usr/local/bin/renode \
    && rm -f /tmp/renode.tar.gz

WORKDIR /workspace
