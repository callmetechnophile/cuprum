FROM docker.io/library/alpine:3.21@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab
LABEL org.cuprum.tool="k3s" org.cuprum.category="infrastructure_devops" org.cuprum.base_distro="alpine" org.cuprum.libc="musl"

ARG TOOL_VERSION=v1.37.3+k3s1
ARG TARGETARCH=amd64
RUN case "${TARGETARCH}" in \
      amd64) K3S_BIN="k3s"; SHA_FILE="sha256sum-amd64.txt" ;; \
      arm64) K3S_BIN="k3s-arm64"; SHA_FILE="sha256sum-arm64.txt" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for k3s" >&2; exit 1 ;; \
    esac \
    && apk add --no-cache curl ca-certificates iptables \
    && VER_ENC="$(printf '%s' "${TOOL_VERSION}" | sed 's/+/%2B/g')" \
    && curl -fsSL "https://github.com/k3s-io/k3s/releases/download/${VER_ENC}/${K3S_BIN}" -o /tmp/k3s \
    && curl -fsSL "https://github.com/k3s-io/k3s/releases/download/${VER_ENC}/${SHA_FILE}" -o "/tmp/${SHA_FILE}" \
    && (cd /tmp && grep "  ${K3S_BIN}$" "${SHA_FILE}" | awk '{print $1 "  k3s"}' | sha256sum -c -) \
    && install -m 0755 /tmp/k3s /usr/local/bin/k3s \
    && ln -sf /usr/local/bin/k3s /usr/local/bin/kubectl \
    && rm -f /tmp/k3s "/tmp/${SHA_FILE}"

WORKDIR /workspace
