FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="qucs_s" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="3aca9bd9330b5f99329e2870de29834fe05247f18aff9919beeedaed052d2a9f" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=26.2.0
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) QUCS_ARCH="x86_64" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for Qucs-S AppImage release" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl ngspice libgl1 libopengl0 libegl1 libxkbcommon0 libfontconfig1 libdbus-1-3 libglib2.0-0 libgpg-error0 xvfb xauth libx11-xcb1 libxcb-icccm4 libxcb-image0 libxcb-keysyms1 libxcb-render-util0 libxcb-shape0 libxcb-xinerama0 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && IMG="Qucs-S-${TOOL_VERSION}-linux-${QUCS_ARCH}.AppImage" \
    && curl -fsSL "https://github.com/ra3xdh/qucs_s/releases/download/${TOOL_VERSION}/${IMG}" -o "/tmp/${IMG}" \
    && curl -fsSL "https://github.com/ra3xdh/qucs_s/releases/download/${TOOL_VERSION}/hashes.sha256" -o /tmp/hashes.sha256 \
    && sed 's/\*//' /tmp/hashes.sha256 > /tmp/hashes.clean \
    && (cd /tmp && grep "${IMG}$" hashes.clean | sha256sum -c -) \
    && chmod +x "/tmp/${IMG}" \
    && (cd /opt && "/tmp/${IMG}" --appimage-extract && mv /opt/squashfs-root /opt/qucs-s) \
    && printf '#!/bin/sh\nif [ -z "${DISPLAY:-}" ]; then exec xvfb-run -a /opt/qucs-s/AppRun "$@"; else exec /opt/qucs-s/AppRun "$@"; fi\n' > /usr/local/bin/qucs-s \
    && chmod 0755 /usr/local/bin/qucs-s \
    && rm -f "/tmp/${IMG}" /tmp/hashes.sha256 /tmp/hashes.clean

WORKDIR /workspace
