FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="k3s" org.cuprum.category="infrastructure_devops"

ARG TOOL_VERSION=v1.37.3+k3s1
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl ca-certificates iptables \
    && rm -rf /var/lib/apt/lists/* \
    && VER_ENC="$(printf '%s' "${TOOL_VERSION}" | sed 's/+/%2B/g')" \
    && curl -fsSL "https://github.com/k3s-io/k3s/releases/download/${VER_ENC}/k3s" -o /tmp/k3s \
    && curl -fsSL "https://github.com/k3s-io/k3s/releases/download/${VER_ENC}/sha256sum-amd64.txt" -o /tmp/sha256sum-amd64.txt \
    && (cd /tmp && grep "  k3s$" sha256sum-amd64.txt | sha256sum -c -) \
    && install -m 0755 /tmp/k3s /usr/local/bin/k3s \
    && ln -sf /usr/local/bin/k3s /usr/local/bin/kubectl \
    && rm -f /tmp/k3s /tmp/sha256sum-amd64.txt

WORKDIR /workspace
