# H3 — Multi-node OpenPBS cluster qualification

**Type:** Draft implementation request  
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`  
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Extend the single-host lab to a control/server host and at least two execution hosts. Configure and verify MOM registration, queues, vnode resources, host authorization and accounting through supported OpenPBS mechanisms.

## Scope

Acceptance: multi-node PBS jobs run on scheduler-selected nodes; node/service restart and node-loss reconciliation; scheduler remains authoritative; no Cuprum-side placement or resource reservation. Include disposable lab topology, integration tests and failure evidence.

## Engineering constraints

- OpenPBS remains authoritative for job placement, queueing and allocation.
- Preserve the existing Linux workstation and local daemon behavior.
- Do not introduce a custom batch scheduler, privileged container fallback, unrestricted shell access or bare-metal provisioning.
- Keep x86_64/ARM64 and Linux distribution support capability-based and evidence-backed.
- Fail closed when a required security or runtime prerequisite is not met.

## Dependencies

Depends on H2 being reviewed and merged.

## Definition of done

- Implementation and tests meet the acceptance criteria above.
- Documentation describes supported versions, failure behavior and operational limits.
- CI is green; integration tests are reproducible and do not require production cluster credentials.
- No unrelated refactors or deferred features are included.

## Non-goals

- Replacing OpenPBS or changing scheduler policy.
- Claiming production readiness from a lab-only demonstration.
- Implementing later milestones in this PR.
