FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="devsim" org.cuprum.category="semiconductor_tcad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="4620203e4a31807907f003610df35218d1a593ae492bcf0a815941a09e51e91c" org.cuprum.pod_buildable="true"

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
