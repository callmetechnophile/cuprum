FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="grafana" org.cuprum.category="infrastructure_devops"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="a21bf7aa1f1cb1ae13402a0b514ce81507b6bb1314995fe09b21db0e2a6a7853" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=13.4.0
ARG GRAFANA_BUILD=47910217634
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) DEB_ARCH="amd64" ;; \
      arm64) DEB_ARCH="arm64" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for grafana" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl adduser libfontconfig1 musl ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && DEB_NAME="grafana_${TOOL_VERSION}_${GRAFANA_BUILD}_linux_${DEB_ARCH}.deb" \
    && curl -fsSL "https://dl.grafana.com/grafana/release/${TOOL_VERSION}/${DEB_NAME}" -o "/tmp/${DEB_NAME}" \
    && curl -fsSL "https://dl.grafana.com/grafana/release/${TOOL_VERSION}/${DEB_NAME}.sha256" -o /tmp/grafana.sha256 \
    && echo "$(awk '{print $1}' /tmp/grafana.sha256)  /tmp/${DEB_NAME}" | sha256sum -c - \
    && dpkg -i "/tmp/${DEB_NAME}" \
    && rm -f "/tmp/${DEB_NAME}" /tmp/grafana.sha256

WORKDIR /workspace
