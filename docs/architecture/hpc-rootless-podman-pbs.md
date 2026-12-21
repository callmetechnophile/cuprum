# Cuprum Rootless Podman Execution Inside OpenPBS Allocations (H4)

**Milestone:** H4 (`PR #16`)  
**Implementation:** `core/rust/crates/container-manager/src/pbs_podman.rs`, `cuprum hpc exec-in-pbs`

## 1. Execution Invariants

1. **Inside OpenPBS Allocations Only:** `RootlessPodmanPbsRunner` verifies a valid `PBS_JOBID`, non-empty `assigned_vnodes`, and non-zero scheduler-confirmed CPU/memory/walltime bounds before constructing any `podman run` plan.
2. **Unprivileged User Only (No Root/Rootful Fallback):** Execution refuses `uid == 0`, `root`, user mismatch against `submitting_user`, `--privileged`, and `rootless = false`.
3. **Digest-Pinned Images & Hardened Flags:** Only `@sha256:<64hex>` or `sha256:<64hex>` image references are accepted (`:latest` and mutable tags are rejected). Containers always run with `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` (default), SELinux `:Z` volume labeling, and `--cpus` / `--memory` bounded by OpenPBS allocations.
4. **Walltime, Signal & Cleanup Guarantees:** Timeouts (`WalltimeExceeded`) and cancellation signals terminate the container and invoke `podman rm -f -- <container_name>` before returning or recording failure.

## 2. Disabled Capabilities & Operational Limits

- **GPU, MPI, and RDMA remain disabled (`HpcRuntimeError::FeatureDisabled`) in H4** until qualified separately for target hardware and interconnect profiles.
- Reproducible multi-node controller/agent distribution (`H5`) and persistent time-series accounting (`H6`) are implemented in subsequent milestones.
