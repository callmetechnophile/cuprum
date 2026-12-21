# Plan: Schema-Driven Tool Requirements Table, Pod Generation & Update Automation

- [x] **1. Probe Remaining 12 APT Versions & Real Package/Pod Sizes (Ephemeral Rootless Debian 13)**
  - Run an ephemeral rootless Debian 13 (`debian:trixie-slim`) probe to capture exact `dpkg-query` versions for the 12 unpinned APT tools (`ngspice`, `iverilog`, `verilator`, `yosys`, `arm_gnu_toolchain`, `gnu_octave`, `z3`, `gcc`, `clang_llvm`, `cmake`, `ninja`, `git`) plus real Debian 13 APT `Download-Size` / `Installed-Size` and venv/Containerfile size measurements across all APT/venv/containerized tools.
  - Cleanly uninstall all ephemeral probe containers and Podman images immediately after probing (`podman system df` == `0` images / `0` containers).

- [x] **2. Author `tool-pod-spec.schema.json` & Extend Registry Schemas**
  - Create `registry/schema/tool-pod-spec.schema.json` (JSON Schema Draft 2020-12) capturing `running_requirements` (with explicit dependency versions), `installation_conditions`, `size`, `repo_link`, `pod_spec`, and `schema_sha256` / `pod_spec_sha256`.
  - Add backward-compatible fields (`runtime_requirements`, `installation_conditions`, `pod_spec`) to `registry/schema/tool-registry.schema.json` and `registry/schema/tool.schema.json`.
  - Update `registry/validation/build_registry_data.py`, `export_tool_catalog.py`, `generate_verification_report.py`, and `validate_registry.py` to populate, export, and strictly validate `registry/catalog/tool-pods.json` alongside `electronics-tools.json` and `tools.json`.

- [x] **3. Generate Complete 137-Tool Table & Schema-Driven Pod Definitions**
  - Create `registry/validation/generate_pods_from_schema.py` (with `--check` drift verification) to generate/reconcile `environments/<category>/Containerfile` and `environments/<category>/tools/<tool>.Containerfile` directly from `registry/catalog/tool-pods.json` stamped with `org.cuprum.schema_sha256` and `org.cuprum.pod_spec_sha256`.
  - Generate `docs/tool-library/tool-requirements-table.md` listing all 137 tools with versioned running requirements, installation conditions, measured sizes, and repo links, and update `README.md`, `reports/p1/tool-verification-matrix.md`, and `registry/reports/verification-report.json`.

- [x] **4. Integrate Schema-Driven Pods & Schema Update Automation into Rust & CI**
  - Update `registry-engine`, `tool-library`, `container-manager`, and `cuprum-core`/`cuprum-cli`:
    - Deserialize and enforce `runtime_requirements`, `installation_conditions`, `size`, and `pod_spec` during pod planning, preflight, and installation (`ContainerManager`, `PodmanToolProvisioner`).
    - Implement schema-update tracking (`schema_sha256`, `pod_spec_sha256` checks in SQLite / `cuprum schema status` / `cuprum schema sync`) so schema updates automatically update derived requirements and flag affected pods for controlled update/rebuild.
  - Create `registry/validation/sync_schema_updates.py` and `.github/workflows/schema-update-automation.yml` so changes to `registry/schema/**` or scheduled runs automatically re-validate the schema, update tool requirements/tables/pod manifests, detect drift, and run verification checks.

- [x] **5. Comprehensive Tests, Verification & Final Clean State**
  - Add Python unit/integration tests for `tool-pod-spec.schema.json`, `generate_pods_from_schema.py --check`, and `sync_schema_updates.py` (including an end-to-end test updating a schema requirement and verifying propagation to `tool-pods.json`, `Containerfile` metadata, and the requirements table).
  - Add Rust unit/integration tests for schema-driven pod spec resolution, installation condition & size preflight checks, and schema-hash drift -> stale-pod detection.
  - Run `validate_registry.py`, `generate_pods_from_schema.py --check`, `pytest -ra`, `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, PII scan, and confirm `podman system df` has `0` stale images/containers.
