# H2 — OpenPBS single-host adapter and lab

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Implement the first OpenPBS adapter against a pinned release on an isolated single-host lab. Use safe argument vectors for qsub, qstat, qdel, pbsnodes and qmgr. Preserve the submitting user's identity and opaque PBS job IDs.

## Scope

Acceptance: capability/version detection; submit/query/cancel/reconcile; version-pinned parser fixtures; queued/running/terminal state mapping; timeout and ambiguous-submit recovery; scheduler restart recovery; no custom scheduler and no shared privileged submission identity. Include reproducible lab setup and integration tests.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

Depends on H1 being reviewed and merged.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
