# Specification: Stage 0.01 — Distribution-Agnostic Linux Platform & Architecture

## 1. Purpose

Eliminate Cuprum's hardcoded Debian 13 host execution assumption while keeping Debian 13 (Trixie) fully supported as a Tier 1 tested host and container platform. Cuprum must strictly separate:

- **Layer A — Host OS**: Native Linux distributions (Debian, Ubuntu, Linux Mint, Fedora, RHEL, Rocky Linux, AlmaLinux, CentOS Stream, Arch Linux, Manjaro, openSUSE, Alpine Linux, Gentoo, Raspberry Pi OS, etc.) and Windows 11 + WSL2 with any validated Linux guest distribution. Exclude Android, ChromeOS, and unvalidated embedded Linux from automatic full support.
- **Layer B — Rust Control Plane**: Distribution-agnostic `cuprum-core`, `environment-engine`, `provision`, `tool-library`, `ipc-server`, and `cuprum-cli` operating over standard Linux kernel/proc/sysfs interfaces, optional systemd with non-systemd fallback, and distribution-specific package-manager adapters strictly for host runtime prerequisites.
- **Layer C — Tool Execution Containers**: Per-tool OCI userspaces (Debian, Ubuntu, Fedora, Rocky/AlmaLinux, Alpine musl where compatible, or upstream OCI images) chosen from verified upstream requirements, glibc vs. musl constraints, and digest-pinned base images, built and executed natively via Podman/Buildah/Skopeo for the validated Stage 0 architecture (`amd64`, `arm64`, `386`, `armhf`, `armel`, `noarch`).

## 2. Architecture Audit Gaps Addressed

1. `environment-engine` (`lib.rs`, `architecture.rs`): Currently anchors WSL2 discovery on `debian_status` (`/etc/debian_version`), names fields `debian_release`, and skips independent kernel capability, libc (`glibc` vs. `musl`), init system (`systemd` vs. OpenRC/runit/sysvinit/s6), LSM (SELinux/AppArmor), and distribution compatibility tier probing.
2. `cuprum-core/src/provision.rs`: Hardcodes `REQUIRED_DEBIAN_PACKAGES`, `dpkg-query`, and `apt-get` instead of dispatching across validated distribution family package managers (`apt`, `dnf`, `pacman`, `zypper`, `apk`, `emerge`) and verifying Linux kernel capabilities (`unprivileged_userns_clone`, `/etc/subuid`, `/etc/subgid`, cgroups v2/v1 controllers, seccomp, netns, overlayfs/`fuse-overlayfs`, `podman unshare id`).
3. `tool-library` (`compatibility.rs`, `tool_metadata.rs`, `installation_resolver.rs`, `registry.rs`) & `cuprum-core/src/migrations.rs`: `assess_tool_compatibility` blocks any non-Debian host via `debian_versions`; SQLite `tool_installations` & `sessions` lack distribution family, libc, compatibility tier, and tool container base distro metadata.
4. `registry/` & `environments/`: Catalog records lack structured `container_base` / `required_libc` / `required_kernel_capabilities` / `supported_host_distros` fields, and `environments/` uses Debian/Micromamba base images uniformly even where upstream RPM/Fedora/Ubuntu/Alpine or official upstream OCI images are better justified.
5. `distribution/linux/{install.sh,update.sh,uninstall.sh}`, `installer/provision-debian13.sh`, `installer/windows/`, `dependencies/`: Hardcode `ID == debian`, `apt-get`, `systemctl`, and `common_debian_apt_packages`.
6. `.github/workflows/ci.yml` & test suite: Only runs live container tests on Debian 13 + Ubuntu host build; needs distribution capability & container matrix coverage plus clear Tier 1 / Tier 2 / Tier 3 honest reporting.

## 3. Core Functional Contracts

- **Distribution Detection & Honest Tiers**:
  - `Tier 1 (Tested)`: Distribution + architecture + rootless Podman/Buildah + installation/verification actually passed tests.
  - `Tier 2 (CapabilityCompatible)`: Kernel, libc, package manager, and rootless container capabilities verified, not yet full native CI suite.
  - `Tier 3 (UnsupportedOrBlocked)`: Missing userns/subuid/cgroups/overlayfs/Podman/architecture, or Android/ChromeOS/embedded OS; fails closed with exact missing prerequisite and remediation guidance.
- **Package-Manager Adapters**:
  - `AptAdapter`, `DnfAdapter`, `PacmanAdapter`, `ZypperAdapter`, `ApkAdapter`, `EmergeAdapter` gated on BOTH `/etc/os-release` identity (`ID`/`ID_LIKE`) AND verified binary presence. Support `check_installed`, `available_version`, `dependency_available`, `plan_install`, `install` (explicit user authorization only), `upgrade`, `remove`, and structured exit/error reporting. Never invoke `pip` or `npm`.
- **Container Runtime Abstraction**:
  - Podman + Buildah + Skopeo required; never silently fall back to Docker or Kubernetes. Optional `systemd` timer scheduling with non-systemd (`cron` / user daemon scheduler) fallback.
- **Tool-Specific OCI Selection**:
  - Match tool upstream package format (`deb` -> Debian/Ubuntu, `rpm` -> Fedora/Rocky/Alma, `apk`/static -> Alpine musl if glibc-free, official upstream OCI -> digest-pinned OCI image). Never mix package managers across distributions unless documented and reproducible. Block glibc-only binaries from musl images unless a validated compatibility layer exists.
