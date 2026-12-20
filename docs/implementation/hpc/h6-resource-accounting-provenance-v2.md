# H6 — Resource accounting and execution provenance

**Type:** Draft implementation request
**Architecture baseline:** `docs/architecture/hpc-control-plane.md`
**Target:** OpenPBS + rootless Podman + new cluster on prepared Linux hosts

## Objective

Integrate workload requests, PBS-confirmed allocations, observed resource usage and available capacity as separate typed values. Add durable samples with source/quality/timestamps and complete scheduler/runtime/artifact provenance.

## Acceptance criteria

Acceptance: no requested/allocated/observed conflation; unknown and stale states preserved; PBS job ID, allocated nodes, image digest, tool version, source revision and artifact hashes persist across retries/restarts; metrics storage is not implemented as an unbounded SQLite time-series table.

## Constraints

- OpenPBS remains authoritative for placement, queueing and allocation.
- Preserve existing workstation and local daemon behavior.
- Fail closed when security or runtime prerequisites are unmet.
- No custom scheduler, privileged Podman fallback, unrestricted shell or bare-metal provisioning.

## Dependencies

Stacked on hpc/h5-controller-node-agents; merge prerequisite milestones first.

## Definition of done

Implementation, tests, operational documentation and CI satisfy the acceptance criteria. This request document does not claim runtime capability is implemented.
