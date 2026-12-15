FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="verible" org.cuprum.category="fpga_rtl"

ARG TOOL_VERSION=v0.0-4318-g18044dc8
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
RUN case "${TARGETARCH}" in \
      amd64) VERIBLE_ARCH="x86_64" ;; \
      arm64) VERIBLE_ARCH="arm64" ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for verible static release" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://github.com/chipsalliance/verible/releases/download/${TOOL_VERSION}/verible-${TOOL_VERSION}-linux-static-${VERIBLE_ARCH}.tar.gz" -o /tmp/verible.tar.gz \
    && mkdir -p /opt/verible \
    && tar -xzf /tmp/verible.tar.gz -C /opt/verible --strip-components=1 \
    && rm -f /tmp/verible.tar.gz

ENV PATH="/opt/verible/bin:$PATH"
WORKDIR /workspace
