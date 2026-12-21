# Cuprum HPC Persistence Entities & Migration Strategy (H0)

**Status:** H0 Baseline Contract  
**Architecture Reference:** [docs/architecture/hpc-control-plane.md](../architecture/hpc-control-plane.md) Section 3.5, Section 6.3 & Section 8

---

## 1. Initial Persistence Engine & Storage Boundary

- **v1 Engine:** Durable transactional SQLite managed by the Cuprum controller on **controller-local block storage** (`WAL` journal mode, `PRAGMA foreign_keys = ON`, `PRAGMA synchronous = FULL` or `NORMAL` with strict transaction boundaries).
- **Mandatory Exclusion (Non-NFS):** Placing a controller SQLite database on NFS, Lustre, GPFS, or SMB shared storage is **strictly rejected** during preflight/bootstrap to prevent advisory-locking corruption across concurrent writers.
- **Node Agent Local Spool:** Each compute node agent keeps a small bounded local SQLite spool solely for disconnected telemetry buffering (`max_spool_bytes` / `max_spool_samples`). Agent local state is never authoritative over controller or OpenPBS state.

---

## 2. Canonical 12 Logical Entities

All cluster-scoped entities carry a stable UUID `cluster_id` and preserve external scheduler identifiers (`pbs_job_id`) strictly as opaque strings:

| Entity | Primary Key | Key Foreign Keys / Attributes | Authoritative Owner |
|---|---|---|---|
| `Cluster` | `cluster_id` (UUID) | `scheduler_type` (`openpbs`), `endpoint`, `identity_provider`, `policy_ref`, `manifest_sha256` | Cuprum Controller |
| `Node` | `node_id` (UUID) | `cluster_id`, `hostname` (non-PK metadata), `role`, `status`, `is_allocatable`, `last_heartbeat_at` | Controller + Agent + PBS |
| `AgentIdentity` | `agent_id` (UUID) | `cluster_id`, `node_id`, `cert_sha256`, `enrolled_at`, `expires_at`, `revoked_at`, `protocol_version` | Controller |
| `NodeCapability` | `capability_id` (UUID) | `cluster_id`, `node_id`, `architecture`, `cpu_topology`, `memory_bytes`, `gpus`, `storage_mounts`, `runtime_versions`, `collected_at` | Agent (read-only probe) |
| `ResourceSample` | `sample_id` (UUID) | `cluster_id`, `node_id`, `boot_id`, `sequence_number`, `measured_at`, `received_at`, `source`, `quality`, `metrics` | Agent / PBS telemetry |
| `Workload` | `workload_id` (UUID) | `cluster_id`, `project_id`, `submitting_user`, `tool_id`, `image_digest`, `requested_resources`, `submission_idempotency_key` | Controller |
| `SchedulerJob` | `job_record_id` (UUID) | `cluster_id`, `workload_id`, `pbs_job_id` (opaque), `raw_pbs_state`, `normalized_state`, `queue_name`, `reconciled_at` | OpenPBS (mapped by Controller) |
| `Allocation` | `allocation_id` (UUID) | `cluster_id`, `job_record_id`, `allocated_nodes`, `allocated_cpus`, `allocated_memory_bytes`, `allocated_gpus`, `walltime_secs`, `confirmed_at` | OpenPBS |
| `ExecutionAttempt` | `attempt_id` (UUID) | `cluster_id`, `job_record_id`, `attempt_number`, `node_id`, `runtime` (`rootless_podman`), `exit_code`, `started_at`, `finished_at` | Controller / PBS MOM |
| `Artifact` | `artifact_id` (UUID) | `cluster_id`, `workload_id`, `attempt_id`, `direction` (`input`\|`output`), `relative_path`, `sha256`, `size_bytes` | Controller / Workload |
| `ProvenanceRecord` | `provenance_id` (UUID) | `cluster_id`, `workload_id`, `job_record_id`, `attempt_id`, `tool_id`, `tool_version`, `image_digest`, `source_revision`, `pbs_job_id`, `artifact_hashes`, `recorded_at` | Controller |
| `AuditEvent` | `event_id` (UUID) | `cluster_id`, `actor`, `operation`, `target`, `approval_id`, `policy_decision`, `correlation_id`, `outcome`, `created_at` | Controller |

---

## 3. Bounded Telemetry & External Metrics Separation

- Transactional tables (`Workload`, `SchedulerJob`, `Allocation`, `ExecutionAttempt`, `ProvenanceRecord`, `AuditEvent`) must never store raw high-frequency CPU/RAM/GPU polling loops.
- `ResourceSample` is constrained by explicit retention policy (`retention_window_hours`, `max_samples_per_node`) with deterministic roll-off / compaction and an external metrics export boundary (`MetricsSink`) introduced cleanly before H6.

---

## 4. Migration Strategy (SQLite Versions -> PostgreSQL HA)

1. **Sequential Versioned SQLite Migrations (`hpc_schema_migrations`):**
   - Forward-only numbered DDL migrations starting from controller baseline `v1`, isolated from workstation `cuprum_state.sqlite` migrations (`schema v12`) unless explicitly bridged on shared workstation+client hosts.
   - Every migration verifies `PRAGMA integrity_check` and takes an automatic pre-migration snapshot (`VACUUM INTO`) on local storage before applying DDL.
   - Downgrade/rollback restores the pre-migration verified SQLite snapshot rather than attempting lossy reverse DDL.
2. **PostgreSQL HA Cutover Boundary (Post-v1 Multi-Controller):**
   - `hpc-contracts` defines persistence entity records strictly in backend-neutral Rust structs and JSON schemas (UUID primary keys, RFC 3339 timestamps, explicit `cluster_id`, no SQLite-only `rowid` assumptions in application IDs).
   - Migration to PostgreSQL adds explicit advisory/lease tables (`controller_leases`) for active leader election before allowing more than one controller replica against a cluster database.
