# M7 — Resource-aware project environments

## Objective
Make project working environments resource-aware as tools and containers are opened, while preserving scheduler authority and reporting actual rather than assumed capacity.

## Required behavior
- Each tool/container declares CPU, memory, GPU/VRAM, storage, runtime and optional MPI/interconnect requirements.
- Maintain separate requested, allocated, observed, available and unknown resource values.
- Reconcile demand against the current environment, host inventory and authoritative scheduler allocation.
- Rootless Podman executes as the submitting user inside a valid allocation; no rootful fallback.
- OpenPBS remains authoritative for queueing, placement and allocation.
- If an allocation cannot be resized, do not claim dynamic expansion. Queue a new allocation, use a separately approved allocation, or reject with a clear explanation.
- Track resource consumption and provenance per project, user, task, container and allocation.
- Enforce M1 quotas and policy before creating, expanding or terminating environments.
- On session end, clean up owned containers and reconcile orphaned resources safely.

## Dynamic resource model
Opening a tool triggers requirement evaluation and capacity reconciliation. Resource changes are reflected only after the scheduler/runtime confirms them. GPU, MPI and interconnect support must be capability-qualified; CPU-only is the initial qualification target.

## Acceptance criteria
- Resource requirement schema and admission/preflight tests.
- OpenPBS adapter integration tests and rootless Podman-in-allocation tests.
- Tests for insufficient capacity, queueing, scheduler rejection, stale telemetry, container cleanup and user isolation.
- No false claim of live allocation resizing.
- Audit and graph provenance for requested/allocated/observed resource transitions.

## Dependencies
M0–M6, especially M1 policy, M2 context, M4 inventory and M6 remote identity.
