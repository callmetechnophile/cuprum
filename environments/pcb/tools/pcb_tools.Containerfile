FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="pcb_tools" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="121690a9aa4b4c982d2a28a4b2d13be46435d75ce503e5a83d1813345174a357" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=0.1.6
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/pcb_cad-pcb_tools
ENV PATH="/opt/cuprum/venvs/pcb_cad-pcb_tools/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-venv ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/cuprum/venvs/pcb_cad-pcb_tools \
    && /opt/cuprum/venvs/pcb_cad-pcb_tools/bin/pip install --no-cache-dir "pcb-tools==${TOOL_VERSION}"

WORKDIR /workspace
