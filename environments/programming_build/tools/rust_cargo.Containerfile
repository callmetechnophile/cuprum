FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="rust_cargo" org.cuprum.category="programming_build"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="99805c918631bb6a88ef8a0f0df0075a0ee884b85ae55cde5ee07f7e1c6a2653" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=stable
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
ENV RUSTUP_HOME=/opt/rustup
ENV CARGO_HOME=/opt/cargo
ENV PATH="/opt/cargo/bin:$PATH"
RUN case "${TARGETARCH}" in \
      amd64) RUST_TRIPLE="x86_64-unknown-linux-gnu" ;; \
      arm64) RUST_TRIPLE="aarch64-unknown-linux-gnu" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for rustup" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl gcc libc6-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://static.rust-lang.org/rustup/dist/${RUST_TRIPLE}/rustup-init" -o /tmp/rustup-init \
    && curl -fsSL "https://static.rust-lang.org/rustup/dist/${RUST_TRIPLE}/rustup-init.sha256" -o /tmp/rustup-init.sha256 \
    && echo "$(awk '{print $1}' /tmp/rustup-init.sha256)  /tmp/rustup-init" | sha256sum -c - \
    && chmod +x /tmp/rustup-init \
    && /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain "${TOOL_VERSION}" \
    && rm -f /tmp/rustup-init /tmp/rustup-init.sha256

WORKDIR /workspace
