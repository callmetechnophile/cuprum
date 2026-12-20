# H1 — Host inventory and read-only preflight

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Implement read-only inventory and preflight for prepared Linux hosts before any cluster mutation. Cover OS/kernel/architecture, CPU, memory, storage, network, cgroups, OpenPBS and rootless Podman prerequisites. Preserve unknown/stale values explicitly.

## Scope

Acceptance: deterministic host inventory schema; x86_64 and ARM64 coverage where CI permits; fixture-backed supported Linux matrix; clear unsupported/missing prerequisite diagnostics; no host writes, package installation, service changes or privilege escalation. Tests cover missing commands, permission denial, stale data and unsupported host capabilities.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

Depends on H0 being reviewed and merged.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
