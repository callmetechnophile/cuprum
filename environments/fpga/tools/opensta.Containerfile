FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="opensta" org.cuprum.category="fpga_rtl"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="0d9927f8f95f1db9429845c256bc8e5fb7a0426352af5cc43546192833f02ea5" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=master
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake ninja-build autoconf automake libtool bison flex libfl-dev swig tcl-dev zlib1g-dev libeigen3-dev libspdlog-dev libfmt-dev libgtest-dev curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/The-OpenROAD-Project/cudd/archive/refs/heads/main.tar.gz" -o /tmp/cudd.tar.gz \
    && mkdir -p /tmp/cudd-src \
    && tar -xzf /tmp/cudd.tar.gz -C /tmp/cudd-src --strip-components=1 \
    && cd /tmp/cudd-src && ./configure --prefix=/usr/local && make -j"$(nproc)" && make install && ldconfig \
    && { curl -fsSL "https://github.com/The-OpenROAD-Project/OpenSTA/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/opensta.tar.gz || \
         curl -fsSL "https://github.com/The-OpenROAD-Project/OpenSTA/archive/refs/heads/${TOOL_VERSION}.tar.gz" -o /tmp/opensta.tar.gz; } \
    && mkdir -p /tmp/opensta-src /tmp/opensta-build \
    && tar -xzf /tmp/opensta.tar.gz -C /tmp/opensta-src --strip-components=1 \
    && cmake -S /tmp/opensta-src -B /tmp/opensta-build -G Ninja \
       -DCMAKE_BUILD_TYPE=Release \
       -DCUDD_DIR=/usr/local \
       -DCMAKE_INSTALL_PREFIX=/usr/local \
    && cmake --build /tmp/opensta-build -j"$(nproc)" \
    && cmake --install /tmp/opensta-build \
    && rm -rf /tmp/cudd.tar.gz /tmp/cudd-src /tmp/opensta.tar.gz /tmp/opensta-src /tmp/opensta-build

WORKDIR /workspace
