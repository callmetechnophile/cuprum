# Plan: Production HPC Cluster Readiness

- [x] **0. Baseline Audit of Existing HPC Implementation**
  - Audited `hpc-contracts`, `scheduler-engine::openpbs`, `container-manager::pbs_podman`, `hpc-control-plane` (`controller.rs`, `agent.rs`, `store.rs`, `mtls.rs`, `cuprum_controller.rs`, `cuprum_agent.rs`), and `packaging/debian/`.

- [x] **1. Productionize `cuprum_controller` & `cuprum_agent` Daemons (`hpc-control-plane`)**
  - Add bounded connection pool, graceful shutdown (`SIGTERM`/`SIGINT`), real manifest SHA-256 loading, periodic stale-node reaper, and `/metrics` Prometheus exposition endpoint to `cuprum_controller`.
  - Turn `cuprum_agent` into a persistent loop (`--interval-secs`, `--once`, `--role`, real hostname/boot_id discovery, jittered backoff, spool drain/replay, cert expiry warning).
  - Add mTLS + daemon loop + `/metrics` integration tests.

- [x] **2. Add Slurm Scheduler Adapter (`scheduler-engine` + `cuprum-cli`)**
  - Implement `scheduler-engine/src/slurm.rs` (`SlurmAdapter` behind `hpc_contracts::SchedulerAdapter`) with direct argv execution, timeouts, output caps, and `CUPRUM_IDEMPOTENCY_KEY` reconciliation.
  - Wire `--backend openpbs|slurm` into `cuprum hpc scheduler` (default `openpbs`).
  - Add fixture-backed Slurm unit tests.

- [x] **3. Scoped GPU, Policy-Gated MPI/RDMA, Scratch Staging & Streaming Logs (`container-manager`)**
  - Extend `PbsPodmanExecSpec` / `build_podman_run_plan` with opt-in allocated GPU scoping (`CUDA_VISIBLE_DEVICES`/CDI/ROCm), policy-gated MPI (`PBS_NODEFILE`/PMIx), policy-gated RDMA (`/dev/infiniband/*`), file-backed streaming logs, local-vs-shared scratch staging with SHA-256 verification, and `skopeo` pre-staging plan helper.
  - Keep all defaults fail-closed and add unit tests covering every allowed/denied path.

- [x] **4. HPC Packaging (`.deb`, `.rpm` `.spec`, Hardened Systemd Units)**
  - Add `packaging/hpc/{cuprum-controller.service,cuprum-agent.service,cuprum-hpc.spec}` and `distribution/linux/build-hpc-deb.sh`.
  - Add packaging consistency tests in `tests/test_hpc_packaging.py`.

- [x] **5. Full Verification & Summary**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace --all-features`, and `pytest -ra tests/test_hpc_packaging.py tests/test_docs_and_workflows_consistency.py`.
  - Update track status in `conductor/tracks.md` and report exact executed results plus honest live-cluster boundaries.
