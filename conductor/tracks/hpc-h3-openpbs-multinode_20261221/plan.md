# Plan: PR #15 (H3) — Multi-Node OpenPBS Cluster Qualification

- [x] **0. Baseline & Branch Alignment**
  - Merge H2 (`PR #14`, `30992e5`) into `main`.
  - Recreate `hpc/h3-openpbs-multinode` cleanly onto `main` preserving `docs/implementation/hpc/h3-openpbs-multinode.md`.

- [x] **1. Author Multi-Node OpenPBS Parser Fixtures & Disposable 3-Node Lab**
  - Add multi-node fixtures under `tests/fixtures/hpc/h3/`: `pbsnodes_multinode_healthy.json`, `pbsnodes_node_down.json`, `qstat_multinode_job.json`, `qmgr_multinode_nodes.txt`, and `reconcile_service_restart.json`.
  - Add disposable 3-node OpenPBS lab topology (`compose.yaml`, `README.md`, `run-multinode-smoke.sh`, control/MOM configs) under `labs/openpbs-multinode/`.

- [x] **2. Extend `scheduler-engine::openpbs` for Multi-Node Cluster Inspection & Reconciliation**
  - Add `NodeRuntimeState` / `MultinodeNodeStatus`, multi-node `parse_pbsnodes_status_json`, multi-vnode `+` `exec_vnode` parsing with per-node resource aggregation, `reconcile_cluster_state` (joining `qstat` + `pbsnodes` to flag `NodeFailed` / stale states without custom placement), and multi-node MOM/ACL/accounting diagnostics.
  - Add Rust unit tests covering multi-node job allocation across 2+ execution hosts, MOM registration checks, node loss (`down`/`offline` -> `NodeFailed` reconciliation), scheduler/server restart recovery, stale-state reconciliation, and zero Cuprum-side placement enforcement.

- [x] **3. Expose Multi-Node CLI Diagnostics & Qualification Docs**
  - Extend `cuprum hpc scheduler` with `cluster-check` / `reconcile` subcommands for multi-node OpenPBS validation.
  - Document multi-node topology requirements, failure/node-loss reconciliation, and operational limits in `docs/architecture/hpc-openpbs-multinode.md`.

- [x] **4. Add Python Verification, Update PR #15 & Verify CI**
  - Add `tests/test_hpc_h3_multinode.py` validating multi-node fixtures, 3-node lab topology, and CLI usage.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest -ra tests/test_hpc_h0_contracts.py tests/test_hpc_h1_inventory.py tests/test_hpc_h2_openpbs.py tests/test_hpc_h3_multinode.py`.
  - Retarget PR `#15` to `main`, mark ready, commit & push `hpc/h3-openpbs-multinode`, and verify GitHub CI passes before moving to PR `#16` (`H4`).
