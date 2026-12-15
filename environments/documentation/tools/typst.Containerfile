FROM docker.io/library/alpine:3.21@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab
LABEL org.cuprum.tool="typst" org.cuprum.category="documentation_data" org.cuprum.base_distro="alpine" org.cuprum.libc="musl"

ARG TOOL_VERSION=v0.15.1
ARG TARGETARCH=amd64
RUN case "${TARGETARCH}" in \
      amd64) TYPST_TRIPLE="x86_64-unknown-linux-musl" ;; \
      arm64) TYPST_TRIPLE="aarch64-unknown-linux-musl" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for typst" >&2; exit 1 ;; \
    esac \
    && apk add --no-cache curl xz ca-certificates \
    && curl -fsSL "https://github.com/typst/typst/releases/download/${TOOL_VERSION}/typst-${TYPST_TRIPLE}.tar.xz" -o /tmp/typst.tar.xz \
    && mkdir -p /tmp/typst-extract \
    && tar -xJf /tmp/typst.tar.xz -C /tmp/typst-extract --strip-components=1 \
    && install -m 0755 /tmp/typst-extract/typst /usr/local/bin/typst \
    && rm -rf /tmp/typst.tar.xz /tmp/typst-extract

WORKDIR /workspace
