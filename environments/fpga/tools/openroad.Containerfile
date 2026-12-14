FROM docker.io/openroad/orfs@sha256:b4e9e4fcc2a7a995c4d69d8264de2ca6234aa369ccc97a56df55c30d7b8d001f
LABEL org.cuprum.tool="openroad" org.cuprum.category="fpga_rtl" org.cuprum.source="official_upstream_oci"

# Official OpenROAD Project OCI image (zero pip/npm).
ENV PATH="/OpenROAD-flow-scripts/tools/install/OpenROAD/bin:/OpenROAD-flow-scripts/tools/install/yosys/bin:$PATH"
WORKDIR /workspace
