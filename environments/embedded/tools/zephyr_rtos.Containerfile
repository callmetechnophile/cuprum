FROM ghcr.io/zephyrproject-rtos/ci@sha256:8d1eb4e9d20d68f7c542260ab0ba198f17508a3667f46f63b2cca20d0785c189
LABEL org.cuprum.tool="zephyr_rtos" org.cuprum.category="embedded_firmware" org.cuprum.source="official_upstream_oci"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="0e1dd33f2f25546ff01ea3956a1a6f99050be3227e8fafff42a67991a0ce3817" org.cuprum.pod_buildable="true"

# Official Zephyr Project CI OCI image (pre-built Zephyr SDK + west without PyPI pip).
WORKDIR /workspace
