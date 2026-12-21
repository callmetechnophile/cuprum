# H8 — New-cluster bootstrap and deployment profiles

**Type:** Draft implementation request
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Implement Workstation, HPC Client, HPC Controller and Compute Node Agent profiles plus staged bootstrap of a new OpenPBS cluster on prepared Linux hosts. Require preflight, plan/diff, explicit administrator approval, staged apply, health checks, rollback and data-preserving uninstall.

## Acceptance criteria

Acceptance: disposable multi-node cluster installs and qualifies OpenPBS plus rootless Podman workload path; upgrade/rollback/uninstall tests; administrator-owned settings preserved; no bare-metal imaging, firmware/BMC, switch configuration, IPAM, rack power or distributed filesystem provisioning.

## Constraints

- OpenPBS remains authoritative for placement, queueing and allocation.
- Preserve existing workstation and local daemon behavior.
- Fail closed when security or runtime prerequisites are unmet.
- No custom scheduler, privileged Podman fallback, unrestricted shell or bare-metal provisioning.

## Dependencies

Stacked on hpc/h7-mcp-controlled-interface-v2; merge prerequisite milestones first.

## Definition of done

Implementation, tests, operational documentation and CI satisfy the acceptance criteria. This request document does not claim runtime capability is implemented.
