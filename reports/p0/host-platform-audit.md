# P0 Host Platform & Package Manager Audit Report (P0-01)

- **Date:** 2026-12-15
- **Track:** `p0-remediation-architecture-provisioning_20261215`
- **Status:** Implemented, Unit-Tested, Integration-Tested, and Verified on Live Hosts (WSL2 Debian 13 + Windows 11); Tier 2 Multi-Distro Native VMs Deferred to Hardware/CI Runners

---

## 1. Consolidated `HostPlatform` Model

Host/platform state previously fragmented across `HostDiagnosticsReport`, `LocalEnvironmentSnapshot`, `WslDiagnostics`, `ArchitectureReport`, and `LinuxPlatformReport` now projects into a single authoritative `environment_engine::HostPlatform` structure:

- **Fields:** `host_os`, `host_architecture`, `process_architecture`, `execution_architecture`, `execution_environment`, `wsl_distro_name`, `distro_id`, `distro_name`, `distro_pretty_name`, `distro_version`, `distro_family`, `libc`, `package_architecture`, `init_system`, `primary_package_manager`, `package_managers` (sorted full list), `support_tier`, `tier_label`, `tier_reason`, and `cpu_capabilities`.
- **Exposed Surfaces:** `HostDiagnosticsReport.host_platform`, `cuprum doctor`, `cuprum platform`, and IPC `environment.host_platform` (`ipc-server`).
- **Windows / Linux Separation (`environment-engine/src/{lib.rs,linux_platform.rs}`):** Eliminated all hardcoded/fabricated WSL2 booleans (`libc`, `user_namespaces_enabled`, `uid_gid_mapping_ok`, `seccomp_supported`, `netns_supported`, `overlayfs_supported`, `storage_fs_type`, `lsm_mode`) and stopped probing `/proc/*` or Windows-host `podman`/`buildah`/`nvidia-smi` under `cfg!(windows)`.

---

## 2. Live Observed CLI Outputs

### 2.1 Live WSL2 Debian 13 Guest (`cuprumd` + `cuprum` over UDS)

- `os_release`: `id = "debian"`, `pretty_name = "Debian GNU/Linux 13 (trixie)"`, `version_id = "13"`, `version_codename = "trixie"`
- `family`: `"debian_like"`, `host_kind`: `"wsl2_linux"`, `wsl_distro_name`: `"Debian"`, `init_system`: `"systemd"`
- `libc`: `{ kind: "glibc", version: "2.41", detection_method: "ldd" }`
- `package_manager`: `"apt"`, `package_managers`: `["apt"]`, `available_package_bins`: `["apt-get", "dpkg-query", "apt-cache"]`
- `support_tier`: `"tier1_tested"` (`"Tier 1 — Tested"`)
- `provision`: All 14 shared host packages (`podman`, `buildah`, `skopeo`, `uidmap`, `passt`, `slirp4netns`, `fuse-overlayfs`, `sqlite3`, `python3`, `python3-venv`, `python3-pip`, `git`, `curl`, `ca-certificates`) verified `installed: true`, `missing_packages: []`, `privileged_action_required: false`.

### 2.2 Live Windows 11 Host (`cuprumd.exe` + `cuprum.exe` over Named Pipe)

- `host`: `{ os: "windows", architecture: "amd64", process_architecture: "amd64", emulated_process: false, native_detection_method: "win32:IsWow64Process2" }`
- When WSL2 guest probing does not execute or returns unavailable inside an unbridged Windows process, `cuprumd.exe` reports fail-closed honesty rather than fabricating Linux facts:
  - `execution`: `{ os: "linux-unavailable", kernel_architecture: "undetected", abi: "unknown" }`
  - `host_platform`: `{ host_os: "windows", execution_environment: "windows_host_without_wsl2", distro_id: "unknown", package_manager: "unknown", support_tier: "tier3_unsupported_or_blocked" }`
  - `doctor.checks[linux_execution_platform]`: `WARNING` (`wsl_preferred=Some("Debian")`, capabilities unverified from Windows process).

---

## 3. Hardened `HostPackageManager` Adapters (`cuprum-core/src/pkg_adapter.rs`)

| Adapter | Package Manager Family | Security & Reliability Controls Verified |
|---|---|---|
| `AptAdapter` | Debian, Ubuntu, Mint, Pop!_OS, Raspberry Pi OS | `validate_pkg_names`, `--` separator, empty-slice no-op, `refresh()`, per-package `partial_failure`, `apt-cache` parsed `available_version` |
| `DnfAdapter` | Fedora, RHEL, Rocky, AlmaLinux, CentOS Stream | Runtime binary priority `dnf5` -> `dnf` -> `microdnf` -> `yum`, `rpm -q` / `repoquery` fallback (`microdnf` verified in unit tests) |
| `PacmanAdapter` | Arch Linux, Manjaro, EndeavourOS | `pacman -Sy`, `-Qi`, `-Si`, `--noconfirm --needed`, `--` separator |
| `ZypperAdapter` | openSUSE, SLES | `zypper --non-interactive`, `rpm -q`, parsed `Version :` header exclusion |
| `ApkAdapter` | Alpine Linux (`musl`) | `apk update`, `apk add --no-cache`, `apk info -e` / `apk search` |
| `XbpsAdapter` | Void Linux | `xbps-install -Sy`, `xbps-query` |
| `EmergeAdapter` | Gentoo | Explicit `equery` binary check before `available_version` queries, `--` guard |

- **Privilege & Provision Wiring:** `provision_install_prerequisites` IPC op and `cuprum provision install-prereqs --approve` wire prerequisite installation cleanly behind explicit confirmation (`approve_privilege`), while `provision.rs` uses read-only WSL2 guest package queries when invoked under `cfg!(windows)`.

---

## 4. Verification Classification

| Claim | Verification Class | Evidence |
|---|---|---|
| Unified `HostPlatform` serialization & non-fabricated Windows/WSL2 split | **Unit & Integration Tested** | `environment-engine` 9/9 passed on WSL2 & Windows |
| Package adapter validation, `microdnf`/`dnf5`/`xbps`/`apk`/`zypper` selection & parsing | **Unit Tested** | `cuprum-core::pkg_adapter::tests` passed (`microdnf_and_version_parsers_work_correctly`, `selects_right_adapter_for_all_families_and_gates_privileges`) |
| Live Debian 13 WSL2 detection & package readiness (`apt`, `glibc 2.41`, `systemd`, 14 prereqs) | **Verified Live** | `cuprumd` + `cuprum {platform,doctor,provision}` live WSL2 run |
| Full bare-metal Tier 2 OS runs (`Fedora`, `Rocky 9`, `Arch`, `openSUSE`, `Alpine`, `Void`) | **Blocked Locally (Linux Distro Containers Tested in CI Matrix)** | Tested in unit classifiers locally; live OS execution requires Linux container runners in `.github/workflows/ci.yml` (`linux-distro-matrix`) |
