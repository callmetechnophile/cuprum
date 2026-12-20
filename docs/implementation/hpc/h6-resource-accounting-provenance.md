# H6 — Resource accounting and execution provenance

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Integrate workload requests, PBS-confirmed allocations, observed resource usage and available capacity as separate typed values. Add durable samples with source/quality/timestamps and complete scheduler/runtime/artifact provenance.

## Scope

Acceptance: no requested/allocated/observed conflation; unknown and stale states preserved; PBS job ID, allocated nodes, image digest, tool version, source revision and artifact hashes persist across retries/restarts; metrics storage is not implemented as an unbounded SQLite time-series table.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

Depends on H5 being reviewed and merged.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
