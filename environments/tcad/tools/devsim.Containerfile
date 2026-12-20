FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="devsim" org.cuprum.category="semiconductor_tcad"

ARG TOOL_VERSION=2.13.1
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/semiconductor_tcad-devsim
ENV PATH="/opt/cuprum/venvs/semiconductor_tcad-devsim/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-venv libopenblas-dev libgomp1 libstdc++6 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/cuprum/venvs/semiconductor_tcad-devsim \
    && /opt/cuprum/venvs/semiconductor_tcad-devsim/bin/pip install --no-cache-dir "devsim==${TOOL_VERSION}"

WORKDIR /workspace
