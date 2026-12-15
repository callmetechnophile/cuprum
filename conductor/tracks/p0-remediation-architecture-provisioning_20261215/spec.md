# Specification: Cuprum P0 Architecture and Provisioning Remediation

## 1. Scope & Non-Negotiable Constraints

Resolve all nine P0 platform, architecture-detection, runtime-capability, OCI identity, tool-provisioning, verification, rollback, SQLite consistency, and CI/testing blockers strictly within the P0 boundary:
1. Linux-distribution agnostic host control plane with multi-distro OCI tool userspaces (retaining Debian 13 as a supported distribution and preserving Windows 11 + WSL2 support).
2. Rust remains sole local control plane (`SQLite`, Podman/Buildah, packages, hardware, capabilities, installs, rollback); Python remains strictly external API adapter (Google Drive & Google Colab).
3. Zero `pip`/`npm` installation for engineering tool products; upstream-supported package managers, binaries, or reproducible Containerfiles only.
4. Zero fake capabilities, synthetic digests (`"local-built"`, `"local-untagged"`), unverified fallback versions, or `continue-on-error` security bypasses.
5. Preserve all uncommitted Stage 0/0.01 work, existing SQLite user data, Git history, and `LICENSE`. Do not push to GitHub.

## 2. Requirements by P0 Deliverable

### P0-01: Host OS Abstraction & Package Adapters
- Unify host identity into canonical `HostPlatform` (OS, distribution, version, family, libc ABI & version, init system, host/WSL2 execution mode, support tier `Tier 1/2/3`, package managers).
- Eliminate fabricated Windows-side WSL2 kernel/libc booleans and direct Windows-host `/proc` or Podman leakage; run real isolated diagnostics inside WSL2 guest.
- Upgrade `HostPackageManager`: support `apt`, `dnf`/`microdnf`/`dnf5`, `yum`, `pacman`, `zypper`, `apk`, `emerge`, `xbps`, `nix` via strict argument arrays with zero shell interpolation, `validate_pkg_names`, `--` separator, explicit `refresh`, `is_installed`, real `available_version` parsing, per-package partial-failure reporting, and CLI/IPC integration for `provision.rs`.

### P0-02: Complete Architecture & ABI Detection
- Separate host physical architecture, process architecture (correcting `IsWow64Process2` `proc_machine == 0` emulation handling), WSL2/Linux guest kernel & package architecture, compiler target triple (`rustc -vV` + `musl` ABI awareness), and OCI container runtime/image architecture.
- Distinguish `amd64`, `arm64`, `386`, `arm/v7`, `arm/v6`, `armel`, `riscv64` cleanly without conflating `arm/v6` into `armel`.
- Fix `"linux-unavailable"` vs `"debian-unavailable"` mismatch across crates and support multi-arch validation in schemas and installers.

### P0-03: Runtime & Kernel Capability Assessment
- Replace raw kernel booleans with structured `RuntimeCapabilities` and `CapabilityStatus { status, detection_method, evidence, reason, remediable }`.
- Implement real probes for user/mount/PID/IPC/net namespaces, UID/GID map validity, per-user `/etc/subuid` & `/etc/subgid`, `Seccomp` mode check (`!= 0`), cgroups v2 delegation & controllers, OverlayFS & `/dev/fuse` for `fuse-overlayfs`, SELinux/AppArmor LSM mode, and harmless functional `podman` AND `buildah` container probes (zero Windows fakes).
- Wire GPU, GUI (`DISPLAY`/`WAYLAND_DISPLAY`), USB/hardware passthrough, and network requirements into `execution-policy` and `tool-library::compatibility`.

### P0-04: OCI Image Platform, Digests & Identity
- Extend `LocalImageInfo` and runtime inspection with real `image_id`, `manifest_digest`, and `repo_digests`, reading `--iidfile` on build and removing all `"local-built"` / `"local-untagged"` placeholders.
- Populate canonical `architecture_artifacts[].sha256`, per-tool isolated container images where needed, `@sha256:` pinned Containerfile base images, and `TARGETARCH`-aware multi-arch Containerfiles across all 48 Containerfiles and 137 tools.

### P0-05 / P0-07 / P0-08: Canonical Provisioning, Image Isolation, Rollback, Locks & SQLite v10
- Consolidate `cuprum-core/src/installer.rs` into `tool-library::installation_resolver` as one canonical engine.
- Eliminate split-brain SQLite tables via safe, idempotent v10 migration preserving user history, marking unverified legacy records as `reconcile_needed` rather than silently deleting them.
- Enforce per-tool/per-image advisory locks across install, update, and rollback, plus `storage-manager` disk budget & `podman_cache` pruning checks.
- Enforce isolated per-tool OCI image refs (`localhost/cuprum-tool-<id>:latest` or pinned upstream OCI image) in both builder and `plan_podman_run` / `inspect_tool_status` so sibling tools never clobber one another.
- Transactional update flow: require verified snapshot of prior working immutable `image_id` -> build/pull to staging tag -> verify inside container -> atomically promote tag + commit SQLite transaction -> on failure preserve backup, clean failed temp build / untag failed initial `:latest`, and propagate explicit rollback errors. Fix `restore_image_tag` bug where backup tag was deleted prior to verifying `podman tag`.

### P0-06: Mandatory Runtime & Real Version Verification
- Require non-empty functional `verification_command` and real version parser inside target image; never infer `installed_version` from catalog metadata without runtime verification output matching expected/requested constraints.
- Implement 6-axis verification state model (source, install, version, runtime, hardware, license/entitlement) and wire `update_discovery.rs` properly (`Newer`, `requires_license`, `verification_command` presence).

### P0-09: Real Multi-Distro CI, Failure-Injection Tests, Docs & Evidence Reports
- Harden `.github/workflows/ci.yml` & `release.yml`: remove `continue-on-error: true` on `cargo audit` & `pip-audit`, add `--locked` to Cargo commands, validate `@sha256:` across all Containerfiles (`environments/*/Containerfile*`, `environments/*/tools/*.Containerfile`), replace stubbed `linux-distro-matrix` with real builds/probes across target Linux distros, and label emulated runs honestly.
- Add real integration, failure-injection, rollback, concurrency, and SQLite v9->v10 migration tests.
- Produce all 6 `reports/p0/` evidence reports and synchronize all 8 Section 13 docs + `README.md`.
