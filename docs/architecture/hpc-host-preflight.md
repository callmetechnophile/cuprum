# Cuprum HPC Host Inventory & Read-Only Preflight (H1)

**Milestone:** H1 (`PR #13`)  
**Schema:** `registry/schema/hpc/host-inventory.schema.json` (`schema_version = "hpc.v1"`)  
**Implementation:** `core/rust/crates/environment-engine/src/hpc_preflight.rs`, `cuprum hpc <inventory|preflight>`

## 1. Read-Only Design & Guarantees

`cuprum hpc inventory` and `cuprum hpc preflight` inspect prepared Linux hosts **without mutating host state**:

- No files or directories are created on target paths (storage probing uses `statvfs` / `df -Pk`, `/proc/mounts`, and file metadata only).
- No packages are installed or updated.
- No systemd or OpenRC units are started, stopped, or modified.
- No containers are launched (`podman run` is not called) and no privilege escalation (`sudo`) is attempted.

## 2. CLI Usage

```bash
cuprum hpc inventory --role control --path /var/lib/cuprum --json
cuprum hpc preflight --role execution --path /var/tmp/cuprum-scratch --json
```

Allowed `--role` values: `control`, `login`, `execution` (default: `execution`).

## 3. Supported Platform & Prerequisite Matrix

| Dimension | Supported / Evaluated Behavior | Failure / Blocked Condition |
|---|---|---|
| CPU Architectures | `x86_64` (`amd64`), `aarch64` (`arm64`) | Any other architecture returns `overall_status = "unsupported"` |
| Linux Distros (fixture + CI validated) | Debian 13, Ubuntu 24.04, Fedora 41, Rocky Linux 9, Arch Linux | `musl` hosts (Alpine) are marked `unsupported` for OpenPBS |
| Container Runtime | Rootless Podman, unprivileged user namespaces, `subuid`/`subgid`, cgroups v2 (`overlay` / `fuse-overlayfs`) | Missing `podman`, disabled userns, cgroups v1 -> `blocked` (never falls back to rootful Podman or Docker) |
| SELinux Hosts | Enforcing mode tolerated with `:Z` / `:z` bind-mount remediation notice | Unlabeled host bind mounts flagged in workload policy |
| OpenPBS | `qsub`, `qstat`, `/etc/pbs.conf` presence + version/server inspection | Missing binaries or `/etc/pbs.conf` -> `blocked` |
| Controller SQLite Storage | Dedicated `local_block` (`ext4`, `xfs`, `btrfs`, `zfs`) per `ADR-011` | `nfs`, `nfs4`, `lustre`, `gpfs`, `beegfs`, `cifs`, `9p` on `control` role -> `blocked` |

## 4. Handling Unknown and Stale Data

- **Unknown values (`ResourceQuality::Unknown`):** Unreadable files, `EACCES` / `PermissionDenied`, or missing counters preserve `value: null` and never coerce unknown values to `0`.
- **Stale probes (`ResourceQuality::Stale`):** Probe snapshots exceeding `DEFAULT_PREFLIGHT_MAX_AGE_SECS` (`300s`) transition affected metrics to `stale` and report `overall_status = "degraded"` unless a harder blocker exists.

## 5. Operational Limits

- H1 performs local read-only host inspection and fixture evaluation only; remote SSH fan-out (`H8`), live OpenPBS job submission (`H2`–`H3`), and node-agent mTLS enrollment (`H5`) remain scoped to later milestones.
