# Spec: PR #29 (M7) — Resource-Aware Project Environments & OpenPBS Integration

## Source Specification
- [m7-resource-aware-execution.md](../../../docs/implementation/mutation/m7-resource-aware-execution.md)

## Requirements Summary
1. **Tool/Container Resource Requirement Declarations (Schema & Registry/Profile):**
   - Declare explicit `cpu_cores`, `memory_bytes`, `gpu_count`, `vram_bytes`, `storage_bytes`, `runtime_kind` (`rootless_podman`, `local_process`, `openpbs_allocation`), and optional `mpi_ranks` / `interconnect_required` requirements for project environments and tool launches.
   - Qualify GPU/VRAM and MPI/interconnect against host capability inventory (M4); default qualification target is CPU-only unless capabilities are verified.
2. **Five-State Separation (`Requested` / `Allocated` / `Observed` / `Available` / `Unknown`):**
   - Never collapse requested, scheduler-allocated, observed cgroup/host usage, available capacity, and unknown telemetry (`value: None, quality: Unknown`) — reuse `hpc-contracts::{ResourceVector, MeasuredResourceVector, MeasuredQuantity, ResourceQuality, ResourceView}`!
   - Reject stale telemetry explicitly (`stale_after_secs` check against `measured_at`) instead of treating stale numbers as healthy capacity.
3. **OpenPBS Authority & Non-Fabricated Allocation Resizing:**
   - Reconcile demand against host inventory (M4), active project allocations, and `scheduler-engine::openpbs` (`SchedulerAdapter` / `OpenPbsAdapter`).
   - OpenPBS remains authoritative for queueing, placement, and allocation sizing.
   - Explicitly forbid claiming in-place dynamic expansion of immutable OpenPBS allocations (`Err(ResourceExecutionError::ResizeUnsupported { ... })`): callers must queue a new allocation, attach to a separately approved allocation, or reject with a clear explanation.
4. **Rootless Podman-in-Allocation & M1 Quotas:**
   - Rootless Podman executes strictly as the submitting OS actor inside a valid approved allocation (`RootlessPodmanJobPolicy` / non-root `NetworkMode`, no rootful fallback).
   - Enforce M1 (`mutation_policy`) quotas (`max_cpu_cores`, `max_memory_bytes`, `max_gpu_count`, `max_concurrent_environments`) and policy gates before creating, queueing, expanding/replacing, or terminating project environments.
   - Bind ownership to immutable M6 `cuprum_user_id` / OS actor and M0 `project_id`, enforcing strict cross-user isolation.
   - Clean up owned containers and reconcile orphaned environments cleanly on session termination/cleanup.
5. **SQLite Schema v20 + Audit & M2 Graph Provenance:**
   - Bump `CURRENT_SCHEMA_VERSION = 20`: `project_resource_environments`, `resource_allocations`, `resource_telemetry_snapshots`, `resource_audit_events`.
   - Record M2 graph provenance edges/nodes for requested -> allocated -> observed resource transitions and audit events with secret redaction.
6. **IPC & CLI Integration:**
   - Add IPC operations (`env_resource_plan`, `env_open`, `env_resize_request`, `env_status`, `env_telemetry_record`, `env_cleanup`, `env_audit_list`).
   - Add CLI `cuprum env ...` (and `--project o <p> --env-open <tool>`) subcommands cleanly while preserving existing `cuprum --project`, `cuprum jobs`, `cuprum hpc`, and `cuprum --ssh` behavior.
