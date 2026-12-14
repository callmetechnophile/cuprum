FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="netgen" org.cuprum.category="ic_design"

ARG TOOL_VERSION=1.5.336
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential m4 python3 tcl-dev tk-dev libx11-dev curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/RTimothyEdwards/netgen/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/netgen.tar.gz \
    && mkdir -p /tmp/netgen-src \
    && tar -xzf /tmp/netgen.tar.gz -C /tmp/netgen-src --strip-components=1 \
    && cd /tmp/netgen-src \
    && ./configure --prefix=/usr/local \
    && make -j"$(nproc)" \
    && make install \
    && rm -rf /tmp/netgen.tar.gz /tmp/netgen-src

WORKDIR /workspace
