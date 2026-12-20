FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="cace" org.cuprum.category="ic_design"

ARG TOOL_VERSION=2.13.0
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/ic_design-cace
ENV PATH="/opt/cuprum/venvs/ic_design-cace/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-venv python3-tk libgl1 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/cuprum/venvs/ic_design-cace \
    && /opt/cuprum/venvs/ic_design-cace/bin/pip install --no-cache-dir "cace==${TOOL_VERSION}"

WORKDIR /workspace
