FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="openhtf" org.cuprum.category="instrumentation"

ARG TOOL_VERSION=1.6.3
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/instrumentation-openhtf
ENV PATH="/opt/cuprum/venvs/instrumentation-openhtf/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-venv ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/cuprum/venvs/instrumentation-openhtf \
    && /opt/cuprum/venvs/instrumentation-openhtf/bin/pip install --no-cache-dir "openhtf==${TOOL_VERSION}"

WORKDIR /workspace
