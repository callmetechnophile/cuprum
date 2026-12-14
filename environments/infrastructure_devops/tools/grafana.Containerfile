FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="grafana" org.cuprum.category="infrastructure_devops"

ARG TOOL_VERSION=13.4.0
ARG GRAFANA_BUILD=47910217634
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl adduser libfontconfig1 musl ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && DEB_NAME="grafana_${TOOL_VERSION}_${GRAFANA_BUILD}_linux_amd64.deb" \
    && curl -fsSL "https://dl.grafana.com/grafana/release/${TOOL_VERSION}/${DEB_NAME}" -o "/tmp/${DEB_NAME}" \
    && curl -fsSL "https://dl.grafana.com/grafana/release/${TOOL_VERSION}/${DEB_NAME}.sha256" -o /tmp/grafana.sha256 \
    && echo "$(awk '{print $1}' /tmp/grafana.sha256)  /tmp/${DEB_NAME}" | sha256sum -c - \
    && dpkg -i "/tmp/${DEB_NAME}" \
    && rm -f "/tmp/${DEB_NAME}" /tmp/grafana.sha256

WORKDIR /workspace
