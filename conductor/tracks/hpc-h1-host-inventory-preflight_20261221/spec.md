# Specification: PR #13 (H1) — Host Inventory and Read-Only Preflight

**Track ID:** `hpc-h1-host-inventory-preflight_20261221`  
**Branch:** `hpc/h1-host-inventory-preflight` -> `main` (PR `#13`)  
**Dependencies:** `H0` (`2283db2` merged on `main`, `crates/hpc-contracts`, `registry/schema/hpc/*.schema.json`)

## 1. Goal

Implement deterministic, strictly **read-only** host inventory collection and cluster readiness preflight across prepared Linux hosts before any cluster bootstrap or host mutation (`docs/implementation/hpc/h1-host-inventory-preflight.md`, `docs/architecture/hpc-control-plane.md`).

## 2. Requirements & Invariants

1. **Strict Read-Only Operation:**
   - No file writes, directory creation, package installation, systemd/service mutation, Podman container execution (`podman run`), or privilege escalation (`sudo`).
   - Storage checks (`statvfs`, permission checks, mount-type parsing) must inspect existing mount points read-only without creating temporary probe files on host filesystems.
2. **Preserve `Unknown` and `Stale` States Explicitly:**
   - Missing commands, unreadable `/proc` or `/sys` entries, `EACCES`/`PermissionDenied`, or missing OpenPBS configs must record `ResourceQuality::Unknown` with `value: None` (never coerce to `0` or fabricate defaults).
   - Probe timestamps older than a configurable freshness threshold must be classified as `ResourceQuality::Stale`.
3. **Full Prerequisite Coverage:**
   - OS/distro, kernel version, kernel vs userspace CPU architecture (`amd64`/`arm64`), ABI, and libc (`glibc`/`musl`).
   - CPU logical count, physical core topology, NUMA node count.
   - Memory (`total`, `available`, `swap`) in bytes with explicit `MeasuredQuality`.
   - Storage paths (`local_block` vs network filesystems such as `nfs`/`lustre`/`gpfs`/`beegfs`) validating ADR-011 non-NFS controller DB constraints.
   - Network interfaces, hostname resolution, and time synchronization (`chronyd` / `systemd-timesyncd`).
   - Cgroups (`v2`, `v1`, `hybrid`, `unknown`), user namespaces, `/etc/subuid` + `/etc/subgid`, LSM (`selinux`, `apparmor`, `none`).
   - Rootless Podman prerequisites (fail-closed if rootless unusable; zero fallback to rootful Podman or Docker).
   - OpenPBS prerequisites (`qsub`, `qstat`, `/etc/pbs.conf`, `pbs_server`, service/role hints) without modifying or requiring live OpenPBS cluster mutations.
4. **Preserve Existing Workstation Behavior:**
   - Existing `cuprum status`, `doctor`, `platform`, and local IPC paths must continue functioning intact.
   - New read-only subcommands `cuprum hpc inventory` and `cuprum hpc preflight` expose structured JSON and human summaries safely offline or locally.

## 3. Out of Scope (Later Milestones H2–H8)

- Live OpenPBS job submission/cancellation (`H2`–`H3`)
- Workload execution inside PBS allocations (`H4`)
- Controller/agent mTLS gRPC daemons (`H5`)
- Remote SSH cluster installation or bootstrap (`H8`)
