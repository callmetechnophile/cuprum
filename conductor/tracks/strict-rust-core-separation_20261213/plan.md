# Implementation Plan: Strict Rust Core / Python External API Adapter Separation

> **Gate**: Awaiting explicit user confirmation before modifying any application code files.

## Phase 1 — Expand Rust Core Ownership (`environment-engine`, `container-manager`, `workload-analyzer`, `cuprum-core`)

1. **`core/rust/crates/environment-engine/src/lib.rs`**
   - Implement native Rust `host_diagnostics()` (OS/Windows/Debian release, CPU arch, real disk space, WSL2 registry/CLI probe, Podman/Buildah/Skopeo/Git availability, valid vs WindowsApps Python interpreter detection, `uv` version + `uv.toml` TOML validation using `toml` crate) and `discover_cuprum_home()` (`CUPRUM_HOME`, `git rev-parse`, parent walk).
2. **`core/rust/crates/container-manager/src/lib.rs`**
   - Add `render_storage_conf(install_root: &Path) -> Result<String, ContainerError>` using `storage.conf.template` rules cleanly in Rust.
3. **`core/rust/crates/workload-analyzer/src/lib.rs`**
   - Add `measure_directory_mb(path: &Path) -> Option<f64>` and wire project size measurement into `CuprumEngine::analyze_and_route` when `project_path` is provided.
4. **`core/rust/crates/cuprum-core/src/projects.rs` & `migrations.rs` (`CURRENT_SCHEMA_VERSION = 3`)**
   - Add `projects` & `project_tools` SQLite tables in schema migration v3 (with automatic pre-migration backup).
   - Implement `create_project`, `list_projects`, `get_project`, `associate_project_tool`.
5. **`core/rust/crates/cuprum-core/src/provision.rs`**
   - Implement non-destructive Rust provisioning & WSL2/Debian dependency orchestration (`Command::new` arg arrays for `wsl.exe` inspect/run & Debian `apt-get` / `storage.conf` checks).
6. **`core/rust/crates/cuprum-core/src/drive.rs`**
   - Absorb `drive_sync_entries` & `drive_sync_checkpoints` into `DriveControlStore` (`cuprum_drive.sqlite`), replacing Python `sync_db.py`.

## Phase 2 — Rust -> Python External Adapter Bridge & Protocol (`cuprum-core/src/external_adapter.rs`)

7. **`core/rust/crates/cuprum-core/src/external_adapter.rs`**
   - Define versioned `ExternalAdapterRequest` / `ExternalAdapterResponse` (`protocol_version = "1.0"`).
   - Implement `ExternalAdapterBridge` trait (`SubprocessPythonAdapter` spawning `python3 adapters/external_adapter.py` with `stdin`/`stdout` single-request NDJSON + timeout handling, plus `MockExternalAdapter` for deterministic tests).
   - Implement Rust-controlled 8-step dispatch (`execute_external_drive_op`, `execute_external_colab_op`) with idempotent-only retry policy (`max_retries` on read/upload/status only; zero automatic retry on non-idempotent `colab_execute_script` / `colab_execute_notebook`), response schema validation, SQLite state persistence, redacted `activity_events`, and graceful offline error (`EXTERNAL_ADAPTER_UNAVAILABLE`) leaving local operations unaffected.

## Phase 3 — Authoritative Rust `ipc-server` RPCs & New `cuprum-cli` Crate

8. **`core/rust/crates/ipc-server/src/lib.rs`**
   - Expose new Rust RPCs: `doctor`, `discover_workspace`, `project_create`, `project_list`, `project_get`, `provision_plan`, `adapter_drive_op`, `adapter_colab_op`.
9. **`core/rust/crates/cuprum-cli/` (new crate producing `cuprum` binary)**
   - Build full Rust CLI (`clap` or lightweight arg parser) owning every `cuprum` command (`health`, `doctor`, `env`, `storage`, `category`, `query`, `resolve`, `analyze`, `route` with interactive terminal confirmation prompt, `run`, `cancel`, `config`, `tools`, `containers`, `projects`, `session`, `backup`, `restore`, `shutdown`, `provision`, `drive`, `colab`) communicating directly with `cuprumd` over `/run/cuprum/cuprum.sock` (Debian/WSL2) or Named Pipe (Windows dev/tests).
10. **Update `launcher/cuprum.ps1` & `installer/provision-debian13.sh`**
    - Compile & install both `cuprum` and `cuprumd` Rust binaries to `/usr/local/bin/` and `D:\Electronics\bin\`.
    - Update `launcher/cuprum.ps1` to execute `/usr/local/bin/cuprum` directly instead of `python -m cli.main`.

## Phase 4 — Strip Python to External API Adapter Only

11. **Convert/Create `adapters/external_adapter.py`**
    - Versioned JSON stdin->stdout / worker entrypoint dispatched exclusively by Rust (`google_oauth_*`, `google_drive_*`, `google_colab_*`), containing zero SQLite, zero Podman, zero registry, zero CLI commands, zero project file management.
12. **Remove / Retire Non-Permitted Python Modules**
    - Remove `interfaces/python/cuprum_api/diagnostics.py`, `workspace.py`, `sync_db.py`, `registry_client.py`, `storage_client.py`, `job_client.py`, `router_client.py`, `client.py`, `interfaces/python/cli/main.py`, `adapters/podman/podman_adapter.py`, `workloads/analyzers/footprint_analyzer.py`, `workloads/workflows/staged_workflow.py` (or verify whether any non-external test references remain and migrate every single test to test Rust `cuprum-cli` / `cuprum-core` / `external_adapter.py`!).
    - Update `interfaces/python/pyproject.toml` to remove the `cuprum` Python CLI script entry point so Python no longer claims CLI ownership, retaining only `google_oauth` + `google_drive_v3` + `colab_cli_adapter` + `external_adapter` response translators!

## Phase 5 — Documentation & Verification

13. **Update Architecture Docs** (`docs/architecture/overview.md`, `component-boundaries.md`, `data-flow.md`, `ipc-protocol.md`, `google-drive-integration.md`, `compute-orchestration.md`, `migration-plan.md`, `conductor/tracks/architecture-redesign_20261213/spec.md`) to reflect Rust CLI + Rust->Python External Adapter architecture unambiguously.
14. **Full Verification Suite**:
    - Rust `cargo test --workspace` on Windows & Debian 13 WSL2 (testing Rust host diagnostics, project management, schema v3 migration pre-backup, Rust->Python JSON bridge, idempotent vs non-idempotent retry policy, `cuprum-cli` end-to-end commands, and Rust operating cleanly with Python adapter disabled/missing).
    - Rebuild & deploy `cuprum` & `cuprumd` inside Debian 13 WSL2 + `cuprum.ps1` verification.
    - Python adapter test suite (`pytest`) verifying OAuth2 PKCE, Drive v3 ID-preserving ops, public-link guard, Colab CLI versioned adapter, `external_adapter.py` JSON contract, and zero forbidden local modules/imports.
    - Clean commit & push to `origin/main`.

### Handoff Summary
- Spec files prepared in `conductor/tracks/strict-rust-core-separation_20261213/`.
- Target implementation is self-contained inside `core/rust/crates/`, `adapters/`, `interfaces/python/`, `launcher/cuprum.ps1`, `installer/provision-debian13.sh`, `tests/`, and `docs/architecture/`.
