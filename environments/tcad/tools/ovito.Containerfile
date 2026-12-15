FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="ovito" org.cuprum.category="semiconductor_tcad"

ARG OVITO_PACKAGE=ovito-basic
ARG TOOL_VERSION=3.18.0
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
ENV MAMBA_ROOT_PREFIX=/opt/cuprum/conda
RUN case "${TARGETARCH}" in \
      amd64) ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for ovito conda package" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl bzip2 xvfb xauth libgl1 libopengl0 libegl1 libxkbcommon0 libdbus-1-3 libfontconfig1 libxtst6 libxrender1 libxi6 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL https://github.com/mamba-org/micromamba-releases/releases/download/2.10.0-0/micromamba-linux-64 -o /usr/local/bin/micromamba \
    && echo "701f39c06f8e6a670a0e186c8479b9e5c0502a2f0cda6cef65d83bdd2875e8bd  /usr/local/bin/micromamba" | sha256sum -c - \
    && chmod +x /usr/local/bin/micromamba \
    && micromamba create -y -n ovito -c https://conda.ovito.org -c conda-forge "${OVITO_PACKAGE}=${TOOL_VERSION}" \
    && micromamba clean -a -y

ENV QT_QPA_PLATFORM=offscreen
ENV PATH="/opt/cuprum/conda/envs/ovito/bin:$PATH"
WORKDIR /workspace
