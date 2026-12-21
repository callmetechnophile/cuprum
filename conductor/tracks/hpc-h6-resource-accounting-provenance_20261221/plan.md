# Plan: PR #18 (H6) — Resource Accounting and Execution Provenance

- [x] **0. Baseline & Branch Alignment**
  - Merge H5 (`PR #17`, `a4270ae`) into `main`.
  - Recreate `hpc/h6-resource-accounting-provenance-v2` cleanly onto `main` preserving `docs/implementation/hpc/h6-resource-accounting-provenance-v2.md`.

- [x] **1. Implement `hpc-control-plane::accounting` Ledger & Bounded Sample Ring**
  - Add `core/rust/crates/hpc-control-plane/src/accounting.rs` (backed by controller SQLite `WAL` + `PRAGMA foreign_keys = ON`) implementing:
    - Transactional tables: `hpc_workloads`, `hpc_scheduler_jobs`, `hpc_allocations`, `hpc_execution_attempts`, `hpc_artifacts`, `hpc_provenance_records`, and bounded `hpc_resource_samples` (enforcing `MAX_RESOURCE_SAMPLES_PER_SCOPE` eviction so SQLite is never an unbounded TSDB).
    - Strict `ResourceView` joiner ensuring `requested`, `scheduler_allocated`, `observed_used`, `reserved`, and `available` stay typed and separated with automatic `Unknown` (`None`) and `Stale` (`age > threshold`) preservation.
    - External metrics sink exporter (`Prometheus` OpenMetrics format + NDJSON telemetry sink).
    - Full provenance persistence + query API across retries (attempt #1 failed, attempt #2 succeeded) and controller restarts (PBS job ID, assigned vnodes, immutable image digest, tool ID/version, source revision, and SHA-256 artifact hashes).

- [x] **2. Add H6 Integration Tests & Adversarial Verification**
  - Add `core/rust/crates/hpc-control-plane/tests/h6_accounting_provenance_tests.rs` verifying:
    - No conflation between requested, scheduler-allocated, observed-used, reserved, and available resources.
    - Unknown/stale preservation (no `0` coercion on missing/stale probes).
    - Bounded SQLite sample cap (`N` max rows after inserting `N + 50` samples) + Prometheus OpenMetrics sink export.
    - Multi-retry provenance preservation across controller DB restart (`pbs_job_id`, `assigned_vnodes`, `image_digest`, `tool_version`, `source_revision`, `artifact_sha256`).

- [x] **3. Wire CLI (`cuprum hpc accounting` & `cuprum hpc provenance`) & Documentation**
  - Expose read-only inspection subcommands `cuprum hpc accounting --db <path> [--node <uuid>] [--json]` and `cuprum hpc provenance --db <path> [--workload <uuid>] [--json]` in `cuprum-cli`.
  - Document data separation, bounded retention, external metrics sink, and operational limits in `docs/architecture/hpc-accounting-provenance.md`.

- [x] **4. Add Python Verification, Update PR #18 & Verify CI**
  - Add `tests/test_hpc_h6_accounting.py` validating accounting/provenance CLI queries against `hpc-persistence-entities.schema.json`.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest`.
  - Retarget PR `#18` to `main`, mark ready, commit & push `hpc/h6-resource-accounting-provenance-v2`, and verify GitHub CI passes before moving to PR `#19` (`H7`).
