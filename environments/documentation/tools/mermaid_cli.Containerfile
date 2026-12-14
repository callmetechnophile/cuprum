FROM ghcr.io/mermaid-js/mermaid-cli/mermaid-cli@sha256:18938e53497376d524e04b1fc0bf7b6d61a491ce9ff7032bb2855d57155acb10
LABEL org.cuprum.tool="mermaid_cli" org.cuprum.category="documentation_data" org.cuprum.source="official_upstream_oci"

# Official Mermaid CLI container image (v12.0.0/12.0.1) — avoids Node 20 conflict & eliminates Node npm packaging.
ENTRYPOINT []
ENV PATH="/home/mermaidcli/node_modules/.bin:$PATH"
ENV PUPPETEER_CONFIG=/puppeteer-config.json
WORKDIR /workspace
