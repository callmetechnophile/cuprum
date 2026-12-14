FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="typst" org.cuprum.category="documentation_data"

ARG TOOL_VERSION=v0.15.1
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl xz-utils ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/typst/typst/releases/download/${TOOL_VERSION}/typst-x86_64-unknown-linux-musl.tar.xz" -o /tmp/typst.tar.xz \
    && mkdir -p /tmp/typst-extract \
    && tar -xJf /tmp/typst.tar.xz -C /tmp/typst-extract --strip-components=1 \
    && install -m 0755 /tmp/typst-extract/typst /usr/local/bin/typst \
    && rm -rf /tmp/typst.tar.xz /tmp/typst-extract

WORKDIR /workspace
