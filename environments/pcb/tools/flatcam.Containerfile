FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="flatcam" org.cuprum.category="pcb_cad"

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
    && echo "701f39c06f8e6a670a0e186c8479b9e5c0502a2f0cda6cef65d83bdd2875e8bd  /usr/local/bin/micromamba" | sha256sum -c - \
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
