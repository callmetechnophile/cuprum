# Cuprum P0 Architecture and Provisioning Remediation — Phase 0 Baseline Report

- **Date:** 2026-12-15
- **Repository:** `d:\cuprum` (`https://github.com/callmetechnophile/cuprum`)
- **Branch:** `main`
- **HEAD Commit:** `5f170a3b0bbbfa87a5cc6f8735cb57e137f7c5c27fc14c43fcdad2eb62395213` (`feat(tool-library): verify 30/32 tools, eliminate pip/npm, add OVITO/Saleae/batch updates`)
- **Uncommitted Working Tree:** 70 dirty/untracked entries from prior Stage 0 (`architecture-preflight-stage0_20261215`) and Stage 0.01 (`distro-agnostic-linux-stage0_20261215`) work across `.github/workflows/ci.yml`, `conductor/`, `core/rust/crates/*`, `dependencies/common-packages.yaml`, `distribution/`, `docs/`, `environments/`, `installer/`, `registry/`, and `tests/integration/`. **Preserved intact.**
- **Existing Branches:** `main`, `feat/local-web-registration`, `fix/audit-remediation`, `fix/full-system-remediation`, `fix/production-readiness`, `fix/system-integration`.

---

## 1. Executive Summary of Baseline State

Prior Stage 0 / Stage 0.01 work introduced initial Linux distro discovery (`environment-engine/src/linux_platform.rs`), architecture detection (`environment-engine/src/architecture.rs`), package adapters (`cuprum-core/src/pkg_adapter.rs`, `cuprum-core/src/provision.rs`), Alpine `typst`/`k3s` Containerfiles, and multi-distro CI scaffolding. However, forensic inspection across the Rust workspace, registry schemas/catalogs, Containerfiles, installers, SQLite migrations, CI workflows, and documentation confirmed critical P0 structural, security, and correctness gaps across **all nine P0 domains (P0-01 through P0-09)**:

1. **Fragmented host/platform state & fabricated WSL2 probes** (P0-01)
2. **Incomplete ABI/emulation/arm-variant detection & string mismatches** (P0-02)
3. **Raw boolean capability checks that miss real kernel/runtime constraints & faked WSL2 capabilities** (P0-03)
4. **Missing OCI immutable identities (`image_id`, `manifest_digest`, `repo_digests`), fake `"local-built"` / `"local-untagged"` tags, unpinned bases, and empty registry SHA-256 digests** (P0-04)
5. **Split-brain installer (`cuprum-core/src/installer.rs` vs `tool-library/src/installation_resolver.rs`) and split-brain SQLite registries (`installed_tools` in `cuprum.sqlite` vs `tool_installations` in `cuprum_state.sqlite`), zero concurrency locking, un-enforced storage budget cleanup, and destructive rollback bugs** (P0-05, P0-07, P0-08)
6. **Non-mandatory / unparsed runtime version verification and single-status conflation** (P0-06)
7. **Category image sibling pollution (`localhost/<category_image>:latest` clobbering & `plan_podman_run` mismatch)** (P0-07)
8. **Permissive/mocked CI (`continue-on-error: true` on `cargo audit` & `pip-audit`, no `--locked`, mocked `#!/bin/sh` binaries in `linux-distro-matrix`, skipped tool Containerfiles) and stale documentation (`README.md`, `deployment-model.md`, missing docs)** (P0-09)

---

## 2. Confirmed P0 Defect Inventory (Observed Evidence)

### P0-01 — Host Operating System Abstraction & Package Manager Reliability
- **Fragmented Platform Models:** Host/platform state is scattered across five disconnected structures (`HostDiagnosticsReport`, `LocalEnvironmentSnapshot`, `WslDiagnostics`, `ArchitectureReport`, `LinuxPlatformReport`) with no canonical `HostPlatform` model.
- **Hardcoded/Fabricated WSL2 Probes (`environment-engine/src/linux_platform.rs`):** When running on Windows (`cfg!(windows)`), the WSL2 probe hardcodes guest `libc.kind` (guessing `"musl"`/`"glibc"`), `user_namespaces_enabled: Some(true)`, `uid_gid_mapping_ok: true`, `subgid_configured`, `seccomp_supported: Some(true)`, `netns_supported: Some(true)`, `overlayfs_supported: Some(true)`, `storage_fs_type: Some("ext4")`, `lsm_mode: Some("none")`, and `rootless_podman_ok`, and ORs Windows host hints into guest fields instead of running an isolated probe inside WSL2.
- **Direct Windows Leakage (`environment-engine/src/lib.rs`):** `discover_local_environment` attempts Linux `/proc/*` reads and Windows-host `podman`/`buildah`/`nvidia-smi` checks directly on Windows.
- **Package Manager Adapter Gaps (`cuprum-core/src/pkg_adapter.rs`, `provision.rs`, `linux_platform.rs`):**
  - `LinuxPlatformReport` discards `available_package_bins` and keeps only one `PackageManagerKind`.
  - `is_installed` and `available_version` skip `validate_pkg_names`.
  - `simple_linux_pm_adapter!` omits `"--"` separator before package arguments, fails on empty package slices, and parses the first header line (`Name : ...`) as `available_version`.
  - `DnfAdapter` hardcodes `"dnf"` instead of supporting `microdnf` / `dnf5` (breaking minimal RHEL-family containers like `rockylinux:9-minimal`).
  - `EmergeAdapter` uses `equery` without verifying it in `select_verified_package_manager`.
  - No `refresh` trait method or partial-failure per-package reporting exists.
  - `provision.rs` skips package checks and returns `healthy: false` on Windows instead of probing WSL2; `install_missing_host_prerequisites` is not wired into CLI/IPC.

### P0-02 — Complete Architecture & ABI Detection
- **ARM Variant Conflation (`environment-engine/src/architecture.rs`):** `CanonicalArch::parse` maps `"armv6l"` / `"arm/v6"` into `Armel` (`linux/arm/v5`) rather than preserving distinct `arm/v6`.
- **Target Triple & Toolchain Blindness (`architecture.rs`):** `default_target_triple` hardcodes `-gnu` even when host/guest libc ABI is `musl`; `rustc -vV` is never probed.
- **Windows Emulation Hiding (`architecture.rs`):** `detect_windows_host_and_process_arch` overwrites `proc_resolved = host` whenever `IsWow64Process2` returns `proc_machine == 0`, hiding emulated x64 processes running on ARM64 Windows.
- **Live Architecture Probe Defects (`architecture.rs` vs `cuprum-core/src/lib.rs`):** `probe_live_architecture` hardcodes `exec_process_arch: None`, `container_emulation_enabled: false`, checks only `Host.Arch` on Windows `podman info`, defaults `target_distro` to `"Debian"`, and emits `exec_os = "linux-unavailable"` while `cuprum-core/src/lib.rs` checks `"debian-unavailable"`.
- **Installer/Schema Gaps:** `distribution/linux/install.sh`, `distribution/windows/install.ps1`, and `registry/schema/release.schema.json` (plus release manifest schema) reject valid 32-bit architectures beyond `amd64`/`arm64`.

### P0-03 — Runtime & Kernel Capability Assessment
- **Raw Boolean Model (`linux_platform.rs`):** Uses un-evidenced booleans instead of structured `RuntimeCapabilities` / `CapabilityStatus { status, detection_method, evidence, reason, remediable }`.
- **Inaccurate or Missing Kernel/Runtime Probes:**
  - Missing PID, mount, and IPC namespace probes.
  - `netns_supported` only tests `/proc/self/ns/net` path existence.
  - `uid_gid_mapping_ok` only tests `/proc/self/{uid,gid}_map` existence without validating mapping ranges.
  - `check_subid` accepts any `:` line in `/etc/subuid` / `/etc/subgid` instead of matching current username/UID.
  - `seccomp_supported` returns `Some(true)` even when `/proc/self/status` reports `Seccomp: 0`.
  - `cgroups` probe ignores rootless delegation/controllers.
  - `overlayfs` / `fuse-overlayfs` probe never checks `/dev/fuse` usability.
  - `lsm_mode` (SELinux/AppArmor) is never evaluated in `evaluate_linux_platform`.
  - `buildah` only checks `--version` in `container-manager` / `environment-engine` rather than running a harmless functional probe alongside Podman.
- **Missing Tool Workload Capabilities (`execution-policy/src/lib.rs`, `tool-library/src/compatibility.rs`):** `evaluate_local` ignores `gui_required`, `hardware_access` (USB/JTAG), and container network access; `compatibility.rs` ignores `"gpu"`, `"gui"`, and `"usb"` capabilities.

### P0-04 — OCI Image Platform, Base Pinnings & Identity
- **Lost Immutable Image Identity (`container-manager/src/lib.rs`):** `LocalImageInfo` discards `Id` and omits `image_id`, `manifest_digest`, and `repo_digests`. Locally built images report `Digest: <none>`, producing `digest: None` and fallback synthetic strings (`"local-built"`, `"local-untagged"`).
- **Direct `:latest` Build (`container-manager/src/lib.rs`):** `build_image_for_arch_with_args` builds directly onto `:latest` without `--iidfile` or temporary staging tags.
- **Registry & Containerfile Gaps:**
  - `registry/catalog/tools.json` currently has 0/137 `container_digest` populated and 0/137 `architecture_artifacts[].sha256` populated.
  - `export_tool_catalog.py` assigns category images rather than isolated per-tool/upstream OCI images where appropriate.
  - `build_registry_data.py` emits unpinned base image tags.
  - `Containerfile.optional` references unpinned `FROM localhost/...:latest`.
  - Multiple per-tool Containerfiles hardcode `x86_64`/`amd64` URLs without `TARGETARCH` handling.
  - Registry schemas omit `arm/v7` and `arm/v6` platforms.

### P0-05, P0-06, P0-07, P0-08 — Consolidation, Verification, Rollback, Concurrency & SQLite
- **Duplicate Installers:** Both `cuprum-core/src/installer.rs` (`ensure_tool_installed`, `ensure_tool_installed_for_arch`) and `tool-library/src/installation_resolver.rs` (`install_tool_with_options`) install tools with divergent verification, digest checks, tagging, and DB writes.
- **SQLite Split-Brain:** `CuprumEngine::open` initializes `cuprum.sqlite` (`registry-engine::installed_tools`) alongside `cuprum_state.sqlite` (`tool_installations`, unused `container_images`, `tool_version_state`), causing `version-discovery-engine`, `ipc-server`, and CLI commands to diverge. No v10 schema migration exists.
- **Destructive Rollback (`container-manager/src/lib.rs`):** `restore_image_tag` deletes `backup_ref` before checking whether `podman tag` succeeded; `restore_image_tag_for_arch` ignores inspect failures; failed initial builds leave untagged/dangling broken `:latest` images; `installation_resolver.rs` ignores rollback errors (`let _ = restore_image_tag_for_arch(...)`).
- **Unverified / Fallback Versions (`installer.rs`, `installation_resolver.rs`, `container-manager`):** Recorded `installed_version` falls back to catalog `pinned_version` or `latest_stable` without extracting and comparing the real installed software version from `verification_command`; `verify_tool_in_image` truncates stdout to 120 chars; empty/missing `verification_command` can succeed silently in `installer.rs`.
- **Category Image Sibling Pollution (`container-manager/src/lib.rs`):** `plan_podman_run` and `inspect_tool_status` resolve to `localhost/<category_image>:latest` even when per-tool Containerfiles build `localhost/cuprum-tool-<id>:latest`; sibling tools sharing a category image clobber each other (`ARG TOOL_VERSION` ignored).
- **Concurrency & Storage Budget Gaps:** No per-tool or per-image lock protects concurrent installs/updates/rollbacks/SQLite commits; multi-table updates lack transactions; `storage-manager` 50 GB budget and `podman_cache` pruning in `cuprum-core` are disconnected from tool installation.
- **Update Discovery Gaps (`tool-library/src/update_discovery.rs`):** Skips `VersionComparison::Newer` and empty `verification_command` checks; `execute_plan` checks `"pro"` literal string instead of `edition.requires_license`.

### P0-09 — CI/CD Security Gates & Documentation Gaps
- **Weak CI Enforcement (`.github/workflows/ci.yml`):**
  - `cargo audit` and `pip-audit` run with `continue-on-error: true`.
  - `cargo build` and `cargo test` omit `--locked`.
  - Containerfile digest check (`for cf in environments/*/Containerfile`) skips all `environments/*/tools/*.Containerfile` and `Containerfile.optional`.
  - `linux-distro-matrix` creates stub `#!/bin/sh` executables and skips real packages/doctor/Rust compilation/Podman checks.
  - `release.yml` omits security audits.
- **Documentation Contradictions & Missing Files:**
  - `README.md` and `docs/architecture/deployment-model.md` still retain Debian-13-only host claims.
  - Missing required P0 docs: `docs/architecture/container-runtime.md`, `docs/architecture/architecture-detection.md` (currently under `docs/tool-library/architecture-detection.md`), `docs/tool-library/verification-policy.md`.
  - Required docs to update: `docs/architecture/linux-platform-support.md`, `docs/tool-library/architecture.md`, `docs/tool-library/installation-procedures.md`, `docs/tool-library/installation-commands.md`, `docs/tool-library/update-policy.md`.

---

## 3. Target Workspace Components & Preserved Assets

- **Preserved Intact:**
  - Git history, `LICENSE`, `main` branch + uncommitted Stage 0/0.01 foundation (`linux_platform.rs`, `architecture.rs`, `pkg_adapter.rs`, `provision-linux.sh`, `typst`/`k3s` Alpine Containerfiles, SQLite v9 baseline).
  - Windows 11 + WSL2 launcher, PowerShell Administrator installer (`installer/windows/`), and Debian WSL2 execution path.
  - Rust authoritative control plane vs Python external-only adapter separation (Google Drive OAuth/Picker/Sync, Google Colab CLI).
  - ANSYS and COMSOL externally managed exclusion rule.
- **Primary Remediation Targets:**
  - Rust crates: `environment-engine`, `container-manager`, `tool-library`, `cuprum-core`, `registry-engine`, `version-discovery-engine`, `execution-policy`, `storage-manager`, `resolver-engine`, `ipc-server`, `cuprum-cli`.
  - Registry & Containerfiles: `registry/schema/*.schema.json`, `registry/catalog/*.json`, `registry/data/electronics-tools.json`, registry generator/validation scripts, `environments/**/Containerfile*`.
  - CI, Installers & Distribution: `.github/workflows/{ci,release}.yml`, `distribution/{linux,windows,common}/*`, `installer/*`.
  - Documentation & Evidence: Section 13 docs + `README.md`, and 6 P0 evidence reports in `reports/p0/`.
