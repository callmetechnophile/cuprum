# Specification: PR #16 (H4) — Rootless Podman Execution Inside PBS Allocations

**Track ID:** `hpc-h4-rootless-podman-pbs_20261221`  
**Branch:** `hpc/h4-rootless-podman-pbs` -> `main` (PR `#16`)  
**Dependencies:** `H3` (`8dbadd4` merged on `main`, `crates/hpc-contracts`, `crates/container-manager`, `crates/environment-engine`, `crates/scheduler-engine`)

## 1. Goal

Add the runtime adapter boundary (`HpcRuntimeAdapter`) and rootless Podman execution backend invoked **strictly as the submitting unprivileged user inside an active OpenPBS allocation** (`docs/implementation/hpc/h4-rootless-podman-pbs.md`, `ADR-009`).

## 2. Requirements & Invariants

1. **Strict Allocation & Unprivileged User Gate:**
   - Refuse execution unless OpenPBS allocation context (`PBS_JOBID`, optional `PBS_NODEFILE`, `PBS_MOMPORT`, and `SchedulerConfirmed` CPU/memory allocation) is present and valid.
   - Refuse root UID (`0`), `sudo`, rootful Podman sockets (`/run/podman/podman.sock`), or Docker socket passthrough (`--privileged` unconditionally rejected, no rootful fallback).
2. **Digest-Pinned Images, Declared Mounts & PBS Resource Bounds:**
   - Require digest-pinned image references (`repo/image@sha256:<64hex>` or verified `sha256:<64hex>`); reject mutable `:latest`/unpinned tags.
   - Validate all mounts through `hpc_contracts::RootlessPodmanJobPolicy` (forbidding sensitive host roots, traversal `..`, or undeclared mounts).
   - Bound `--cpus` and `--memory` strictly to `<= allocation.allocated_resources` (CPU and memory cannot exceed OpenPBS-confirmed limits).
   - Enforce `--security-opt=no-new-privileges`, `--cap-drop=ALL`, and explicit `--network=none` (default) or `bridge` only when policy explicitly permits `NetworkMode::JustifiedBridge`.
   - Enforce unprivileged GPU / MPI / RDMA disabled by default in H4 (`fail-closed` unless separately qualified).
3. **Signals, Walltime, Cleanup & Provenance:**
   - Support bounded walltime enforcement, SIGTERM -> SIGKILL cancellation, `podman rm -f <cid>` cleanup on completion/failure/timeout/signal, and structured `HpcExecutionProvenance` (PBS job ID, assigned vnodes, immutable image digest, tool ID/version, exit code, duration, and output artifact hashes).
4. **Preflight Integration:**
   - Verify user namespaces, subuid/subgid, cgroups v2, storage filesystem, and network policy before building/running `podman run`.

## 3. Out of Scope (Later Milestones H5–H8)

- Distributed Cuprum controller and node-agent mTLS daemons (`H5`)
- Full time-series metrics backend & H6 provenance ledger (`H6`)
- MCP endpoints and cluster installer (`H7`–`H8`)
