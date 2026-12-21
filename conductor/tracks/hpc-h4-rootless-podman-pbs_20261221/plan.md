# Plan: PR #16 (H4) — Rootless Podman Execution Inside PBS Allocations

- [x] **0. Baseline & Branch Alignment**
  - Merge H3 (`PR #15`, `8dbadd4`) into `main`.
  - Recreate `hpc/h4-rootless-podman-pbs` cleanly onto `main` preserving `docs/implementation/hpc/h4-rootless-podman-pbs.md`.

- [x] **1. Author H4 Execution Policy Fixtures & Allocation Runner Contract**
  - Create valid and adversarial fixtures under `tests/fixtures/hpc/h4/`: valid PBS-bounded CPU execution (`verilator`), unpinned tag rejection, privileged-mode rejection, outside-allocation rejection, resource-overcommit (`> PBS allocation`) rejection, GPU/MPI disabled gate, and simulated multi-node PBS allocation provenance.

- [x] **2. Implement `container-manager::pbs_podman` Runtime Adapter Boundary**
  - Add `hpc-contracts = { path = "../hpc-contracts" }` and `jiff`/`uuid`/`sha2` (from workspace) to `core/rust/crates/container-manager/Cargo.toml`.
  - Implement `core/rust/crates/container-manager/src/pbs_podman.rs` with `HpcRuntimeAdapter` trait, `RootlessPodmanPbsRunner`, `PbsAllocationContext::from_env` / explicit struct (verifying `PBS_JOBID`, active unprivileged UID/user match, `RootlessPodmanJobPolicy`, digest pinning, PBS-bounded `--cpus`/`--memory`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none`, GPU/MPI disabled gate).
  - Implement deterministic arg-vector builder (`build_podman_run_args`), bounded walltime + signal/cleanup execution (`podman rm -f` on exit/timeout/cancel), and `HpcExecutionProvenance` emission (PBS job ID, vnodes, immutable image digest, tool ID/version, artifact SHA-256 hashes).
  - Add comprehensive Rust unit tests verifying allocation check, userns/subuid/cgroup preflight gate, over-allocation rejection, unpinned image/privileged/GPU/MPI rejection, timeout/signal cleanup, and multi-node provenance.

- [x] **3. Wire CLI (`cuprum hpc exec-in-pbs`) & Document Operational Limits**
  - Add `cuprum hpc exec-in-pbs` (plus dry-run `--plan-only`) to `core/rust/crates/cuprum-cli/src/lib.rs`.
  - Write `docs/architecture/hpc-rootless-podman-pbs.md` documenting security constraints, runtime limits, and GPU/MPI/RDMA gate.

- [x] **4. Add Python Verification, Update PR #16 & Verify CI**
  - Add `tests/test_hpc_h4_podman_pbs.py` validating H4 fixtures, CLI usage, and security invariants.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest -ra tests/test_hpc_h0_contracts.py tests/test_hpc_h1_inventory.py tests/test_hpc_h2_openpbs.py tests/test_hpc_h3_multinode.py tests/test_hpc_h4_podman_pbs.py`.
  - Retarget PR `#16` to `main`, mark ready, commit & push `hpc/h4-rootless-podman-pbs`, and verify GitHub CI passes before moving to PR `#17` (`H5`).
