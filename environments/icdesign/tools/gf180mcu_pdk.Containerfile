FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="gf180mcu_pdk" org.cuprum.category="ic_design"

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
