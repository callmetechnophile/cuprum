FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="gerbonara" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="b47185b65c4b2c74c47ae448ec2607d505424ca872dfaba0b126c11277bcbfa8" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=1.6.3
ENV DEBIAN_FRONTEND=noninteractive
ENV VIRTUAL_ENV=/opt/cuprum/venvs/pcb_cad-gerbonara
ENV PATH="/opt/cuprum/venvs/pcb_cad-gerbonara/bin:$PATH"

RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-venv ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/cuprum/venvs/pcb_cad-gerbonara \
    && /opt/cuprum/venvs/pcb_cad-gerbonara/bin/pip install --no-cache-dir "gerbonara==${TOOL_VERSION}"

WORKDIR /workspace
