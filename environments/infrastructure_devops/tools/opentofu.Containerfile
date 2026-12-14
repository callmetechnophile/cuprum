FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="opentofu" org.cuprum.category="infrastructure_devops"

ARG TOOL_VERSION=1.13.11
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/opentofu/opentofu/releases/download/v${TOOL_VERSION}/tofu_${TOOL_VERSION}_amd64.deb" -o "/tmp/tofu_${TOOL_VERSION}_amd64.deb" \
    && curl -fsSL "https://github.com/opentofu/opentofu/releases/download/v${TOOL_VERSION}/tofu_${TOOL_VERSION}_SHA256SUMS" -o /tmp/SHA256SUMS \
    && (cd /tmp && grep "tofu_${TOOL_VERSION}_amd64.deb$" SHA256SUMS | sha256sum -c -) \
    && dpkg -i "/tmp/tofu_${TOOL_VERSION}_amd64.deb" \
    && rm -f "/tmp/tofu_${TOOL_VERSION}_amd64.deb" /tmp/SHA256SUMS

WORKDIR /workspace
