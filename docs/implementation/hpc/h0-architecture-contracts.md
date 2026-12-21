# H0 — Architecture contracts and threat model

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Define the Rust domain contracts, OpenPBS adapter boundary, controller/agent protocol, cluster manifest, persistence model and security threat model. Deliver ADRs and versioned schemas only; do not implement distributed runtime behavior in this PR.

## Scope

Acceptance: reviewed ADRs; typed workload/resource/state contracts; protocol and manifest schemas; explicit identity/enrollment and trust boundaries; migration strategy; threat model covering credential handling, replay, privilege escalation, controller/agent compromise and scheduler authority. Tests: schema validation and compatibility fixtures. Out of scope: controller, agents, scheduler execution, MCP and installer.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

None. This establishes the contracts for all later milestones.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
