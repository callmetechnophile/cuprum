# Cuprum HPC Single-Host OpenPBS Adapter (H2)

**Milestone:** H2 (`PR #14`)  
**Pinned OpenPBS Baseline:** `23.06.06`  
**Implementation:** `core/rust/crates/scheduler-engine/src/openpbs.rs`, `cuprum hpc scheduler`, `labs/openpbs-single-host/`

## 1. Authoritative Scheduler Boundary

Per `ADR-009`, Cuprum does **not** implement a competing batch scheduler. `OpenPbsAdapter` implements `hpc_contracts::SchedulerAdapter` and delegates all queueing, placement, and allocations to OpenPBS via non-shell argument vectors (`qsub`, `qstat`, `qdel`, `pbsnodes`, and read-only `qmgr`).

## 2. Security & Identity Guarantees

- **Per-user identity preservation:** `submit_job` validates `submitting_user`, rejects `root` or invalid usernames, and verifies the active effective UNIX user matches `submitting_user` (preventing a shared privileged submission identity).
- **Injection resistance:** Queue names, opaque PBS job IDs, and read-only `qmgr` targets are validated against leading flags (`-`), whitespace, control characters, and shell metacharacters before building `Command::args(...)`.
- **Safe timeouts:** All OpenPBS subprocess calls enforce bounded execution timeouts (`DEFAULT_COMMAND_TIMEOUT = 10s`) with bounded stdout/stderr pipe reads and forced process termination on expiry.

## 3. State Mapping & Ambiguous-Submit Reconciliation

- Raw OpenPBS `job_state` codes (`Q`, `H`, `W`, `S`, `T`, `R`, `B`, `E`, `F`, `X`) plus `Exit_status` and `comment` map to H0's 11-state `HpcJobState`. Unrecognized states or missing `Exit_status` fail closed to `unknown`.
- Every `qsub` invocation tags `CUPRUM_IDEMPOTENCY_KEY` and `CUPRUM_WORKLOAD_ID` in `Variable_List`. If `qsub` times out ambiguously or restarts occur, `reconcile(known_keys)` queries `qstat -f -F json -x` so Cuprum recovers existing opaque PBS job IDs without submitting duplicates.

## 4. Operational Limits

- Pinned exclusively to OpenPBS `23.x` (`23.06.06`) JSON (`-F json`) output schema; unrecognized major versions fail capability discovery.
- H2 qualifies single-host OpenPBS (`labs/openpbs-single-host/`); multi-node MOM setup (`H3`), in-allocation rootless Podman execution (`H4`), and controller/agent mTLS transport (`H5`) are deferred to later PRs.
