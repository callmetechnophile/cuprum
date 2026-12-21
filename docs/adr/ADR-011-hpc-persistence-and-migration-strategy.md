# ADR-011: HPC Persistence Entities, Migration Strategy & Bounded Telemetry Separation

- **Status:** Accepted (H0 Baseline)
- **Date:** 2026-12-21
- **Context:** [docs/architecture/hpc-control-plane.md](../architecture/hpc-control-plane.md) Section 3.5, Section 6.3 & Section 8

## Decision

1. **Authoritative Local-Storage Transactional DB:**
   - Initial single-controller deployments use durable transactional SQLite stored strictly on **controller-local storage** (never placed on shared NFS/Lustre/GPFS mounts to avoid lock corruption) with WAL mode, `PRAGMA foreign_keys = ON`, schema version tracking, and backup/rollback semantics.
2. **Twelve Core Entities (`cluster_id`-Scoped):**
   - `Cluster`, `Node`, `AgentIdentity`, `NodeCapability`, `ResourceSample`, `Workload`, `SchedulerJob`, `Allocation`, `ExecutionAttempt`, `Artifact`, `ProvenanceRecord`, and `AuditEvent`.
   - External scheduler IDs (`pbs_job_id`) are stored as opaque strings alongside stable UUID primary keys.
3. **Bounded Telemetry vs Transactional DB Separation:**
   - High-frequency telemetry (`ResourceSample`) must not grow unbounded inside the transactional workload database.
   - The controller persistence boundary enforces explicit sample retention/compaction (`max_samples_per_node`, `retention_window_hours`) and defines an export interface for an external metrics backend rather than turning SQLite into an unbounded time-series store.
4. **PostgreSQL HA Migration Path:**
   - Multi-controller HA is explicitly deferred until PostgreSQL backend support + explicit leader/lease semantics are implemented (detailed in [hpc-persistence-migration.md](../architecture/hpc-persistence-migration.md)).

## Consequences

- Clean schema continuity between H0 contracts, H5 controller/agent persistence, H6 resource/provenance integration, and future multi-controller HA.
