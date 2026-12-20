FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
LABEL org.cuprum.tool="freertos" org.cuprum.category="embedded_firmware"

ARG TOOL_VERSION=V11.3.3
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc g++ gcc-arm-none-eabi cmake ninja-build make curl tar gzip ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /opt/freertos-kernel \
    && curl -fsSL "https://github.com/FreeRTOS/FreeRTOS-Kernel/archive/refs/tags/${TOOL_VERSION}.tar.gz" -o /tmp/freertos.tar.gz \
    && tar -xzf /tmp/freertos.tar.gz -C /opt/freertos-kernel --strip-components=1 \
    && mkdir -p /opt/freertos \
    && ln -s /opt/freertos-kernel /opt/freertos/FreeRTOS-Kernel \
    && rm -f /tmp/freertos.tar.gz

ENV FREERTOS_KERNEL_PATH=/opt/freertos-kernel
WORKDIR /workspace
