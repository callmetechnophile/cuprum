# P1.7 Execution Observability Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Primary Files:**
  - [telemetry-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/telemetry-engine/src/lib.rs)
  - [result-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/result-manager/src/lib.rs)
  - [cuprum-core/src/migrations.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/migrations.rs) (`CURRENT_SCHEMA_VERSION = 12`)
  - [cuprum-core/src/sessions.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/sessions.rs)
  - [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs)

---

## Implemented Observability Pipeline

1. **SQLite Schema v12 Tables (`cuprum_state.sqlite`):**
   - `execution_traces`: 9-stage `ExecutionStage` (`submitted`, `dependency_resolution`, `architecture_preflight`, `provisioning`, `container_start`, `execution`, `artifact_collection`, `completion`, `failure`) keyed by `job_id` + `execution_id` with duration timestamps.
   - `execution_logs`: structured stdout/stderr log records (`stream`, `level`, `message`, `tool_id`) passed through secret redaction so bearer/API tokens never persist in SQLite.
   - `execution_metrics`: real measured run durations (`run_duration_ms`), queue wait (`queue_wait_ms`), stdout/stderr byte counts, artifact counts, total artifact byte sizes (`measured: true`), and exit codes (no synthetic duration estimates).
2. **SHA-256 Artifact Collection (`result-manager`):**
   - `compute_file_sha256` + `collect_directory_artifacts` deterministically inventory every produced artifact with byte sizes and SHA-256 hashes.
3. **Bounded Retention Pruning:**
   - Configurable retention caps (`retention_max_logs: 50000`, `retention_max_traces: 50000`) prune aged telemetry DB rows safely without deleting user project workspace artifacts.

---

## Verification Evidence

| Check | Result | Observed Evidence |
|---|---|---|
| `telemetry-engine` & `result-manager` Tests | **PASS** (`2/2`, `1/1`) | `p1_7_execution_stage_roundtrip`, `records_structured_events`, `records_provenance_without_overwriting_estimates` |
| `cuprum-core::tests::p1_7_observability_redacts_secrets_hashes_artifacts_and_prunes_safely` | **PASS** | Verifies secret redaction in `execution_logs`, SHA-256 artifact collection, and DB pruning while leaving project files untouched |
| **Live 20-Job Run Telemetry Aggregation** | **PASS** | `observability_summary`: `succeeded_runs=20`, `failed_runs=0`, `total_traces=140` (`7` spans x `20` runs), `total_logs=378`, `total_metrics=20`, `cuprum_state.sqlite=446464 B` |
| **Secret Leak Self-Audit** | **PASS** | Inspecting `cuprum_cli status`/`doctor` and job log outputs confirms structured redaction and non-exposure of credentials |
