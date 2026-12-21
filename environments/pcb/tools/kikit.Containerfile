FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="kikit" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="da148d4a98c3b9868adaebbcc6feb955d4089ca39d322641028af7fd7ca958ad" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=1.8.1
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/pcb_cad-kikit
ENV PATH="/opt/cuprum/venvs/pcb_cad-kikit/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    kicad python3 python3-venv python3-tk ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv --system-site-packages /opt/cuprum/venvs/pcb_cad-kikit \
    && /opt/cuprum/venvs/pcb_cad-kikit/bin/pip install --no-cache-dir "kikit==${TOOL_VERSION}"

WORKDIR /workspace
