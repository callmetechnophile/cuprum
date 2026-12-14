FROM ghcr.io/zephyrproject-rtos/ci@sha256:8d1eb4e9d20d68f7c542260ab0ba198f17508a3667f46f63b2cca20d0785c189
LABEL org.cuprum.tool="zephyr_rtos" org.cuprum.category="embedded_firmware" org.cuprum.source="official_upstream_oci"

# Official Zephyr Project CI OCI image (pre-built Zephyr SDK + west without PyPI pip).
WORKDIR /workspace
