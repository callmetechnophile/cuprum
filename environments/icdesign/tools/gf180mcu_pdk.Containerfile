FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="gf180mcu_pdk" org.cuprum.category="ic_design"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="8b74549c3d0fb2f11a8c0499af24e1d8e3a05392eda84f20cdffc30891a51489" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=f2e289da6753f26157a308c492cf990fdcd4932d
ENV DEBIAN_FRONTEND=noninteractive
ENV PDK_ROOT=/opt/pdks
ENV PDK=gf180mcuD
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl zstd tar ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /opt/pdks/gf180mcuD \
    && curl -fsSL "https://github.com/chipfoundry/volare/releases/expanded_assets/gf180mcu-${TOOL_VERSION}" -o /tmp/assets.html \
    && for archive in $(grep -oE '/chipfoundry/volare/releases/download/[^"]+\.tar\.zst' /tmp/assets.html | xargs -r basename -a | sort -u | head -n 5); do \
         curl -fsSL "https://github.com/chipfoundry/volare/releases/download/gf180mcu-${TOOL_VERSION}/${archive}" -o "/tmp/${archive}"; \
         tar --use-compress-program=zstd -xf "/tmp/${archive}" -C /opt/pdks/gf180mcuD; \
         rm -f "/tmp/${archive}"; \
       done \
    && rm -f /tmp/assets.html

WORKDIR /workspace
