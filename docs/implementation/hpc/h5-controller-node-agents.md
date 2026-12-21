# H5 — Cuprum controller and node agents

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Implement the single-cluster controller and separate node-agent binary. Add mTLS enrollment, certificate rotation/revocation, heartbeats, inventory, bounded telemetry spool and idempotent command envelopes. Preserve local Unix-socket IPC unchanged.

## Scope

Acceptance: multiple agents authenticate and report inventory; disconnect/reconnect, certificate revocation, controller restart and node reboot tests; stale nodes are not reported as allocatable; running PBS jobs survive controller outage; no arbitrary command RPC.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

Depends on H4 being reviewed and merged.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
