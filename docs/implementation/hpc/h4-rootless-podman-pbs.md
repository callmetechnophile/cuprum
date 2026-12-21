# H4 — Rootless Podman execution inside PBS allocations

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Add a runtime adapter boundary and execute rootless Podman as the submitting user only from within an OpenPBS allocation. Enforce digest-pinned images, declared mounts, explicit network policy and PBS-bounded CPU/memory.

## Scope

Acceptance: multi-node CPU workload succeeds; user namespace/subordinate ID/cgroup/storage/network preflight; signal, walltime, cancellation and cleanup tests; PBS job/node/image/tool provenance; privileged containers and rootful fallback rejected. GPU, MPI and RDMA remain disabled unless separately qualified.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

Depends on H3 being reviewed and merged.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
