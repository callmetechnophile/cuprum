FROM docker.io/espressif/idf@sha256:7a09f31a33e197944e2d4ea842340aaffded26bd7e093b0c4f811c7fbfabdd16
LABEL org.cuprum.tool="esp_idf" org.cuprum.category="embedded_firmware" org.cuprum.source="official_upstream_oci"
LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="b3116305cd03e5d2ebc6d792a1382dfded5ac27a28e8909f425845f4c34d6cd1" org.cuprum.pod_spec_sha256="f4ed5f8ebe4c2ac287c9400e399c0f2445ee494c5823f3665d058ee90c801a17" org.cuprum.pod_buildable="true"

# Official Espressif ESP-IDF upstream OCI image (uses upstream IDF SDK directly without PyPI pip).
RUN printf '#!/usr/bin/env bash\nset -e\nsource /opt/esp/idf/export.sh >/dev/null 2>&1\nexec idf.py "$@"\n' > /usr/local/bin/idf.py \
    && chmod +x /usr/local/bin/idf.py
ENTRYPOINT []
WORKDIR /workspace
