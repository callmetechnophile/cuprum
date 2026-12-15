# Stage 0.01 — Distribution-Agnostic Linux Platform & Architecture

Cuprum operates as a **distribution-agnostic Linux control plane** paired with **tool-specific rootless OCI containers** (`podman` + `buildah` + `skopeo`). Debian 13 (`debian-13-trixie`) remains a **Tier 1 (Tested)** reference platform, not an exclusive host requirement.

---

## 1. Three-Layer Architectural Separation

| Layer | Responsibility | Authoritative Implementation |
|---|---|---|
| **Layer A — Host Operating System** | `HostPlatform` Linux distribution family, `glibc`/`musl`, init system (`systemd`, `openrc`, `runit`, `sysvinit`, `s6`, `unknown`), kernel `RuntimeCapabilities`, Windows 11 + WSL2 guest | `environment-engine/src/linux_platform.rs`, `architecture.rs` |
| **Layer B — Cuprum Rust Core** | Authoritative control plane, SQLite v10 state, hardware/workload analysis, compute routing, Podman/Buildah process supervision, host-only package adapter | `cuprum-core/src/{lib.rs,pkg_adapter.rs,provision.rs,migrations.rs}`, `ipc-server`, `cuprum-cli` |
| **Layer C — Tool Execution Containers** | Per-tool upstream-justified OCI userspace (`debian:trixie-slim`, `ubuntu:24.04`, `alpine:3.21`, `fedora:41`, `rockylinux:9-minimal`, `openroad/orfs`, `espressif/idf`, `zephyrproject-rtos/ci`, `mermaid-cli`), digest-pinned (`@sha256:...`) | `environments/**/Containerfile*`, `tool-library/src/compatibility.rs` |

---

## 2. Dynamic Host Discovery (`cuprum platform`)

Cuprum never infers compatibility from distribution name alone:
- Parses `/etc/os-release` (`ID`, `ID_LIKE`, `NAME`, `PRETTY_NAME`, `VERSION_ID`, `VERSION_CODENAME`).
- Normalizes `uname -m`, process ABI, and distribution package architecture (`dpkg`, `rpm`, `apk`, `pacman`) via Stage 0 canonical identifiers (`amd64`, `arm64`, `386`, `armhf`, `armel`).
- Detects `libc` (`glibc` vs. `musl`) via `ldd --version` and library linker path checks.
- Detects init system (PID 1 `/proc/1/comm` & `/run/systemd/system`) and treats `systemd` as optional (non-systemd hosts use manual or `cron` fallback without failing setup).
- Flags Android, ChromeOS, and unvalidated embedded kernels cleanly as **Tier 3 (Unsupported / Blocked)**.

---

## 3. Kernel Capability Preflight

Before provisioning or running containerized tools, `evaluate_linux_platform` validates actual kernel features:
- User namespaces (`unprivileged_userns_clone`, `/proc/self/ns/user`)
- UID/GID mappings and `/etc/subuid` / `/etc/subgid` ranges
- Cgroups version (`cgroup2`) and active controllers
- Seccomp filter support and network namespace support
- OverlayFS / `fuse-overlayfs` storage compatibility and host filesystem support
- LSM mode (SELinux / AppArmor)
- Podman + Buildah + Skopeo availability and rootless execution (`podman unshare`)
- Hardware accelerators: GPU/CUDA, GUI display (Wayland/X11/WSLg), USB/serial passthrough

---

## 4. Host Support Tiers (Honest Verification Boundaries)

| Tier | Criteria | Current Evidence Classification |
|---|---|---|
| **Tier 1 (Tested)** | Full Rust + Python + rootless Podman + Containerfile suite executed and passed on this `(distro, version, arch)` tuple | Debian 13 (`amd64`, native & WSL2) |
| **Tier 2 (Capability-Compatible)** | Supported Linux family (`Ubuntu`, `Mint`, `Fedora`, `RHEL`/`Rocky`/`Alma`/`CentOS`, `Arch`/`Manjaro`, `openSUSE`, `Alpine`, `Gentoo`, `Raspberry Pi OS`), validated package manager + kernel userns/overlayfs/cgroups | Matrix-tested detection/adapters (5 OCI distros executed locally in rootless Podman: Debian, Ubuntu, Fedora, Rocky 9 Minimal, Alpine 3.21; Arch & openSUSE Leap configured for CI); full native VM/ARM64 hardware verification requires dedicated runners |
| **Tier 3 (Unsupported / Blocked)** | Android, ChromeOS, unvalidated embedded Linux, or missing mandatory kernel capabilities (`user_namespaces` disabled, no `fuse-overlayfs`/overlay, unknown arch) | Rejected fail-closed with explicit capability remediation guidance |

---

## 5. Host Package Manager Adapters (`pkg_adapter.rs`)

Cuprum isolates host package installation strictly to shared runtime prerequisites (`podman`, `buildah`, `skopeo`, `uidmap`/`shadow`, `slirp4netns`, `fuse-overlayfs`, `sqlite`, `python3`, `git`, `curl`, `ca-certificates`) via `PackageManagerAdapter`:
- **Debian / Ubuntu / Mint / Pop!_OS / Raspberry Pi OS:** `AptAdapter` (`apt-get`, `dpkg-query`)
- **Fedora / RHEL / Rocky / AlmaLinux / CentOS Stream:** `DnfAdapter` (auto-probing `dnf5`, `dnf`, `microdnf`, `yum` + `rpm`)
- **Arch Linux / Manjaro / EndeavourOS:** `PacmanAdapter` (`pacman`)
- **openSUSE / SLES:** `ZypperAdapter` (`zypper`, `rpm`)
- **Alpine Linux (`musl`):** `ApkAdapter` (`apk`)
- **Void Linux:** `XbpsAdapter` (`xbps-install`, `xbps-query`)
- **Gentoo:** `EmergeAdapter` (`emerge`)
- **Nix / NixOS:** Detected (`PackageManagerKind::Nix`), immutable store classification without mutating global system closures

Rules enforced in `pkg_adapter.rs`:
- Uses direct `Command` argument vectors (no unsafe shell string interpolation).
- Never invokes `pip`, `pip3`, or `npm`.
- Never silently falls back from Podman/Buildah to Docker or Kubernetes.
- Privilege escalation occurs only for OS-package operations under explicit confirmation.

---

## 6. Tool-Specific OCI Bases & `libc` Compatibility

- Each tool may specify `platform_requirements` (`container_base_distro`, `container_base_image`, `required_libc`, `supported_host_distros`, `required_kernel_capabilities`) inside `registry/data/electronics-tools.json` and `registry/catalog/tools.json`.
- Containerized tools run inside their upstream-justified OCI base (`debian:trixie-slim`, `alpine:3.21` for verified static/`musl` tools like `typst`, `k3s`, `mermaid_cli`, `openroad/orfs` [Ubuntu], `espressif/idf` [Ubuntu], `ghcr.io/zephyrproject-rtos/ci` [Ubuntu]) regardless of which Tier 1/2 Linux distro runs on the host.
- Native host binaries enforce strict `libc` matching (`assess_host_binary_libc_compatibility`): dynamically linked `glibc` binaries cannot run bare-metal in a `musl` host userspace without container isolation.

---

## 7. Multi-Distro Provisioning, Windows WSL2 & Backup Recovery

- **Linux Installer (`distribution/linux/install.sh` & `installer/provision-linux.sh`):** Auto-detects `/etc/os-release`, blocks Android/ChromeOS, checks kernel capabilities, provisions runtime dependencies through the host package manager, configures `/opt/cuprum/venv` cleanly, and skips `systemd` enablement safely when PID 1 is non-systemd.
- **Windows 11 + WSL2 (`installer/windows/WslProvisioner.ps1`, `distribution/windows/install.ps1`):** Non-destructively detects and reuses any compatible WSL2 Linux distro (`Debian`, `Ubuntu`, `Fedora`, `Rocky`, `AlmaLinux`, `Arch`, `openSUSE`, `Alpine`), without overwriting user distributions.
- **SQLite v10 (`cuprum-core/src/migrations.rs` & `tool-library/src/registry.rs`):** Persists `host_distro_id`, `host_distro_family`, `host_libc`, `host_support_tier`, `container_base_distro`, immutable `image_id` / `manifest_digest`, `verified_version_output`, `verification_status_json`, `reconcile_needed`, `sessions.os_release`, and non-destructive legacy `installed_tools` consolidation with pre-migration backups before schema upgrades.
