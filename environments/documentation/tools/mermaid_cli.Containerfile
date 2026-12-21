FROM ghcr.io/mermaid-js/mermaid-cli/mermaid-cli@sha256:18938e53497376d524e04b1fc0bf7b6d61a491ce9ff7032bb2855d57155acb10
LABEL org.cuprum.tool="mermaid_cli" org.cuprum.category="documentation_data" org.cuprum.source="official_upstream_oci"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="c615f60cc62925714bb3b6e70c7b1f225de357250a65cca73f76d62e9f501b1a" org.cuprum.pod_buildable="true"

# Official Mermaid CLI container image (v12.0.0/12.0.1) — avoids Node 20 conflict & eliminates Node npm packaging.
ENTRYPOINT []
ENV PATH="/home/mermaidcli/node_modules/.bin:$PATH"
ENV PUPPETEER_CONFIG=/puppeteer-config.json
WORKDIR /workspace
