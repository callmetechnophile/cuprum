# Plan: PR #12 (H0) — Architecture Contracts, Schemas, ADRs & Threat Model

- [x] **0. Baseline & Branch Alignment**
  - Inspect `docs/implementation/hpc/h0-architecture-contracts.md`, `docs/architecture/hpc-control-plane.md`, and existing `docs/security/threat-model.md` / `core/rust/Cargo.toml`.
  - Re-create clean `hpc/h0-architecture-contracts` branch on top of `origin/main` (`b3c65ad`) preserving `docs/implementation/hpc/h0-architecture-contracts.md`.

- [x] **1. Author H0 ADRs, Threat Model & Persistence Migration Strategy**
  - Write `docs/adr/ADR-008-hpc-controller-node-agent-topology.md`, `ADR-009-openpbs-authoritative-scheduler.md`, `ADR-010-mtls-agent-identity-and-allowlisted-rpcs.md`, and `ADR-011-hpc-persistence-and-migration-strategy.md`.
  - Write `docs/security/hpc-threat-model.md` covering credential handling, replay protection, privilege escalation, controller/agent compromise, and scheduler authority.
  - Write `docs/architecture/hpc-persistence-migration.md` documenting cluster/node/workload SQLite schema boundaries (non-NFS constraint, bounded telemetry policy, SQLite -> PostgreSQL HA migration path).

- [x] **2. Author Versioned HPC JSON Schemas & Compatibility Fixtures**
  - Create Draft 2020-12 schemas under `registry/schema/hpc/`: `cluster-manifest.schema.json`, `hpc-workload.schema.json`, `controller-agent-protocol.schema.json`, and `hpc-persistence-entities.schema.json`.
  - Create valid and adversarial compatibility fixtures under `tests/fixtures/hpc/h0/`.

- [x] **3. Implement `hpc-contracts` Pure Rust Domain Crate**
  - Add `crates/hpc-contracts` to `core/rust/Cargo.toml` with pure domain types, resource separation (`Requested`, `SchedulerAllocated`, `ObservedUsed`, `Reserved`, `Available`, `Unknown`), normalized 11-state `HpcJobState` transitions, `SchedulerAdapter` trait contract, `hpc.v1` controller/agent protocol & allowlisted RPCs, `ClusterManifest`, `RootlessPodmanJobPolicy`, and persistence entity structs.
  - Add comprehensive Rust unit tests verifying fixture parity, state transitions, unknown-vs-zero invariants, replay/expiry checks, and fail-closed manifest/policy validation.

- [x] **4. Add Python Schema Tests, Validate Locally & Update PR #12 on GitHub**
  - Add `tests/test_hpc_h0_contracts.py` validating all Draft 2020-12 schemas against valid and adversarial fixtures and Rust compatibility invariants.
  - Update `conductor/tracks.md` and `plan.md` checkboxes.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest -ra tests/test_hpc_h0_contracts.py`.
  - Commit cleanly, push `hpc/h0-architecture-contracts` (`--force-with-lease`), retarget PR `#12` base to `main`, mark ready for review if checks should run, and inspect GitHub CI status.
