# Specification: Schema-Driven Tool Requirements Table, Pod Generation & Automated Schema-to-Requirements Sync

## 1. Objective

Create a single authoritative, JSON-Schema-driven source of truth for all **137 canonical Cuprum tools** covering:
1. A complete **137-tool Markdown reference table** documenting every tool's **running requirements (all dependencies with exact/constrained versions)**, **installation conditions**, **measured sizes**, and **repository link**.
2. A formal **JSON Schema Draft 2020-12** (`registry/schema/tool-pod-spec.schema.json`, integrated with `tool-registry.schema.json` and `tool.schema.json`) plus validated catalog manifest (`registry/catalog/tool-pods.json`).
3. **Schema-driven Pod construction**: rootless Podman/Buildah `Containerfile`s and `ContainerManager` / `PodmanToolProvisioner` pod builds & preflight checks derived directly from the JSON Schema + catalog instead of drifting hand-edited pod specs.
4. **Update automation triggered by schema updates**: when the JSON schema or upstream catalog changes, automation detects schema/version drift, updates tool requirements (runtime requirement versions, installation conditions, sizes, dependency graph, generated `Containerfile`s, and tool requirements table), flags stale pods for rebuild, and validates everything cleanly.

## 2. Requirements

### R1. Complete Running Requirements, Sizes, Versions & Repo Links (All 137 Tools)
- Probe the remaining **12 Debian 13 APT tools** currently missing `latest_stable` (`ngspice`, `iverilog`, `verilator`, `yosys`, `arm_gnu_toolchain`, `gnu_octave`, `z3`, `gcc`, `clang_llvm`, `cmake`, `ninja`, `git`) and measure real package download/installed/container sizes in ephemeral rootless Debian 13 containers (`0` persistent images/host installs left behind).
- For every tool (`137` canonical tools), capture real, non-fabricated:
  - **Running requirements with versions**: container base OS + pinned digest + `libc` + architectures; versioned `apt_packages`, isolated `<TOOL_CATEGORY>-<TOOL_NAME>` `venv` Python packages, `conda_packages`, `tool_dependencies`, `system_libraries`, and runtime hardware/kernel capabilities (`cpu_cores`, `ram_mb`, `gpu_required`, `gpu_backend`, `gui_required`, `hardware_access`, `required_kernel_capabilities`).
  - **Installation conditions**: `method`, isolation strategy (`per_tool_pod`, `category_pod`, `venv_in_pod`, `external_manual`), `preconditions`, `license`, `redistribution_allowed`, `editions`, `install_command`, `update_command`, `verification_command`, and explicit blocker details for the 3 honest blockers (`openvaf`, `saleae_logic`, `apache_tvm`).
  - **Sizes**: real measured `download_mb`, `installed_mb`, `container_image_mb`, `dependency_overhead_mb`, and `estimate_confidence` (`high`/`medium`/`unknown`) from ephemeral `apt-cache` / `dpkg-query` / `buildah` / `podman image inspect` measurements (leaving blocked/proprietary/unbuilt metrics `null`/`unknown` rather than guessing).
  - **Repository link**: canonical upstream `repository` URL (plus `official_website` / `documentation` / `package_source`), ensuring even non-Git upstream tools (`arm_gnu_toolchain`, `saleae_logic`, `make`, `sqlite`, `texlive`, `python_sci_stack`) expose unambiguous source URLs.
- Generate a readable, complete **137-tool Markdown table** at `docs/tool-library/tool-requirements-table.md` linked from `README.md`.

### R2. Formal JSON Schema & Pod Manifest (`tool-pod-spec.schema.json` + `tool-pods.json`)
- Author `registry/schema/tool-pod-spec.schema.json` (JSON Schema Draft 2020-12) modeling:
  - `schema_version`, `schema_sha256`, `generated_at`
  - Per-tool record: `tool_id`, `name`, `category`, `repo_link`, `version`, `running_requirements` (`runtime_requirements` array of `{name, kind, version_constraint, resolved_version}`, `base_os`, `libc`, `architectures`, `hardware`), `installation_conditions`, `size`, and `pod_spec` (`image_ref`, `containerfile_path`, `base_image`, `apt_packages`, `venv_spec`, `conda_packages`, `system_libraries`, `env`, `volumes`, `security_profile`, `pod_spec_sha256`).
- Extend `registry/schema/tool-registry.schema.json` and `tool.schema.json` compatibly (`runtime_requirements`, `installation_conditions`, `pod_spec` metadata) without breaking existing Rust/Python deserializers (`#[serde(default)]`).
- Validate `registry/catalog/tool-pods.json`, `registry/data/electronics-tools.json`, and `registry/catalog/tools.json` in `registry/validation/validate_registry.py`.

### R3. Pods Built From the Schema
- Implement `registry/validation/generate_pods_from_schema.py` (with `--check` verification mode and deterministic generation mode) to render schema-driven `Containerfile`s (`environments/<category>/Containerfile` and `environments/<category>/tools/<tool>.Containerfile`) stamped with `LABEL org.cuprum.schema_sha256="..."` and `LABEL org.cuprum.pod_spec_sha256="..."`, driven directly by `tool-pods.json` / `tool-pod-spec.schema.json`.
- Update Rust crates (`registry-engine`, `tool-library`, `container-manager`) so:
  - `CatalogToolRecord` / `ToolRecord` load and validate schema-backed `runtime_requirements`, `installation_conditions`, `size`, and `pod_spec`.
  - `ContainerManager` & `PodmanToolProvisioner` enforce `installation_conditions` (blocking `redistribution_allowed == false` or unmet hardware/arch conditions), check `size` disk headroom preflight when measured, validate generated `Containerfile`s against `schema_sha256` / `pod_spec_sha256` drift, and launch pods with the schema's security/runtime settings (`--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` unless authorized).

### R4. Update Automation on Schema Updates
- Implement end-to-end **Schema-Update Automation** (`registry/validation/sync_schema_updates.py` + Rust CLI `cuprum schema status` / `cuprum schema sync` / `cuprum update --from-schema` + GitHub Actions workflow `.github/workflows/schema-update-automation.yml`):
  - **Trigger 1 (Local/Daemon/CI Schema Change):** Detects whenever `registry/schema/*.json` or `registry/data/*` / `build_registry_data.py` changes (`schema_sha256` mismatch against `tool-pods.json`, `Containerfile`s, or SQLite installed pod state).
  - **Trigger 2 (Scheduled / Manual Sync):** Periodically or via `workflow_dispatch` / `cuprum schema sync`, checks schema validity, refreshes tool version/size/dependency requirements from authoritative metadata (`version-discovery-engine` / Debian APT cache / registry definitions), updates `tool-pods.json`, `electronics-tools.json`, `tools.json`, `dependencies/tool-dependencies.yaml`, `Containerfile`s, and `docs/tool-library/tool-requirements-table.md`, and flags any locally installed Podman images whose `pod_spec_sha256` or `schema_sha256` is now stale (`schema_update_available` / `pod_rebuild_required`).
  - **Safety:** Never silently rebuilds/mutates active pods or host packages without authorization; automated CI checks run `--check` on PRs and only open/update validated artifacts cleanly with zero secrets/PII.

## 3. Acceptance Criteria
1. All **137 tools** appear in `docs/tool-library/tool-requirements-table.md` with versioned running requirements, installation conditions, honest measured sizes (or `null`/`unknown` where blocked), and repo links.
2. `registry/schema/tool-pod-spec.schema.json` passes Draft 2020-12 check and validates `registry/catalog/tool-pods.json` (`137/137` tools).
3. Pod `Containerfile`s and `ContainerManager` / `PodmanToolProvisioner` consume and verify schema-derived pod specs (`--check` passes zero drift; Rust unit/integration tests verify schema-driven pod spec loading, condition enforcement, and schema-drift detection).
4. Schema-update automation (`sync_schema_updates.py`, `cuprum schema sync`, and `.github/workflows/schema-update-automation.yml`) passes automated tests simulating a schema update propagating into updated tool requirements and stale-pod detection.
5. `validate_registry.py`, `pytest -ra`, `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test --workspace` all pass, with `0` persistent Podman images/containers left on the host.
