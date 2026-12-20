# H7 — MCP read-only interface and authorized mutations

**Type:** Draft implementation request
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Implement typed MCP inspection tools first, then workload estimate/validate/submit/cancel behind explicit authorization and policy controls. Separate read and mutation permissions; redact secrets and bound outputs.

## Acceptance criteria

Acceptance: at least two independent MCP clients pass read-only tests; mutation paths enforce identity, ACL, quota, approval, idempotency and audit; unauthorized/adversarial requests are rejected; no raw shell, root access or credential disclosure.

## Constraints

- OpenPBS remains authoritative for placement, queueing and allocation.
- Preserve existing workstation and local daemon behavior.
- Fail closed when security or runtime prerequisites are unmet.
- No custom scheduler, privileged Podman fallback, unrestricted shell or bare-metal provisioning.

## Dependencies

Stacked on hpc/h6-resource-accounting-provenance-v2; merge prerequisite milestones first.

## Definition of done

Implementation, tests, operational documentation and CI satisfy the acceptance criteria. This request document does not claim runtime capability is implemented.
