# Cuprum HPC Controller & Node Agents (H5)

**Milestone:** H5 (`PR #17`)  
**Crate & Binaries:** `core/rust/crates/hpc-control-plane/` (`cuprum_controller`, `cuprum_agent`)

## 1. Architecture & Isolation

- **Separate Distributed Binaries:** `cuprum_controller` runs on the cluster control host and `cuprum_agent` runs unprivileged on compute nodes (`ADR-008`).
- **Workstation IPC Untouched:** Local workstation CLI/daemon UNIX-socket IPC (`ipc-server` / `/run/cuprum/cuprum.sock`) remains completely separate and unmodified.
- **Controller Outage Resilience:** OpenPBS remains authoritative (`ADR-009`). Active OpenPBS allocations and running jobs continue unaffected if `cuprum_controller` restarts or drops offline.

## 2. mTLS Identity, Rotation & Revocation (`ADR-010`)

- Agents enroll once using a single-use `bootstrap_token_id` bound to `node_id` and `hostname`.
- Every controller/agent connection authenticates both sides over `rustls` X.509 mTLS (`WebPkiClientVerifier`), binding the presented peer certificate's `sha256` fingerprint against the controller's `agent_identities` SQLite table.
- Certificate rotation (`RotationRequest`) atomically swaps active fingerprints; explicit revocation (`revoke_agent_cert`) immediately denies future peer authentication and strips the node's `allocatable` status.

## 3. Bounded Telemetry Spool, Staleness & RPC Allowlist

- Agents buffer heartbeats and telemetry in a bounded SQLite `AgentSpool` (`DEFAULT_AGENT_SPOOL_CAPACITY = 1024`), evicting oldest entries under cap and flushing oldest-first on reconnect. Node reboots rotate `boot_id` cleanly.
- Controller nodes exceeding `DEFAULT_HEARTBEAT_STALE_SECS` (`90s`) transition to `stale` and are **never reported as allocatable**.
- Controller DB creation enforces local block storage (rejecting NFS/Lustre/GPFS per `ADR-011`) with WAL + `PRAGMA foreign_keys = ON`.
- Commands are strictly confined to H0's closed `AgentRpcMethod` enum with timestamp expiry and SQLite idempotency replay protection; arbitrary shell execution is impossible.
