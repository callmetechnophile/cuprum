# Implementation Plan: Cuprum P0 Architecture and Provisioning Remediation

## Phase 0 — Baseline Audit & Conductor Planning [DONE]
- Complete full repository forensic inspection (`HEAD` `5f170a3`, 70 uncommitted Stage 0/0.01 entries preserved).
- Deliver [phase0-baseline-report.md](file:///d:/cuprum/reports/p0/phase0-baseline-report.md) and register track `p0-remediation-architecture-provisioning_20261215`.
- **Mandatory Gate:** Await user confirmation before Phase A code edits.

## Phase A — Host OS Abstraction, Package Adapters & Architecture Foundation (P0-01, P0-02) [DONE]
1. **Unify `HostPlatform` model** (`environment-engine`):
   - Define single serializable `HostPlatform` (OS, distro, version, family, libc, init system, WSL2/native mode, support tier `Tier 1/2/3`, detected package managers) consumed by `environment-engine`, `cuprum-core`, `execution-policy`, `tool-library`, and `cuprum-cli`.
   - On Windows, eliminate fabricated WSL2 booleans in `linux_platform.rs` and direct Windows-host `/proc` probing in `lib.rs`; execute isolated WSL2 guest probes when WSL2 Debian/Linux is present, returning `Unavailable`/`Unknown` cleanly otherwise.
2. **Harden `HostPackageManager`** (`cuprum-core/src/pkg_adapter.rs`, `provision.rs`):
   - Collect all available verified package managers in `LinuxPlatformReport`.
   - Enforce `validate_pkg_names` and `"--"` separators on `install`, `is_installed`, `available_version`, plus empty-slice guards.
   - Add `refresh()`, `microdnf`/`dnf5` fallback, verified `equery` check for `EmergeAdapter`, real `available_version` parsing, and structured per-package partial failure reporting.
   - Wire `provision.rs` WSL2 package probing and CLI/IPC prerequisite installation command.
3. **Fix Architecture & ABI Detection** (`environment-engine/src/architecture.rs`, schemas, installers):
   - Preserve distinct `arm/v6` vs `arm/v7` vs `armel`; inspect `rustc -vV` and `musl` triples.
   - Fix `IsWow64Process2` `proc_machine == 0` emulation detection on ARM64 Windows.
   - Standardize `"linux-unavailable"` / `"debian-unavailable"` handling and populate `exec_process_arch`, container runtime multi-platform checks, and multi-arch support in `distribution/{linux,windows}/*` & `registry/schema/*`.
4. **Verify Phase A:** Run Rust unit tests in `environment-engine` & `cuprum-core` (Windows + WSL2 Debian).

## Phase B — Runtime & Kernel Capability Assessment (P0-03) [DONE]
1. **Structured Capability Model** (`environment-engine`):
   - Introduce `RuntimeCapabilities` and `CapabilityStatus { status, detection_method, evidence, reason, remediable }`.
2. **Real Kernel & Container Runtime Probes** (`environment-engine`, `container-manager`):
   - Probe PID/mount/IPC/net/user namespaces, UID/GID map range parsing, per-user `/etc/subuid` & `/etc/subgid`, `Seccomp` mode value (`!= 0`), cgroups v2 controllers/delegation, OverlayFS + `/dev/fuse` usability for `fuse-overlayfs`, SELinux/AppArmor LSM evaluation.
   - Run harmless functional container/buildah runtime probes (no `--version`-only pass, zero Windows fakes).
3. **Workload Policy Wiring** (`execution-policy`, `tool-library::compatibility`):
   - Enforce GUI (`DISPLAY`/`WAYLAND_DISPLAY`), GPU, USB/hardware access, and container network policy checks.
4. **Verify Phase B:** Unit + live WSL2 Debian capability probe tests.

## Phase C — OCI Image Platform, Registry Metadata & Image Identity (P0-04, partial P0-07) [DONE]
1. **Immutable Image Identity** (`container-manager`):
   - Add `image_id`, `manifest_digest`, `repo_digests`, and `--iidfile` capture on Podman/Buildah builds; purge `"local-built"` / `"local-untagged"` strings.
2. **Registry & Containerfile Standardization** (`registry/`, `environments/`):
   - Support `arm/v7`/`arm/v6` in JSON schemas; pin `@sha256:` base digests across all 48 Containerfiles & generators (`Containerfile.optional` included); parameterize `TARGETARCH` in multi-arch Containerfiles; ensure isolated per-tool images and accurate SHA-256/`container_digest` schema compliance across the 137-tool catalog.
3. **Verify Phase C:** Run schema/catalog validation scripts and Podman/Buildah `--iidfile` inspect tests inside WSL2 Debian.

## Phase D — Canonical Installer Consolidation & SQLite v10 Migration (P0-05, P0-08) [DONE]
1. **Consolidate Installer Paths** (`cuprum-core/src/installer.rs` -> `tool-library::installation_resolver`):
   - Route `cuprum-core`, `ipc-server`, and `cuprum-cli` through the single canonical installation/upgrade pipeline with zero duplicate install state writers.
2. **Canonical SQLite Schema v10** (`cuprum-core`, `registry-engine`, `version-discovery-engine`):
   - Unify `installed_tools` (`cuprum.sqlite`) and `tool_installations` / `container_images` / `tool_version_state` into canonical v10 tables.
   - Implement non-destructive v9 -> v10 migration preserving history/IDs/versions and flagging unverified legacy rows as `reconcile_needed`.
3. **Storage & Cache Budget Enforcement** (`storage-manager`, `cuprum-core`):
   - Enforce pre-install disk/budget checks and real `podman_cache` pruning inside the canonical installer.
4. **Verify Phase D:** SQLite v9 -> v10 migration tests with seeded legacy databases + state consistency tests.

## Phase E — Transactional Builds, Real Verification, Safe Rollback & Locks (P0-05, P0-06, P0-07) [DONE]
1. **Per-Tool Image Isolation & Concurrency Locks** (`container-manager`, `tool-library`):
   - Align builder, `plan_podman_run`, and `inspect_tool_status` on isolated per-tool image refs; add per-tool & per-image file/mutex locking.
2. **Safe Rollback & Staging** (`container-manager`, `tool-library`):
   - Fix `restore_image_tag` (never delete backup ref on failed `podman tag`; verify platform before restore; untag failed initial build `:latest`; propagate explicit rollback errors).
   - Snapshot pre-update immutable `image_id` (abort if missing/uninspectable), stage to temp tag, promote atomically after verification + SQLite transaction.
3. **Mandatory Functional & Parsed Version Verification** (`tool-library`, `container-manager`, `update_discovery`):
   - Require non-empty `verification_command` + parsed real installed version matching constraint (zero catalog fallback); capture full output without naive 120-char blind truncation.
   - Implement 6-axis verification state model (`source`, `install`, `version`, `runtime`, `hardware`, `license`); fix `update_discovery.rs` (`VersionComparison::Newer`, `edition.requires_license`, missing `verification_command`).
4. **Verify Phase E:** Real Podman build/verify/failure-injection/rollback/concurrency tests inside WSL2 Debian.

## Phase F — Hardened CI, Multi-Distro Validation, Docs & P0 Evidence Reports (P0-09) [DONE]
1. **CI & Release Hardening** (`.github/workflows/ci.yml`, `.github/workflows/release.yml`):
   - Remove `continue-on-error: true` from `cargo audit` & `pip-audit`; enforce `--locked`; validate `@sha256:` across all Containerfiles (`environments/*/Containerfile*` and `environments/*/tools/*.Containerfile`); upgrade `linux-distro-matrix` from stub scripts to real container/Rust/package/doctor checks across target distros and label any emulated runner explicitly.
2. **Evidence Reports (`reports/p0/`):**
   - Generate all 6 required evidence reports: `host-platform-audit.md`, `architecture-matrix-report.md`, `runtime-capability-matrix.md`, `installer-consolidation-report.md`, `verification-and-rollback-report.md`, `ci-validation-report.md` (with `phase0-baseline-report.md` preserved alongside).
3. **Documentation Synchronization:**
   - Update `README.md`, `docs/architecture/deployment-model.md`, `docs/architecture/linux-platform-support.md`, `docs/tool-library/{architecture,installation-procedures,installation-commands,update-policy}.md`.
   - Create `docs/architecture/container-runtime.md`, `docs/architecture/architecture-detection.md`, and `docs/tool-library/verification-policy.md`.
4. **Final Verification Gate:** Run full Rust workspace tests (`--locked`), Python pytest suite, schema/Containerfile audits, `cargo audit`, `pip-audit`, and WSL2 Debian end-to-end verification; report exact executed outputs with zero fabricated claims.
