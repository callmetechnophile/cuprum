# Specification: PR #12 (H0) — HPC Architecture Contracts, Schemas, ADRs & Threat Model

## 1. Objective
Prepare and complete PR `#12` (`hpc/h0-architecture-contracts` rebased onto `main` at `b3c65ad`, retargeted from merged `docs/hpc-control-plane-architecture` to `main`) delivering H0's pure domain contracts, OpenPBS adapter trait boundary, versioned controller/agent protocol, declarative cluster manifest & workload/persistence JSON Schemas (Draft 2020-12), ADRs, migration strategy, and HPC security threat model.

**Strictly out of scope for H0:** controller daemon, node-agent daemon, live `qsub`/`qstat`/`pbsnodes` execution, MCP server, and installer changes.

## 2. Deliverables

1. **Architecture Decision Records (`docs/adr/`):**
   - `ADR-008-hpc-controller-node-agent-topology.md`: Central controller + distributed unprivileged node agents over mTLS gRPC, separate from local workstation UDS IPC.
   - `ADR-009-openpbs-authoritative-scheduler.md`: OpenPBS authoritative placement/queueing/allocation, per-user identity preservation, and opaque PBS job IDs.
   - `ADR-010-mtls-agent-identity-and-allowlisted-rpcs.md`: Cryptographic per-node mTLS enrollment/rotation/revocation, bounded telemetry buffering, allowlisted RPC surface, fail-closed version negotiation, and replay protection.
   - `ADR-011-hpc-persistence-and-migration-strategy.md`: Stable UUID primary keys, bounded time-series separation, and SQLite -> PostgreSQL HA migration boundary.
2. **Typed Rust Contracts Crate (`core/rust/crates/hpc-contracts/`):**
   - Pure Rust domain models (`serde`, `thiserror`, `jiff`, `uuid`), validation logic, monotonic state machine, and pure trait boundaries (`SchedulerAdapter` / runtime execution policy contract) added to `core/rust/Cargo.toml`.
   - Zero conflation across `Requested`, `SchedulerAllocated`, `ObservedUsed`, `Reserved`, `Available`, and `Unknown` resource states.
   - Normalized 11-state `HpcJobState` machine preventing un-authorized terminal regression and requiring `SubmissionIdempotencyKey` on ambiguous submits.
   - Controller-agent `hpc.v1` protocol structs (`AgentIdentity`, `EnrollmentRequest`/`Response`, `Heartbeat`, `TelemetrySample`, `TelemetryBatch`, allowlisted `AgentCommandOperation`, `CommandEnvelope`, `VersionNegotiation`).
   - Declarative `ClusterManifest` & `RootlessPodmanJobPolicy` (digest-pinned image ref, explicit mounts, `--network=none` default, `--cap-drop=ALL`, non-privileged, PBS-bounded limits).
   - Persistence entity records matching `docs/architecture/hpc-control-plane.md` Section 8.
3. **Versioned JSON Schemas & Compatibility Fixtures (`registry/schema/hpc/`, `tests/fixtures/hpc/h0/`):**
   - `cluster-manifest.schema.json`
   - `hpc-workload.schema.json`
   - `controller-agent-protocol.schema.json`
   - `hpc-persistence-entities.schema.json`
   - Valid and adversarial compatibility JSON fixtures exercising schema constraints, fail-closed validation, unknown-vs-zero preservation, and cross-language Rust/Python serialization parity.
4. **HPC Security Threat Model & Persistence Migration Doc:**
   - `docs/security/hpc-threat-model.md`: Covers credential handling, replay prevention, privilege escalation, controller/agent compromise, and scheduler authority preservation.
   - `docs/architecture/hpc-persistence-migration.md`: Schema evolution, non-NFS SQLite constraint, backup/rollback semantics, and PostgreSQL HA cutover criteria.
5. **PR #12 Alignment & CI:**
   - Rebase `hpc/h0-architecture-contracts` cleanly onto `origin/main` (`b3c65ad`), retarget PR `#12` base to `main`, validate all Rust & Python checks, push branch, and confirm GitHub PR CI passes.

## 3. Acceptance Criteria
1. All 4 ADRs (`ADR-008`..`ADR-011`), `hpc-threat-model.md`, and `hpc-persistence-migration.md` exist and align with `docs/architecture/hpc-control-plane.md`.
2. `hpc-contracts` compiles cleanly under `cargo fmt --check`, `cargo clippy --all-targets --all-features --locked -- -D warnings`, and passes unit/contract tests with zero distributed runtime code.
3. All 4 Draft 2020-12 JSON schemas pass `Draft202012Validator.check_schema`, accept valid fixtures, reject adversarial fixtures, and match Rust serialization structs 1:1.
4. PR `#12` targets `main` cleanly (`MERGEABLE`), passes GitHub Actions CI, and existing workstation tests remain green.
