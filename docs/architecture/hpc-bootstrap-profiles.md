# HPC New-Cluster Bootstrap and Deployment Profiles (`H8`)

**Status:** Implemented (`H8`)  
**Specification Baseline:** `docs/architecture/hpc-control-plane.md` (§10, §14)  
**Implementation:** `core/rust/crates/hpc-control-plane/src/bootstrap.rs`, `cuprum hpc bootstrap`, `distribution/linux/install.sh` (`--profile`)

## 1. Deployment Profiles

| Profile | Role / Unit | Default Isolation & Ownership |
|---|---|---|
| `workstation` | `cuprumd.service` (local default) | Preserves existing single-user local IPC workflow unchanged |
| `hpc_client` | Login / submit host CLI | Per-user OpenPBS submission configuration, zero root daemon |
| `hpc_controller` | `cuprum-controller.service` | Dedicated `cuprum-ctrl` Unix user, local non-NFS SQLite DB |
| `compute_node_agent` | `cuprum-agent.service` | Dedicated unprivileged `cuprum-agent` user + rootless Podman execution policy |

## 2. Staged Cluster Bootstrap Workflow

Managed via `cuprum hpc bootstrap <preflight|plan|apply|upgrade|rollback|uninstall|status>`:

1. **Read-Only Preflight:** Validates `ClusterManifest`, management reachability, OS/arch parity, pinned OpenPBS packages, non-NFS controller DB, and execution-node rootless Podman + userns + cgroups v2 (fail-closed; no rootful Podman fallback).
2. **Plan & Unified Diff:** Computes exact `CREATE`, `UPDATE`, and `PRESERVE_ADMIN_OWNED` file actions plus a deterministic `plan_sha256`.
3. **Explicit Administrator Approval:** `apply` and `upgrade` require `--approve` and `--approved-by <admin>` matching `plan_sha256`.
4. **Atomic Snapshots & Qualification:** Captures pre-mutation snapshots before writing Cuprum-managed files and runs OpenPBS + rootless Podman smoke verification before marking `qualified: true`.
5. **Safe Rollback & Data-Preserving Uninstall:** `rollback` restores exact pre-upgrade Cuprum-managed snapshots without touching OS packages or administrator configs; `uninstall` removes Cuprum-managed files/units while preserving `admin_owned_files`, `projects/`, and persistent state.

## 3. Hard Scope Exclusions

Cuprum H8 rejects requests for bare-metal PXE imaging, firmware/BMC management, switch configuration, IPAM, rack power control, and distributed filesystem deployment.
