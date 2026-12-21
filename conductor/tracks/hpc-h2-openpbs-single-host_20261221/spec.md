# Specification: PR #14 (H2) — OpenPBS Single-Host Adapter and Lab

**Track ID:** `hpc-h2-openpbs-single-host_20261221`  
**Branch:** `hpc/h2-openpbs-single-host` -> `main` (PR `#14`)  
**Dependencies:** `H1` (`05c3c3c` merged on `main`, `crates/hpc-contracts`, `crates/environment-engine`)

## 1. Goal

Implement the authoritative OpenPBS `SchedulerAdapter` (`ADR-009`, `docs/implementation/hpc/h2-openpbs-single-host.md`) against a pinned OpenPBS release (`23.06.06`), preserving submitting-user identity and opaque PBS job IDs, with safe argument-vector invocation and reproducible single-host lab tooling.

## 2. Requirements & Invariants

1. **Authoritative Scheduler & Safe Process Execution:**
   - OpenPBS remains authoritative for queueing, placement, and allocations; no custom batch scheduler is added.
   - Invoke `qsub`, `qstat`, `qdel`, `pbsnodes`, and `qmgr` strictly via argument vectors (`Command::new` + `.args(...)`), never via `sh -c`, with closed stdin (except structured `qsub` script pipe), bounded timeouts, and process termination on timeout.
   - Validate all user-supplied identifiers (queue names, usernames, opaque PBS job IDs) against flag/control-character injection before building arg vectors.
2. **Per-User Identity & Idempotent Recovery:**
   - Preserve submitting user identity (`EUID`/account match enforced fail-closed; reject shared privileged submission identity).
   - Tag submissions with `CUPRUM_IDEMPOTENCY_KEY` so `reconcile(known_keys)` recovers opaque PBS job IDs cleanly after ambiguous `qsub` timeouts or scheduler/controller restarts without duplicate job submission.
3. **Complete OpenPBS Lifecycle & Parser Coverage:**
   - Support capability/version discovery, queue listing (`qstat -Q -F json`), node listing (`pbsnodes -a -F json`), submission (`qsub`), querying (`qstat -f -F json -x`), cancellation (`qdel` with owner verification), allocation inspection (`exec_vnode`, `Resource_List` / `resources_used`), and read-only `qmgr -c "print ..."`.
   - Normalize raw PBS states (`Q`, `H`, `T`, `W`, `S`, `R`, `B`, `E`, `F`, deleted, walltime exceeded) into H0's 11-state `HpcJobState` and fail closed to `Unknown` on unrecognized/corrupt fields.
4. **Reproducible Single-Host Lab:**
   - Provide container/lab setup and smoke scripts for an isolated single-host OpenPBS 23.06 lab without requiring production cluster credentials in CI.

## 3. Out of Scope (Later Milestones H3–H8)

- Multi-node MOM cluster topology (`H3`)
- Rootless Podman execution inside PBS allocations (`H4`)
- Distributed controller and mTLS node agents (`H5`)
- MCP endpoints and installer bootstrap (`H7`–`H8`)
