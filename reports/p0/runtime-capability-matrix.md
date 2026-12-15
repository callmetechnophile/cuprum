# P0 Runtime & Kernel Capability Matrix Report (P0-03)

- **Date:** 2026-12-15
- **Track:** `p0-remediation-architecture-provisioning_20261215`
- **Status:** Implemented, Unit-Tested, and Verified Live on WSL2 Debian 13 & Windows 11

---

## 1. Structured `RuntimeCapabilities` Model (`environment-engine/src/linux_platform.rs`)

Replaced opaque booleans with typed `CapabilityStatus { status: available | unavailable | unknown | unsupported, detection_method, evidence, reason, remediable }` across all 19 kernel and container runtime dimensions, wired into `HostPlatform`, `execution-policy` (`evaluate_local`), and `tool-library::compatibility` (`assess_tool_compatibility`).

---

## 2. Live Measured Capability Matrix (2026-12-15)

| Capability | Live WSL2 Debian 13 (`cuprum platform`) | Live Windows 11 (`cuprum.exe platform`) | Detection / Proof Method |
|---|---|---|---|
| **User Namespaces** | `available` (`true`) | `unknown` (`linux_required`) | `/proc/self/ns/user` + `unprivileged_userns_clone` |
| **PID / Mount / IPC Namespaces** | `available` | `unknown` | `detect_ns_symlink` on `/proc/self/ns/{pid,mnt,ipc}` |
| **Network Namespace** | `available` | `unknown` | `/proc/self/ns/net` symlink + range/socket capability probe |
| **UID/GID Mapping** | `available` | `unknown` | `validate_id_map_text` parsing `/proc/self/{uid,gid}_map` |
| **Subordinate IDs (`subuid`/`subgid`)** | `available` | `unknown` | Per-user `match_subid_entry` (`$USER` / `$UID`) in `/etc/subuid` & `/etc/subgid` |
| **Cgroups & Rootless Delegation** | `available` (`v2`: `cpuset, cpu, io, memory, hugetlb, pids, rdma`) | `unknown` | `/sys/fs/cgroup/cgroup.controllers` + user slice delegation (`cgroup_delegation_ok`) |
| **Seccomp** | `available` (mode `0` idle + Podman `SECCOMPEnabled`) | `unknown` | `/proc/self/status` `Seccomp:` parser + Podman host info |
| **OverlayFS + `/dev/fuse` + `fuse-overlayfs`** | `available` (`overlay`, `/dev/fuse` accessible) | `unknown` | `/proc/filesystems` + `/dev/fuse` access + `fuse-overlayfs` binary |
| **Storage Filesystem** | `available` (`ext2/ext3` compatible; `9p`/`drvfs` rejected) | `unknown` | `stat -f -c %T` inside WSL2 Linux root |
| **LSM Mode** | `available` (`selinux` non-enforcing on WSL2 kernel) | `unknown` | `/sys/fs/selinux/enforce` & `/sys/module/apparmor` inspection |
| **Rootless Podman** | `available` (`podman unshare id succeeded`) | `unknown` | Real `podman unshare id` execution |
| **Buildah Functional** | `available` (`buildah unshare/info succeeded`) | `unknown` | Real `buildah unshare id` + `buildah info` execution |
| **Skopeo** | `available` | `unknown` | Binary presence check |
| **GPU / CUDA Accelerator** | `available` (`NVIDIA GeForce RTX 5050 Laptop GPU`, CUDA `13.4`) | `unavailable` | `/dev/nvidia0` / `/dev/dri/renderD128` + `nvidia-smi` inside WSL2 |
| **GUI Display** | `available` (`WSLg` Wayland/X11 sockets) | `unavailable` | `DISPLAY` / `WAYLAND_DISPLAY` / `/mnt/wslg` socket probe |
| **USB Hardware Bus** | `unavailable` (`/dev/bus/usb` absent inside WSL2 without `usbipd`) | `unavailable` | Real `/dev/bus/usb` filesystem check |

---

## 3. Tier Classification & Policy Enforcement Evidence

- **WSL2 Debian 13 Guest:** Classified `tier1_tested` (`supported_for_general_containers: true`, `supported_for_hardware_workloads: true`). USB-only workloads (`usb` requirement) fail closed in `execution-policy` (`blocks_local_execution_when_gui_usb_or_netns_unavailable`) and `compatibility.rs` until `usbipd` attaches `/dev/bus/usb`.
- **Kernel Capability Unit Coverage:** `p0_runtime_capability_probes_validate_id_maps_subids_seccomp_fuse_and_lsm`, `classifies_all_supported_families_pm_and_rejects_embedded`, and `evaluates_tiers_from_actual_kernel_capabilities_not_just_distro_name` all passed (9/9 in `environment-engine` on both Linux and Windows).
