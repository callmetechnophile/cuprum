# ADR-008: Central Cuprum Controller + Distributed Unprivileged Node Agents Topology

- **Status:** Accepted (H0 Baseline)
- **Date:** 2026-12-21
- **Context:** [docs/architecture/hpc-control-plane.md](../architecture/hpc-control-plane.md)

## Decision

Cuprum extends its local Linux workstation architecture (`cuprum` CLI + `cuprumd` Unix-domain socket NDJSON v1 daemon) with an optional, strictly separated distributed HPC topology consisting of:

1. **Cuprum Controller (`controller` role):** A dedicated non-root cluster service owning cluster inventory, cluster-level policy, durable SQLite metadata, scheduler adapters, audit logging, and the controller API.
2. **Distributed Compute Node Agents (`node_agent` role):** Unprivileged per-node agents owning stable node identity, read-only hardware/runtime inventory collection, bounded local telemetry spooling, and allowlisted runtime/health RPC execution.
3. **Separate Control Transports:**
   - Workstation local control stays exclusively on local Unix-domain sockets (`NDJSON v1`).
   - Remote controller <-> node agent traffic uses versioned gRPC over mutually authenticated TLS (`mTLS`, protocol `hpc.v1`).
   - Compute-node agents never directly control placement across nodes or accept unauthenticated remote connections.

## Failure & Recovery Behavior

- Controller outage never terminates scheduler-managed running jobs; OpenPBS remains authoritative for running allocations.
- Node agents buffer bounded telemetry samples locally while disconnected and report sample gaps on reconnect.
- Missing heartbeats transition a node's freshness to `stale` or `unknown`; no resource from stale telemetry is advertised as `available` or `allocatable`.
- On controller restart, the controller reloads durable SQLite state and reconciles active scheduler jobs before accepting conflicting mutations.

## Consequences

- Workstation installs are unaffected (`controller` and `node_agent` profiles are opt-in and role-separated).
- Eliminates any shared-filesystem NFS lock corruption risk on local IPC or cluster state.
- Preserves clean single-cluster initial operations while keeping multi-cluster IDs explicit on every entity (`cluster_id`).
