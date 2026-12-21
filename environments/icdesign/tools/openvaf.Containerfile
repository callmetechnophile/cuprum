FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="openvaf" org.cuprum.category="ic_design"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="80ccb4b5aebc2c5d195472b2643b3a577791e10957c2e900a96818430bb897e7" org.cuprum.pod_buildable="false"

ARG TOOL_VERSION=OpenVAF-v23.5.0
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
ENV RUSTUP_HOME=/opt/rustup
ENV CARGO_HOME=/opt/cargo
ENV PATH="/opt/cargo/bin:$PATH"
RUN case "${TARGETARCH}" in \
      amd64) RUST_TRIPLE="x86_64-unknown-linux-gnu" ;; \
      arm64) RUST_TRIPLE="aarch64-unknown-linux-gnu" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for rustup bootstrap" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    build-essential clang lld llvm-dev pkg-config curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://static.rust-lang.org/rustup/dist/${RUST_TRIPLE}/rustup-init" -o /tmp/rustup-init \
    && /bin/sh -c 'chmod +x /tmp/rustup-init && /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain 1.75.0 && rm -f /tmp/rustup-init' \
    && curl -fsSL "https://github.com/pascalkuthe/OpenVAF/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/openvaf.tar.gz \
    && mkdir -p /tmp/openvaf-src \
    && tar -xzf /tmp/openvaf.tar.gz -C /tmp/openvaf-src --strip-components=1 \
    && cd /tmp/openvaf-src \
    && cargo build --release --bin openvaf \
    && install -m 0755 target/release/openvaf /usr/local/bin/openvaf \
    && rm -rf /tmp/openvaf.tar.gz /tmp/openvaf-src

WORKDIR /workspace
