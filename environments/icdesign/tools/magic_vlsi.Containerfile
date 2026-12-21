FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="magic_vlsi" org.cuprum.category="ic_design"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="38ebb464f713ae5e26463efd57ad4b46ee04df54c0b50945b34cbcafdc4d7d37" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=8.3.715
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential m4 csh python3 tcl-dev tk-dev libx11-dev libglu1-mesa-dev mesa-common-dev libcairo2-dev zlib1g-dev curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/RTimothyEdwards/magic/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/magic.tar.gz \
    && mkdir -p /tmp/magic-src \
    && tar -xzf /tmp/magic.tar.gz -C /tmp/magic-src --strip-components=1 \
    && cd /tmp/magic-src \
    && ./configure --prefix=/usr/local \
    && make -j"$(nproc)" \
    && make install \
    && rm -rf /tmp/magic.tar.gz /tmp/magic-src

WORKDIR /workspace
