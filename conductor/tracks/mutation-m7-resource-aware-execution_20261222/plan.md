# Plan: PR #29 (M7) — Resource-Aware Project Environments & OpenPBS Integration

- [x] **0. Baseline & Branch Alignment**
  - Merged M6 (`PR #28`) into `main` (`08596b8`).
  - Re-anchored `mutation/m7-resource-aware-execution` onto `origin/main` while preserving `docs/implementation/mutation/m7-resource-aware-execution.md`.
  - Audited existing `hpc-contracts` (`ResourceView`, `MeasuredQuantity`, `SchedulerAdapter`, `RootlessPodmanJobPolicy`) and `scheduler-engine::openpbs` so M7 reuses them without duplication.

- [x] **1. Implement `cuprum-core::resource_env` & SQLite Schema v20**
  - Add workspace dependency `hpc-contracts = { path = "../hpc-contracts" }` to `core/rust/crates/cuprum-core/Cargo.toml` and update `Cargo.lock`.
  - Bump `CURRENT_SCHEMA_VERSION = 20` in `core/rust/crates/cuprum-core/src/migrations.rs`, adding `project_resource_environments`, `resource_allocations`, `resource_telemetry_snapshots`, and `resource_audit_events`.
  - Create `core/rust/crates/cuprum-core/src/resource_env.rs` implementing:
    - `ToolResourceRequirements` (`cpu_cores`, `memory_bytes`, `gpu_count`, `vram_bytes`, `storage_bytes`, `runtime_kind`, `mpi_ranks`, `interconnect_required`) + CPU-only default vs capability-qualified GPU/MPI admission checks against M4 inventory.
    - Preflight & reconciliation returning exact 5-state `ResourceView` (`requested`, `scheduler_allocated`, `observed_used`, `reserved`, `available`) plus explicit `Unknown` handling and stale-telemetry detection.
    - Authoritative OpenPBS allocation registration/queueing via `hpc_contracts::SchedulerAdapter` (`OpenPbsAdapter` / injectable mock adapter for deterministic unit/CI tests) + strict non-resizability enforcement (rejects live resize claims; requires queueing a new allocation or using a separately approved allocation).
    - Rootless Podman-in-allocation validation (rootless-only submitting user enforcement, no rootful fallback, M1 quota & capability gating, M0 project membership & M6 user isolation).
    - Container/environment cleanup and orphaned resource reconciliation + M2 graph provenance & append-only audit trail.
  - Export M7 types and add `CuprumEngine` M7 wrappers in `core/rust/crates/cuprum-core/src/lib.rs`.

- [x] **2. Wire IPC (`ipc-server`) & CLI (`cuprum env` / `--project o <p> --env-open`)**
  - Add IPC handlers in `core/rust/crates/ipc-server/src/lib.rs`: `env_resource_plan`, `env_open`, `env_resize_request`, `env_status`, `env_telemetry_record`, `env_cleanup`, `env_audit_list`, and map `CoreError::ResourceEnv` to `RESOURCE_ENV_ERROR`.
  - Add `EnvCliAction` & `parse_env_cli_args` in `core/rust/crates/cuprum-cli/src/lib.rs`, update `usage_text()`, wire cleanly in `run_cli` without breaking existing CLI flags, and add CLI parser unit tests.

- [x] **3. Add Comprehensive Tests & Documentation**
  - Add `core/rust/crates/cuprum-core/tests/m7_resource_env_tests.rs` covering:
    1. Resource requirement schema validation & admission preflight (including CPU-only vs unverified GPU/MPI denial).
    2. Five-state separation (`requested`, `scheduler_allocated`, `observed_used`, `available`, `unknown`) & stale telemetry rejection.
    3. Mocked `SchedulerAdapter` OpenPBS integration + rootless Podman-in-allocation policy verification (rejecting rootful requests).
    4. Insufficient capacity queueing vs scheduler rejection vs M1 quota enforcement.
    5. Live allocation resize rejection (no false resize claims; new queued/approved allocation flow).
    6. Cross-user environment isolation, session cleanup & orphan reconciliation, and M2 graph/audit provenance.
  - Add `tests/test_mutation_m7_resource_env.py` verifying compiled `cuprum` + `cuprumd` E2E behavior over real UDS IPC.
  - Create `docs/architecture/resource-aware-environments.md`.

- [x] **4. Verify Locally, Push & Complete PR #29**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `M0`–`M7` pytest suites in WSL Debian.
  - Scan staged diff for PII/secrets, commit & push `mutation/m7-resource-aware-execution`, mark PR `#29` ready, verify 15/15 GitHub CI passes, and squash-merge into `main` before moving to PR `#31`.
