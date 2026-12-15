# Implementation Plan: Stage 0.01 — Distribution-Agnostic Linux Platform & Architecture

**Track ID:** `distro-agnostic-linux-stage0_20261215`  
**Spec:** [spec.md](file:///d:/cuprum/conductor/tracks/distro-agnostic-linux-stage0_20261215/spec.md)  
**Created:** 2026-12-15  
**Status:** [x] Completed (All 6 Phases Implemented and Verified)

---

## Phase 1: Distribution-Agnostic Host, Libc & Kernel Capability Detection (`environment-engine`)

- Task 1.1: Create `core/rust/crates/environment-engine/src/linux_platform.rs` (exported via `environment-engine/src/lib.rs`) implementing:
  - `/etc/os-release` safe parser extracting `ID`, `ID_LIKE`, `NAME`, `VERSION_ID`, `VERSION_CODENAME`, and classifying `LinuxDistroFamily` (`DebianLike`, `RhelFedora`, `ArchLike`, `SuseLike`, `AlpineMusl`, `Gentoo`, `RaspberryPiOs`, `UnsupportedEmbedded`, `OtherLinux`).
  - Explicit rejection / Tier 3 classification of Android, ChromeOS, and unvalidated embedded Linux.
  - Multi-layer `LibcInfo` (`glibc` vs. `musl` + version detection via `ldd --version`, `getconf GNU_LIBC_VERSION`, `/lib/ld-musl-*`), `InitSystem` (`systemd`, `openrc`, `runit`, `sysvinit`, `s6`, `unknown`), `PackageManagerKind`, `ContainerRuntimeCapabilities`, and `HardwareCapabilities` (GPU, display server, `/dev/bus/usb`).
  - Kernel capability preflight (`KernelCapabilities`: user namespaces, UID/GID map, `/etc/subuid` & `/etc/subgid`, cgroups version & controllers, seccomp, overlayfs / `fuse-overlayfs`, netns, storage filesystem compatibility, SELinux/AppArmor status, rootless Podman `unshare id`).
  - `PlatformSupportTier` (`Tier1Tested`, `Tier2CapabilityCompatible`, `Tier3UnsupportedOrBlocked`) with exact blocking reasons & remediation hints.
- Task 1.2: Update `environment-engine/src/architecture.rs` and `src/lib.rs` so `probe_live_architecture()`, `evaluate_architecture_probe()`, `HostDiagnosticsReport`, and `WslDiagnostics` track `linux_platform: LinuxPlatformReport` cleanly across ALL WSL2/native Linux distros without requiring `/etc/debian_version` or Debian `"debian"` distro names. Preserve `ArchitecturePreflightGate` Stage 0 rules and keep backwards-compatible additive JSON fields.

## Phase 2: Distribution-Specific Package Manager Adapters & Runtime Provisioning (`cuprum-core`)

- Task 2.1: Create `core/rust/crates/cuprum-core/src/pkg_adapter.rs` defining `PackageManagerAdapter` trait (`check_installed`, `available_version`, `dependency_available`, `plan_install`, `install`, `upgrade`, `remove`) implemented safely via argument arrays (zero shell concatenation, zero `pip`/`npm`) for:
  - `AptAdapter` (Debian, Ubuntu, Linux Mint, Raspberry Pi OS)
  - `DnfAdapter` (Fedora, RHEL, Rocky Linux, AlmaLinux, CentOS Stream)
  - `PacmanAdapter` (Arch Linux, Manjaro)
  - `ZypperAdapter` (openSUSE Leap/Tumbleweed)
  - `ApkAdapter` (Alpine Linux)
  - `EmergeAdapter` (Gentoo)
  Each adapter validates both distribution family metadata AND executable presence before executing or planning host prerequisite installation.
- Task 2.2: Refactor `core/rust/crates/cuprum-core/src/provision.rs`:
  - Replace Debian-only `REQUIRED_DEBIAN_PACKAGES` / `dpkg_installed` / `apt-get` hardcoding with `inspect_linux_provision_status` and `install_missing_host_prerequisites` dispatching via `LinuxPlatformReport` + `PackageManagerAdapter`. Keep Debian helper wrappers non-breaking for existing callers.
  - Validate kernel & rootless Podman/Buildah/Skopeo readiness without silently falling back to Docker/Kubernetes.
  - Support optional `systemd` alongside non-systemd service/scheduler status (`cron` / OpenRC / foreground user daemon).
- Task 2.3: Update `cuprum-core/src/sessions.rs` (`os_release` / host distro context cleanly populated alongside nullable `debian_release`), `cuprum-core/src/lib.rs` (`architecture_report`, `doctor`, `health`), `ipc-server`, and `cuprum-cli` (`cuprum platform` / `cuprum doctor` / `cuprum architecture`).

## Phase 3: Tool-Specific OCI Base Selection, Schema Extension & SQLite v9

- Task 3.1: Extend `registry/schema/{tool.schema.json,tool-registry.schema.json}` with `platform_requirements`:
  - `container_base_distro` (`debian`, `ubuntu`, `fedora`, `rocky`, `alpine`, `upstream-oci`, etc.)
  - `container_base_image` (digest-pinned `@sha256:...` reference matching the tool's `environments/` Containerfile)
  - `required_libc` (`glibc`, `musl`, `any`)
  - `supported_host_distros` (`linux_any_capable` by default when containerized, with explicit constraints for host-bound tools)
  - `required_kernel_capabilities` (`user_namespaces`, `overlayfs`, `usb_passthrough`, `gui_display`, `gpu_compute`)
- Task 3.2: Audit and diversify `environments/` OCI Containerfiles where upstream justifies non-Debian bases (while preserving passing digest-pinned Debian/Micromamba containers where verified and enforcing glibc vs. musl checks, zero `pip`/`npm`, and `-march=native`-free portable flags). Update `build_registry_data.py`, `export_tool_catalog.py`, `generate_installation_docs.py`, and `validate_registry.py`.
- Task 3.3: Extend `tool-library/src/{tool_metadata.rs,compatibility.rs,installation_resolver.rs,registry.rs,update_discovery.rs}`, `execution-policy`, and `cuprum-core/src/migrations.rs` (SQLite schema **v9**):
  - `HostTargetSpec` holds canonical architecture, distro ID/family, libc, kernel capabilities, and platform tier; `assess_tool_compatibility` evaluates actual host kernel/container capability + tool container base + libc + Stage 0 architecture rather than blocking Fedora/Ubuntu/Arch/openSUSE/Alpine hosts for missing Debian.
  - SQLite v9 persists `host_distro_id`, `host_distro_family`, `host_libc`, `host_support_tier`, and `container_base_distro` in `tool_installations`.

## Phase 4: Distribution-Agnostic Linux Installer, Windows WSL2 Provisioner & Manifests

- Task 4.1: Update `dependencies/common-packages.yaml` to map Cuprum runtime prerequisites across `apt`, `dnf`, `pacman`, `zypper`, `apk`, and `emerge`.
- Task 4.2: Update `distribution/linux/{install.sh,update.sh,uninstall.sh}`, `distribution/common/{release-manifest.schema.json,release-manifest.template.json,package-release.sh}`, and `installer/provision-linux.sh` (keeping `installer/provision-debian13.sh` as compatibility delegator) to support `/etc/os-release` detection across all target Linux families, preflight kernel checks, distro-specific package installation, optional systemd (OpenRC/cron fallback when PID 1 != systemd), and clean Android/ChromeOS rejection.
- Task 4.3: Update `installer/windows/{Install-Cuprum.ps1,WslProvisioner.ps1,DependencyResolver.ps1,PackageInstaller.ps1,Preflight.ps1}` to detect and reuse any compatible WSL2 distro non-destructively (Debian, Ubuntu, Fedora, Rocky/Alma, Arch, openSUSE, Alpine) and provision prerequisites using that distro's native package manager.

## Phase 5: Multi-Distro Documentation & Track Updates

- Task 5.1: Create `docs/architecture/linux-platform-support.md` covering all 12 required architectural areas (host detection, kernel capabilities, Stage 0 architectures, glibc/musl, package adapters, Podman/Buildah, rootless runtime, tool-specific OCI selection, Tier 1/2/3 definitions, GPU/USB/GUI passthrough, WSL2, CI matrix).
- Task 5.2: Update `docs/tool-library/{architecture-detection.md,installation-engine.md,source-verification.md,registry-schema.md}`, regenerate `docs/tool-library/{installation-procedures.md,installation-commands.md}`, and update `conductor/{product.md,tech-stack.md}` removing Debian-only exclusivity claims while retaining Debian 13 as a Tier 1 tested platform.

## Phase 6: Distribution & Architecture Verification Matrix

- Task 6.1: Add unit & integration tests across Rust (`environment-engine`, `cuprum-core`, `tool-library`, `container-manager`) and Python (`tests/` + `interfaces/python/tests/`) covering:
  - `/etc/os-release` parsing & family mapping for Debian, Ubuntu, Mint, Fedora, RHEL, Rocky, Alma, CentOS Stream, Arch, Manjaro, openSUSE, Alpine, Gentoo, Raspberry Pi OS, plus Android/ChromeOS rejection.
  - glibc vs. musl detection, musl container rejection for glibc-only binaries, kernel capability failures (missing userns / subuid / overlayfs / cgroups), Tier 1 vs. Tier 2 vs. Tier 3 assignment, and non-systemd init fallback.
  - All 6 `PackageManagerAdapter` planning/detection tests + rootless Podman/Buildah/Skopeo checks without Docker fallback.
  - Tool-specific OCI selection, SQLite v9 migration/persistence, and distribution installer (`install.sh` + `WslProvisioner.ps1`) multi-distro tests.
- Task 6.2: Run container/native tests where available (WSL2 Debian 13.5 host, plus live rootless Podman container verification across Fedora / Ubuntu / Rocky / Alpine / Arch userspaces where reachable, and `.github/workflows/ci.yml` matrix updates), honestly reporting every tested vs. capability-compatible vs. runner-blocked combination (`arm64` native hardware, bare-metal non-Debian hosts).
