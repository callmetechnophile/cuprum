FROM docker.io/openroad/orfs@sha256:b4e9e4fcc2a7a995c4d69d8264de2ca6234aa369ccc97a56df55c30d7b8d001f
LABEL org.cuprum.tool="openroad_flow_scripts" org.cuprum.category="ic_design" org.cuprum.source="official_upstream_oci"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="23a94cee953f25e8ccda101b78f1fb413343d0f770da79dd0dd730b0118cd0a4" org.cuprum.pod_buildable="true"

# Official OpenROAD-flow-scripts OCI image containing OpenROAD, Yosys, KLayout, and ORFS flow scripts.
ENV PATH="/OpenROAD-flow-scripts/tools/install/OpenROAD/bin:/OpenROAD-flow-scripts/tools/install/yosys/bin:$PATH"
ENV FLOW_HOME=/OpenROAD-flow-scripts/flow
WORKDIR /OpenROAD-flow-scripts/flow
