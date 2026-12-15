FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="symbiyosys" org.cuprum.category="fpga_rtl"

ARG TOOL_VERSION=v0.71
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    yosys yosys-abc z3 python3 python3-click make curl tar gzip ca-certificates bash \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/YosysHQ/sby/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/sby.tar.gz \
    && mkdir -p /tmp/sby-src \
    && tar -xzf /tmp/sby.tar.gz -C /tmp/sby-src --strip-components=1 \
    && make -C /tmp/sby-src install PREFIX=/usr/local \
    && rm -rf /tmp/sby.tar.gz /tmp/sby-src

WORKDIR /workspace
