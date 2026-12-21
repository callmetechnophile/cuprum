# ADR-009: OpenPBS Authoritative Scheduler Boundary & Per-User Identity Preservation

- **Status:** Accepted (H0 Baseline)
- **Date:** 2026-12-21
- **Context:** [docs/architecture/hpc-control-plane.md](../architecture/hpc-control-plane.md) Section 4 & Section 14

## Decision

OpenPBS is the sole authoritative batch scheduler for v1 HPC deployments (Slurm and HTCondor remain deferred adapters behind the same `SchedulerAdapter` trait contract).

1. **Scheduler Authority:**
   - OpenPBS owns queueing, priority, fair-share, partition/queue routing, vnode allocation, and scheduler-enforced resource limits.
   - Cuprum must never reserve CPU/GPU/memory outside scheduler control, report `requested` resources as `scheduler_allocated` prior to scheduler confirmation, or kill processes independently of authorized scheduler cancellation (`qdel`).
2. **Per-User Identity & Opaque Job IDs:**
   - All job submissions (`qsub`) preserve the authenticated submitting user's site identity; shared privileged service accounts for job submission are forbidden.
   - External OpenPBS job identifiers are preserved as opaque strings (`SchedulerJobId`) alongside stable Cuprum UUID primary keys (`workload_id`, `job_record_id`).
3. **Safe Command Interface & Ambiguous-Submit Reconciliation:**
   - OpenPBS CLI commands (`qsub`, `qstat`, `qdel`, `pbsnodes`, `qmgr`) must be invoked exclusively via safe process argument vectors (zero shell string interpolation) preferring structured JSON/machine-readable output where supported.
   - Every submission persists a durable `SubmissionIdempotencyKey` (`submission_intent`) before dispatch so timeouts trigger reconciliation queries against `qstat` rather than blind duplicate submissions.
4. **Rootless Podman Inside Allocations:**
   - Container execution (`rootless Podman`) happens strictly inside an OpenPBS allocation as the submitting user, using digest-pinned `@sha256:` images, explicit mounts, `--network=none` default, `--cap-drop=ALL`, and resource limits strictly `<=` scheduler-allocated quantities. Silent fallback to rootful Podman or Docker is forbidden.

## Consequences

- Prevents split-brain scheduling or privilege escalation across multi-user cluster workloads.
- Guarantees normalized job state (`11` states) never loses raw OpenPBS states or regresses terminal outcomes without explicit correction audit records.
