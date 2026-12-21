FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="opentofu" org.cuprum.category="infrastructure_devops"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="26ea03cb6a3ce5e9f0e0af70cae17f8d32b8af4f41590f58af772b2c863ea3cc" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=1.13.11
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) TOFU_ARCH="amd64" ;; \
      arm64) TOFU_ARCH="arm64" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for opentofu" >&2; exit 1 ;; \
    esac \
    && DEB_FILE="tofu_${TOOL_VERSION}_${TOFU_ARCH}.deb" \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/opentofu/opentofu/releases/download/v${TOOL_VERSION}/${DEB_FILE}" -o "/tmp/${DEB_FILE}" \
    && curl -fsSL "https://github.com/opentofu/opentofu/releases/download/v${TOOL_VERSION}/tofu_${TOOL_VERSION}_SHA256SUMS" -o /tmp/SHA256SUMS \
    && (cd /tmp && grep "${DEB_FILE}$" SHA256SUMS | sha256sum -c -) \
    && dpkg -i "/tmp/${DEB_FILE}" \
    && rm -f "/tmp/${DEB_FILE}" /tmp/SHA256SUMS

WORKDIR /workspace
