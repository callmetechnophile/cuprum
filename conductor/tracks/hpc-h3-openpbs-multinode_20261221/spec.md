# Specification: PR #15 (H3) — Multi-Node OpenPBS Cluster Qualification

**Track ID:** `hpc-h3-openpbs-multinode_20261221`  
**Branch:** `hpc/h3-openpbs-multinode` -> `main` (PR `#15`)  
**Dependencies:** `H2` (`30992e5` merged on `main`, `scheduler-engine::openpbs`, `hpc-contracts`)

## 1. Goal

Extend Cuprum's OpenPBS single-host adapter and lab (`H2`) to multi-node OpenPBS clusters (one control/server host and >=2 execution/MOM hosts) while preserving OpenPBS as the sole authoritative placement and scheduling engine (`docs/implementation/hpc/h3-openpbs-multinode.md`).

## 2. Requirements & Invariants

1. **Multi-Node Topology & MOM Registration Validation:**
   - Parse and inspect multi-node `pbsnodes -a -F json` vnode inventories (vnode states `free`, `job-busy`, `down`, `offline`, `state-unknown`, MOM hostnames, `pcpus`, `resources_available` vs `resources_assigned`, `jobs` list on vnode).
   - Validate cluster MOM registration, queue/ACL readiness, host authorization (`pbs.conf`, `qmgr print server` / `print node`), and multi-node `exec_vnode` expressions (`(exec01:ncpus=4)+(exec02:ncpus=4)`).
2. **Authoritative Scheduler Only (No Cuprum Placement/Reservation):**
   - Preserve OpenPBS as the sole authoritative job placement, queueing, and resource reservation engine; reject any attempt to force custom node placement inside Cuprum except optional PBS `-l select=...` resource requests.
   - Normalize multi-node node failure states (`NodeFailed`) cleanly when assigned MOMs drop/go `down` or `offline` with jobs marked failed/stale, and reconcile stale controller job views safely against `qstat -f -F json -x` + `pbsnodes -a -F json`.
3. **Disposable Multi-Node Lab & Evidence:**
   - Add a reproducible 3-node OpenPBS lab topology (`pbs-ctrl` server/sched + `pbs-exec-01` & `pbs-exec-02` MOMs) using rootless-compatible Compose/Podman specs under `labs/openpbs-multinode/` plus multi-node fixtures and failure evidence.

## 3. Out of Scope (Later Milestones H4–H8)

- Launching rootless Podman workloads inside PBS allocations (`H4`)
- Distributed Cuprum controller/node-agent mTLS gRPC daemons (`H5`)
- Full time-series provenance accounting (`H6`) and MCP endpoints (`H7`)
