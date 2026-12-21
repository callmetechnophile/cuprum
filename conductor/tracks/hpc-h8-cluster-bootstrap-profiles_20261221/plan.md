# Plan: PR #20 (H8) — New-Cluster Bootstrap and Deployment Profiles

- [x] **0. Baseline & Branch Alignment**
  - Squash-merge H7 (`PR #32`, `76a7082`) into `main` and retarget PR `#20` to `main`.
  - Recreate `hpc/h8-cluster-bootstrap-profiles-v2` cleanly onto `main` preserving `docs/implementation/hpc/h8-cluster-bootstrap-profiles-v2.md`.

- [x] **1. Implement `hpc-control-plane::bootstrap` Profiles & Staged Orchestrator**
  - Add `core/rust/crates/hpc-control-plane/src/bootstrap.rs` implementing:
    - Four typed `DeploymentProfile` variants (`Workstation`, `HpcClient`, `HpcController`, `ComputeNodeAgent`) with isolated Unix service identities, config/data roots, and systemd unit manifests.
    - Manifest-driven `BootstrapPlanner` (`ClusterManifest` validated via `hpc-contracts`) supporting:
      - Read-only `preflight` across prepared hosts + rootless Podman / OpenPBS / non-NFS checks (fail-closed on missing userns/cgroups/rootful fallback).
      - Deterministic `plan` & config `diff` listing create/update actions vs. explicitly preserved administrator-owned files.
      - Explicit administrator approval gate (no mutation allowed without `--approve` and recorded `approved_by`).
      - Staged `apply` with atomic pre-mutation backup snapshots (`BootstrapJournal`), rootless Podman per-execution-node configuration, and OpenPBS + Podman smoke qualification gate (`Qualified` vs. `Failed`).
      - Safe `upgrade`, snapshot-exact `rollback` (never downgrading OS packages or deleting admin data), and profile-scoped data-preserving `uninstall`.
    - Explicit validation errors rejecting out-of-scope automation (bare-metal imaging, BMC/firmware, switch config, IPAM, rack power, distributed filesystem deployment).

- [x] **2. Wire CLI (`cuprum hpc bootstrap`) & Installer Profile Support**
  - Expose `cuprum hpc bootstrap <preflight|plan|apply|upgrade|rollback|uninstall|status>` in `cuprum-cli`.
  - Add backward-compatible `--profile <workstation|hpc-client|hpc-controller|compute-node-agent>` support in `distribution/linux/install.sh` and `distribution/linux/uninstall.sh` (defaulting to `workstation`).

- [x] **3. Add Disposable Multi-Node Lifecycle & Regression Tests**
  - Add `core/rust/crates/hpc-control-plane/tests/h8_bootstrap_profiles_tests.rs` testing multi-node (`control` + `exec-01` + `exec-02`) preflight, diff/plan, unapproved-apply rejection, approved staged apply + OpenPBS/rootless Podman smoke qualification, upgrade, rollback, data-preserving uninstall, admin-file preservation, and scope-exclusion rejection.
  - Add `tests/test_hpc_h8_bootstrap.py` exercising the compiled `cuprum hpc bootstrap` CLI end-to-end across a disposable multi-node root directory plus `distribution/linux/install.sh --profile ...` / `uninstall.sh --profile ...` checks.

- [x] **4. Add Documentation, Verify Locally & Complete PR #20**
  - Document deployment profiles, staged bootstrap flow, rollback boundaries, and exclusions in `docs/architecture/hpc-bootstrap-profiles.md`.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p hpc-control-plane -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Commit, mark PR `#20` ready, push `hpc/h8-cluster-bootstrap-profiles-v2`, verify GitHub Actions CI passes 100%, and squash-merge PR `#20` into `main`.
