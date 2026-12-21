# Cuprum Multi-Node OpenPBS Cluster Qualification (H3)

**Milestone:** H3 (`PR #15`)  
**Lab Topology:** `labs/openpbs-multinode/` (`pbs-ctrl` + `pbs-exec-01` + `pbs-exec-02`)  
**Implementation:** `core/rust/crates/scheduler-engine/src/openpbs.rs` (`check_multinode_cluster`, `reconcile_cluster_state`, `parse_pbsnodes_status_json`), `cuprum hpc scheduler <cluster-check|reconcile>`

## 1. Authoritative Scheduler Placement

- OpenPBS remains the sole authority for node placement, queue dispatch, and vnode resource reservation (`cuprum_placement_override: false` is enforced in `ClusterHealthReport`).
- Multi-node allocations (`(nodeA:ncpus=8:mem=...) + (nodeB:ncpus=8:mem=...)`) are parsed directly from `qstat` `exec_vnode` without reimplementing scheduling in Rust.

## 2. Node-Loss, MOM Registration & Service Restart Reconciliation

- `check_multinode_cluster(min_execution_nodes)` joins `pbsnodes -a -F json`, `qstat -Q -F json`, and read-only `qmgr -c "print server"` to confirm:
  - Minimum healthy execution MOM count (`free` or `job-busy`).
  - Enabled/started queues and active `scheduling = True`.
  - Accounting/history retention (`job_history_enable = True`) required for safe restart recovery.
- `reconcile_cluster_state` joins `qstat -f -F json -x` with live `pbsnodes` states. If an active non-terminal job still references a vnode reporting `down`, `offline`, or `state-unknown`, Cuprum surfaces `reconciled_state = "node_failed"` with `stale_node_loss = true` rather than masking lost compute capacity.

## 3. Operational Limits

- Requires OpenPBS `23.x` JSON output (`-F json`) and `job_history_enable = True` for post-completion restart reconciliation.
- Container execution inside multi-node PBS allocations is scoped to `H4`, and distributed mTLS controller/agent services remain scoped to `H5`.
