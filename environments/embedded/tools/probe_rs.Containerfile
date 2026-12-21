FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="probe_rs" org.cuprum.category="embedded_firmware"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="ad69feba71cb31659d8e212b533e4181386be21de5224881a1d36293d25c00fa" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=v0.32.0
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) ARCHIVE="probe-rs-tools-x86_64-unknown-linux-gnu.tar.xz" ;; \
      arm64) ARCHIVE="probe-rs-tools-aarch64-unknown-linux-gnu.tar.xz" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for probe-rs" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl xz-utils libudev1 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/probe-rs/probe-rs/releases/download/${TOOL_VERSION}/${ARCHIVE}" -o "/tmp/${ARCHIVE}" \
    && curl -fsSL "https://github.com/probe-rs/probe-rs/releases/download/${TOOL_VERSION}/${ARCHIVE}.sha256" -o /tmp/probe.sha256 \
    && echo "$(awk '{print $1}' /tmp/probe.sha256)  /tmp/${ARCHIVE}" | sha256sum -c - \
    && mkdir -p /opt/probe-rs \
    && tar -xJf "/tmp/${ARCHIVE}" -C /opt/probe-rs --strip-components=1 \
    && ln -sf /opt/probe-rs/probe-rs /usr/local/bin/probe-rs \
    && ln -sf /opt/probe-rs/cargo-flash /usr/local/bin/cargo-flash \
    && ln -sf /opt/probe-rs/cargo-embed /usr/local/bin/cargo-embed \
    && rm -f "/tmp/${ARCHIVE}" /tmp/probe.sha256

WORKDIR /workspace
