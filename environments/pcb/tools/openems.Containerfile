FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="openems" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="1b1ef4ef3a149293364669c0e7a1e6a2f1c259fbf0f3a35b008bd852dd04df16" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=v0.37.0
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake git libhdf5-dev libvtk9-dev libcgal-dev libtinyxml-dev libboost-all-dev zlib1g-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && git clone --depth 1 --branch "${TOOL_VERSION}" --recursive https://github.com/thliebig/openEMS-Project.git /tmp/openems-src \
    && cd /tmp/openems-src \
    && ./update_openEMS.sh /opt/openEMS --disable-GUI --skip-dep-check \
    && ln -sf /opt/openEMS/bin/openEMS /usr/local/bin/openEMS \
    && ln -sf /opt/openEMS/bin/nf2ff /usr/local/bin/nf2ff \
    && rm -rf /tmp/openems-src

ENV PATH="/opt/openEMS/bin:$PATH"
ENV LD_LIBRARY_PATH="/opt/openEMS/lib"
WORKDIR /workspace
