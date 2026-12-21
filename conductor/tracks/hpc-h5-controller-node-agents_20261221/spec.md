# Specification: PR #17 (H5) — Cuprum Controller and Node Agents

**Track ID:** `hpc-h5-controller-node-agents_20261221`  
**Branch:** `hpc/h5-controller-node-agents` -> `main` (PR `#17`)  
**Dependencies:** `H4` (`21b40b4` merged on `main`, `crates/hpc-contracts`, `crates/environment-engine`, `crates/scheduler-engine`, `crates/ipc-server`)

## 1. Goal

Implement the single-cluster Cuprum HPC controller service and separate unprivileged node-agent binary (`cuprum-controller` + `cuprum-agent`) communicating over mutually authenticated TLS (`mTLS`) using H0's `hpc.v1` protocol (`ADR-008`, `ADR-010`, `ADR-011`, `docs/implementation/hpc/h5-controller-node-agents.md`). Preserve local Unix-socket workstation IPC (`cuprumd` / `/run/cuprum/cuprum.sock`) completely unchanged.

## 2. Requirements & Invariants

1. **Separate Controller Service & Node-Agent Binary:**
   - Create workspace crate `core/rust/crates/hpc-control-plane` providing library modules plus two distinct binaries: `cuprum-controller` and `cuprum-agent`.
   - Keep workstation local UDS IPC (`ipc-server` / `cuprumd`) completely separate and intact.
2. **mTLS Enrollment, Rotation & Revocation (`ADR-010`):**
   - Enroll node agents with explicit single-use bootstrap token (`bootstrap_token_id` + CSR SHA-256) bound to `node_id` and `hostname`.
   - Enforce real X.509 mTLS peer authentication (`rustls` `WebPkiClientVerifier` + fingerprint binding to enrolled active `cert_sha256`).
   - Support certificate rotation (`rotation_request`) and explicit revocation (`revocation_record`), immediately rejecting revoked certificates or mismatched fingerprints fail-closed.
3. **Heartbeats, Stale Nodes, Bounded Telemetry Spool & Node Reboot:**
   - Agents maintain `boot_id` + monotonically increasing `sequence_number`, flushing H1 read-only inventory + telemetry batches through a bounded persistent SQLite spool (dropping oldest non-critical samples under cap `MAX_TELEMETRY_SAMPLES` without blocking or corrupting node operations).
   - Controller tracks `last_heartbeat_at`; nodes missing heartbeats beyond `stale_threshold_secs` transition to `stale` and are **never reported as allocatable**.
   - Controller SQLite persistence runs exclusively on verified `local_block` storage (rejecting NFS/network mounts per `ADR-011`) with `WAL` + `PRAGMA foreign_keys = ON`.
4. **Allowlisted Idempotent Command Envelopes & Scheduler Survival:**
   - Controller dispatches only `hpc_contracts::AgentRpcMethod` allowlisted RPCs (`collect_inventory`, `query_health`, `inspect_runtime`, `prepare_staging`, `check_allocation_usage`, `cleanup_orphaned_container`), enforcing expiry and idempotency-key replay protection. Arbitrary shell/command RPCs are rejected fail-closed.
   - Running OpenPBS jobs continue unaffected when the controller restarts or drops offline (`controller_outage_does_not_disrupt_pbs_jobs`).

## 3. Out of Scope (Later Milestones H6–H8)

- Full time-series Prometheus/metrics backend and resource ledger joins (`H6`)
- MCP read-only/mutation gateway (`H7`)
- Multi-host cluster SSH bootstrap installer (`H8`)
