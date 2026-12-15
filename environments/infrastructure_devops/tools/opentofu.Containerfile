FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="opentofu" org.cuprum.category="infrastructure_devops"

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
