FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="llama_cpp" org.cuprum.category="ai_ml"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="a179122a53c803d548f098571f33dcf1ee1565aa37d5920582d8d498c24202b9" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=b13267
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake ninja-build curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/ggml-org/llama.cpp/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/llama.tar.gz \
    && mkdir -p /tmp/llama-src /tmp/llama-build \
    && tar -xzf /tmp/llama.tar.gz -C /tmp/llama-src --strip-components=1 \
    && cmake -S /tmp/llama-src -B /tmp/llama-build -G Ninja \
       -DCMAKE_BUILD_TYPE=Release \
       -DLLAMA_BUILD_TESTS=OFF \
       -DLLAMA_BUILD_EXAMPLES=ON \
       -DLLAMA_CURL=OFF \
       -DCMAKE_INSTALL_PREFIX=/usr/local \
    && cmake --build /tmp/llama-build --target llama-cli -j"$(nproc)" \
    && install -m 0755 /tmp/llama-build/bin/llama-cli /usr/local/bin/llama-cli \
    && find /tmp/llama-build/bin -maxdepth 1 -type f -o -type l | grep -E 'lib.*\.so' | xargs -I{} cp -P {} /usr/local/lib/ \
    && ldconfig \
    && rm -rf /tmp/llama.tar.gz /tmp/llama-src /tmp/llama-build

WORKDIR /workspace
