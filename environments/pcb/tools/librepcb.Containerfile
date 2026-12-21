FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="librepcb" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="58ad3bda6df5a1102466014725634f4f4a18cdd207add194892a59edbe1fbc6b" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=2.1.1
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) LIBREPCB_ARCH="x86_64" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for LibrePCB Linux binary release" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl tar gzip xvfb xauth libfontconfig1 libgl1 libglib2.0-0 libegl1 libxkbcommon0 libdbus-1-3 libgpg-error0 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://download.librepcb.org/releases/${TOOL_VERSION}/librepcb-${TOOL_VERSION}-linux-${LIBREPCB_ARCH}.tar.gz" -o /tmp/librepcb.tar.gz \
    && mkdir -p /opt/librepcb \
    && tar -xzf /tmp/librepcb.tar.gz -C /opt/librepcb --strip-components=1 \
    && ln -sf /opt/librepcb/bin/librepcb /usr/local/bin/librepcb \
    && printf '#!/bin/sh\nif [ -z "${DISPLAY:-}" ]; then exec xvfb-run -a /opt/librepcb/bin/librepcb-cli "$@"; else exec /opt/librepcb/bin/librepcb-cli "$@"; fi\n' > /usr/local/bin/librepcb-cli \
    && chmod 0755 /usr/local/bin/librepcb-cli \
    && rm -f /tmp/librepcb.tar.gz

WORKDIR /workspace
