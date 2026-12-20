FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="litert" org.cuprum.category="ai_ml"

ARG TOOL_VERSION=2.5.0
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/ai_ml-litert
ENV PATH="/opt/cuprum/venvs/ai_ml-litert/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-venv libstdc++6 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/cuprum/venvs/ai_ml-litert \
    && /opt/cuprum/venvs/ai_ml-litert/bin/pip install --no-cache-dir "ai-edge-litert==${TOOL_VERSION}"

WORKDIR /workspace
