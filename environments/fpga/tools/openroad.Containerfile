FROM docker.io/openroad/orfs@sha256:b4e9e4fcc2a7a995c4d69d8264de2ca6234aa369ccc97a56df55c30d7b8d001f
LABEL org.cuprum.tool="openroad" org.cuprum.category="fpga_rtl" org.cuprum.source="official_upstream_oci"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="80191ee77af104988cd3319d7497d1a25d009593fc6dafbc015d7eb124d81910" org.cuprum.pod_buildable="true"

# Official OpenROAD Project OCI image (zero pip/npm).
ENV PATH="/OpenROAD-flow-scripts/tools/install/OpenROAD/bin:/OpenROAD-flow-scripts/tools/install/yosys/bin:$PATH"
WORKDIR /workspace
