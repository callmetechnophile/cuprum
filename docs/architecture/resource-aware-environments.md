# Resource-Aware Project Environments & OpenPBS Authority (`M7`)

- Implemented in `cuprum-core::resource_env` with SQLite Schema **v20** (`project_resource_environments`, `resource_allocations`, `resource_telemetry_snapshots`, `resource_audit_events`).
- **Five-State Resource Model:** Strictly distinguishes `requested`, `scheduler_allocated`, `observed_used`, `reserved`, and `available` via `hpc_contracts::ResourceView`, preserving `ResourceQuality::Unknown` instead of fabricating defaults, and rejecting stale telemetry past `max_telemetry_age_secs`.
- **OpenPBS Authority & Rootless Podman:** OpenPBS (`hpc_contracts::SchedulerAdapter` / `OpenPbsAdapter`) owns queueing and immutable allocations; live in-place resizing is rejected with guidance to queue or bind a new allocation. Containers enforce `RootlessPodmanJobPolicy` (`rootless = true`, `privileged = false`, `cap_drop_all = true`, `no_new_privileges = true`) with no rootful fallback.
- **Policy & Provenance:** Enforces M0 project membership, M1 quotas/mutation policy gates, M6 user ownership, M2 graph provenance, and clean container/orphan reconciliation.
