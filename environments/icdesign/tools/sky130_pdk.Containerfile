FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="sky130_pdk" org.cuprum.category="ic_design"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="51c92465a4a1426162ff61766b9b4caa6c1f1a2300db3863301da85724ef1a47" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=fa87f8f4bbcc7255b6f0c0fb506960f531ae2392
ENV DEBIAN_FRONTEND=noninteractive
ENV PDK_ROOT=/opt/pdks
ENV PDK=sky130A
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl zstd tar ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /opt/pdks/sky130A \
    && for archive in common.tar.zst sky130_fd_pr.tar.zst sky130_fd_sc_hd.tar.zst sky130_fd_sc_hvl.tar.zst sky130_fd_io.tar.zst; do \
         curl -fsSL "https://github.com/chipfoundry/volare/releases/download/sky130-${TOOL_VERSION}/${archive}" -o "/tmp/${archive}"; \
         tar --use-compress-program=zstd -xf "/tmp/${archive}" -C /opt/pdks/sky130A; \
         rm -f "/tmp/${archive}"; \
       done

WORKDIR /workspace
