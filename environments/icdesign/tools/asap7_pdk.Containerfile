FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="asap7_pdk" org.cuprum.category="ic_design"

ARG TOOL_VERSION=main
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    git ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && git clone --depth 1 https://github.com/The-OpenROAD-Project/asap7.git /opt/pdks/asap7 \
    && git -C /opt/pdks/asap7 submodule update --init --depth 1 asap7_pdk_r1p7 asap7sc7p5t_28

ENV ASAP7_PDK_DIR=/opt/pdks/asap7
WORKDIR /workspace
