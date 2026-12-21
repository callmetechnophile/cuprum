FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="flatcam" org.cuprum.category="pcb_cad"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="868c93722b4035326320dc14a3081a185e6e23c868496b01712d811bab8131e8" org.cuprum.pod_buildable="true"

ARG TOOL_VERSION=Beta
ARG TARGETARCH=amd64
ENV DEBIAN_FRONTEND=noninteractive
ENV MAMBA_ROOT_PREFIX=/opt/cuprum/conda
RUN case "${TARGETARCH}" in \
      amd64) ;; \
      *) echo "Unsupported TARGETARCH=${TARGETARCH} for flatcam micromamba env" >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y --no-install-recommends \
    curl bzip2 xvfb xauth libgl1 libopengl0 libegl1 libxkbcommon0 libdbus-1-3 libfontconfig1 libxtst6 libxrender1 libxi6 tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL https://github.com/mamba-org/micromamba-releases/releases/download/2.10.0-0/micromamba-linux-64 -o /usr/local/bin/micromamba \
    && echo "443d1d661dae658b6759b11202ab3f914678e4a0fff571d27c0d574182d1b520  /usr/local/bin/micromamba" | sha256sum -c - \
    && chmod +x /usr/local/bin/micromamba \
    && micromamba create -y -n flatcam -c conda-forge \
       python=3.11 numpy=1.26 shapely=1.8 pyqt matplotlib rtree scipy svg.path vispy lxml simplejson reportlab rasterio ezdxf qrcode svglib gdal pyopengl dill kiwisolver cycler python-dateutil freetype-py fonttools pyserial ortools-python \
    && micromamba clean -a -y \
    && curl -fsSL "https://bitbucket.org/jpcgt/flatcam/get/${TOOL_VERSION}.tar.gz" -o /tmp/flatcam.tar.gz \
    && mkdir -p /opt/flatcam \
    && tar -xzf /tmp/flatcam.tar.gz -C /opt/flatcam --strip-components=1 \
    && rm -f /tmp/flatcam.tar.gz \
    && printf '#!/bin/sh\nexec env PYTHONPATH=/opt/flatcam /opt/cuprum/conda/envs/flatcam/bin/python /opt/flatcam/FlatCAM.py "$@"\n' > /usr/local/bin/flatcam \
    && chmod +x /usr/local/bin/flatcam

ENV QT_QPA_PLATFORM=offscreen
ENV PATH="/opt/cuprum/conda/envs/flatcam/bin:$PATH"
ENV PYTHONPATH="/opt/flatcam"

WORKDIR /workspace
