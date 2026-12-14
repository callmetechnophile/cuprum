FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="elmer_fem" org.cuprum.category="semiconductor_tcad"

ARG TOOL_VERSION=release-26.2.1
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential gfortran cmake ninja-build libopenmpi-dev openmpi-bin libblas-dev liblapack-dev curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/ElmerCSC/elmerfem/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/elmer.tar.gz \
    && mkdir -p /tmp/elmer-src /tmp/elmer-build \
    && tar -xzf /tmp/elmer.tar.gz -C /tmp/elmer-src --strip-components=1 \
    && cmake -S /tmp/elmer-src -B /tmp/elmer-build -G Ninja \
       -DCMAKE_BUILD_TYPE=Release \
       -DWITH_MPI=ON \
       -DWITH_OpenMP=ON \
       -DWITH_ELMERGUI=OFF \
       -DCMAKE_INSTALL_PREFIX=/usr/local \
    && cmake --build /tmp/elmer-build -j"$(nproc)" \
    && cmake --install /tmp/elmer-build \
    && ldconfig \
    && rm -rf /tmp/elmer.tar.gz /tmp/elmer-src /tmp/elmer-build

WORKDIR /workspace
