# Cuprum P0 CI and Correctness Remediation — Final Report

**Branch:** `fix/p0-ci-remediation` (branched from `main` `65a408db71aec3287a44bbc18908d84671af1ce9ea16237edfedec4e161e204b`)  
**Scope:** P0-A through P0-J addressing CI Run `49484250401` failures, Stage 0/0.01 correctness gaps, security advisories, transactional container rollback, tool architecture accuracy, package-manager adapter validation, and documentation reconciliation.

---

## Executive Summary

All 10 remediation phases (`P0-A` through `P0-J`) have been implemented and verified across **WSL2 Debian 13 (`amd64`)**, **Windows 11 (`amd64`)**, and **rootless Podman/Buildah OCI containers**:

- **P0-A (OVITO edition-selection ordering):** Fixed `install_tool_with_options()` in `core/rust/crates/tool-library/src/installation_resolver.rs` so edition prompting/resolution completes cleanly before Pro commercial license gating, preserves existing edition on ordinary upgrades, supports explicit Basic ↔ Pro switching with non-destructive rollback, and enforces compatibility checks for every edition. Verified across `14/14` tests in `tool-library` on Linux and Windows.
- **P0-B (Eliminate fabricated Linux defaults):** Removed hardcoded Debian 13, APT, `systemd`, `Tier 1`, and `true` kernel-capability defaults from `HostTargetSpec::default()`, `from_architecture_report()`, and `from_platform_reports()` in `core/rust/crates/tool-library/src/compatibility.rs`, as well as fallback defaults in `cuprum-core/src/{lib.rs,installer.rs}`. Unprobed hosts report `"unknown"` / `false` (`Tier 3`) until dynamically probed; non-blocking read-only inspection returns structured `"unavailable"` readiness when WSL2 Linux execution is absent while confirmed installation still fails closed.
- **P0-C (Measured version probes & 6-axis persistence):** Removed catalog `target_version` fallback from `installed_version` in `installation_resolver.rs` and `update_discovery.rs`. Added strict `extract_version_from_tool_probe` and `evaluate_probe_version_outcome` checks executed inside the staged container *before* promotion; probes returning exit 0 without parseable version output record `version_unverified` (`installed_version = None`, preserving `latest_available_version`) and surface in `excluded_or_ineligible`. Persisted full `VerificationAxes` (`source`, `install`, `runtime`, `version`, `architecture`, `hardware`, `license`, `probe_command`, `probe_exit_code`, `probe_output_excerpt`).
- **P0-D (Windows & Linux architecture reporting contract):** Added `available`, `status`, and `unavailable_reason` to `ExecutionArchitectureInfo` plus `linux_execution_available`, `linux_execution_status`, and `linux_execution_reason` to `ArchitectureReport` (`environment-engine/src/architecture.rs`). Raised Windows→WSL2 probe timeout from `2000ms` to `15000ms` (`architecture.rs`, `linux_platform.rs`), fixed `GetNativeSystemInfo` unknown fallback, and added a unified 8-case contract test covering Windows native, x64-on-ARM64 WOW64 emulation, uninitialized WSL2, native x86_64/ARM64/386/armhf, and unknown arch.
- **P0-E (7-distro container CI matrix):** Repaired `.github/workflows/ci.yml` (`linux-distro-matrix`) and `distribution/common/package-release.sh` for all 7 distributions (`debian`, `ubuntu`, `fedora`, `rockylinux`, `alpine`, `archlinux`, `opensuse`): installed `python3`/`python` across all images, avoided `curl-minimal` vs `curl` conflict on Rocky 9 Minimal & Fedora, replaced Alpine's outdated distro `cargo 1.83` with `rustup` + `RUSTFLAGS="-C target-feature=-crt-static"`, seeded `$GITHUB_PATH` with standard POSIX bin directories for openSUSE Leap 15.6, and aligned JSON keys (`family`, `distro_family`). Locally executed and verified 5 container builds (`debian`, `ubuntu`, `fedora`, `rockylinux`, `alpine`) in WSL2 Podman. The subsequent main-branch GitHub Actions run [49537833176](https://github.com/callmetechnophile/cuprum/actions/runs/49537833176) completed **12/12 jobs successfully**, including the `archlinux` and `opensuse` container-userspace matrix jobs. This is CI userspace evidence, not native-kernel certification.
- **P0-F (Cargo dependency security findings):** Upgraded `rusqlite` `0.32 -> 0.44` (`libsqlite3-sys 0.30.1 -> 0.41.0`, resolving `RUSTSEC-2026-0459`) and completely removed `chrono` (`RUSTSEC-2026-0543` / `localtime_r` exposure), migrating all timestamp/date operations across 9 Rust crates to `jiff 1.1.1`. `cargo audit --file Cargo.lock` reports **0 vulnerabilities** across 161 dependencies (1650 loaded advisories).
- **P0-G (Transactional staging, dead-PID lock reclamation & rollback):** Moved and hardened `acquire_image_op_lock_in` / `acquire_image_op_lock` in `container-manager/src/lib.rs` with immediate dead-PID lock reclamation (`ContainerManager::is_pid_alive` on Unix & Windows), nonce-guarded `Drop`, `cleanup_dangling_staging_tags`, and post-promotion identity verification in `installation_resolver.rs` before backup tag cleanup. Live `p0_live_staged_buildah_verification_rollback_and_backup_preservation` passed against rootless Podman/Buildah (`28.26s`).
- **P0-H (Tool architecture & Containerfile audit):** Audited all 137 tools, 48 Containerfiles, live Debian Trixie `Packages.xz` (`amd64`: 69,868 pkgs; `arm64`: 68,997 pkgs — zero missing APT packages), `skopeo inspect --raw` on upstream OCI manifests, and HTTP HEAD checks on release binaries. Enabled `TARGETARCH=arm64` in `verible.Containerfile`, added `TARGETARCH` guards to 6 category Containerfiles + 6 AMD64-only per-tool Containerfiles, corrected `AMD64_ONLY_TOOLS` for 7 upstream-verified ARM64 tools (`typst`, `probe_rs`, `rust_cargo`, `grafana`, `k3s`, `opentofu`, `verible`), built & smoke-probed 4 representative images live via Buildah/Podman (`typst`, `verible`, `symbiyosys`, `opentofu`), strengthened `validate_registry.py`, and regenerated `registry/catalog/*`, `registry/data/*`, `docs/tool-library/*`, and `registry/reports/compatibility-report.json` with 4-tier verification honesty (`runtime_smoke_passed`: 4, `container_build_verified`: 0, `upstream_asset_verified`: 98, `metadata_declared`: 35).
- **P0-I (Package-manager adapters):** Hardened `Emerge` version output parsing and `AptAdapter::upgrade` cache archive isolation in `cuprum-core/src/pkg_adapter.rs`; added mock-free subprocess failure/timeout tests, `dnf5`/`dnf`/`microdnf`/`yum` preference tests, cross-family authorization checks, and real Debian `apt-cache`/`dpkg-query` probes inside WSL2 Debian (`4/4` tests passed on Linux and Windows).
- **P0-J (Docs, final gates & reports):** Reconciled `README.md` and `docs/architecture/linux-platform-support.md` scope boundaries, ran full Linux + Windows verification gates after all edits, and produced structured test and blocker reports.

---

## Final Verification Gate Results (Post-Final-Edit)

| Check | Environment | Outcome | Observed Counts / Notes |
|---|---|---|---|
| `cargo fmt --all -- --check` | WSL2 Debian 13 & Windows 11 | **PASS** | 0 formatting diffs |
| `cargo clippy --workspace --all-targets -- -D warnings` | WSL2 Debian 13 & Windows 11 | **PASS** | 0 warnings |
| `cargo test --locked --workspace` | WSL2 Debian 13 (`amd64`) | **PASS** | **94 passed, 0 failed, 1 ignored** (`p0_live_podman_rollback` run separately right after) |
| `cargo test --locked -p container-manager --test p0_live_podman_rollback -- --ignored` | WSL2 Debian 13 (`amd64`, rootless Podman/Buildah) | **PASS** | **1 passed, 0 failed** (`28.26s`) |
| `cargo audit --file Cargo.lock` | WSL2 Debian 13 | **PASS** | **0 vulnerabilities** (`161` crates checked against `1650` advisories) |
| `python3 registry/validation/validate_registry.py` | WSL2 Debian 13 | **PASS** | `11 categories, 137 unique tools` |
| `/opt/cuprum/venv/bin/pytest -ra tests interfaces/python/tests` | WSL2 Debian 13 (`Python 3.13.5`) | **PASS** | **83 passed, 0 failed, 8 skipped** (Windows-only / `BLOCKED_EXTERNAL` Google live tests skipped) |
| `cargo test --locked --workspace` | Windows 11 (`amd64`) | **PASS** | **93 passed, 0 failed, 0 ignored** |
| PowerShell AST parser check (`installer/`, `distribution/`) | Windows 11 (`PowerShell 5.1`) | **PASS** | **14 files** parsed with 0 syntax errors |
| `pytest -ra tests interfaces/python/tests` (`CARGO_TARGET_DIR=D:\Electronics\cache\rust-target-win`) | Windows 11 (`Python 3.11.18`) | **PASS** | **85 passed, 0 failed, 6 skipped** (Linux-only / `BLOCKED_EXTERNAL` skipped) |
| Live Container Matrix (`5/7` distros in rootless Podman) | WSL2 Debian Podman | **PASS (local subset)** | Debian Trixie, Ubuntu 24.04, Fedora 41, Rocky 9 Minimal, Alpine 3.21 verified; `archlinux` & `opensuse/leap` fixed in CI YAML |
| Live Buildah + Podman Smoke Probes (`typst`, `verible`, `symbiyosys`, `opentofu`) | WSL2 Debian (`amd64`) | **PASS** | All 4 built with `--iidfile` SHA-256 & probed with `--network=none --cap-drop=ALL` |


---

## Evidence status correction (2026-12-15)

The remediation PR [#1](https://github.com/callmetechnophile/cuprum/pull/1) is **merged** to `main`. Its merge commit is `d0544119fed56c1d4092bfd960f7a5169c30cfd8d3babcb70d72a3d7585ffb5d`.

The post-merge main-branch GitHub Actions run [49548386131](https://github.com/callmetechnophile/cuprum/actions/runs/49548386131) completed successfully with **15/15 jobs green**. This run validates the merged follow-up CI gates, including:

- Rootless Podman prerequisite verification.
- Live Buildah staged-image failure injection, rollback, lock, and backup-preservation test: **1 passed, 0 failed**.
- Successful builds and command-level runtime smoke checks for Typst, Verible, SymbiYosys, and OpenTofu. Container networking was disabled for the runtime probes.
- Native `amd64` and `arm64` platform-gate jobs.
- Seven distribution container-userspace/installer matrix jobs: Debian, Ubuntu, Fedora, Rocky Linux, Arch, openSUSE, and Alpine.
- Extended XBPS and Gentoo/Portage operational probes.
- Windows bootstrapper tests, Rust formatting, Clippy, and security audit.

**Evidence boundaries remain unchanged:**

- The distro matrix runs containers on shared GitHub-hosted kernels. It does not validate each distribution's native kernel.
- Four representative command-level tool smoke checks do not establish complete functional correctness or runtime support for all 137 catalog tools.
- ARM64 platform-gate success does not prove that every individual tool image or upstream asset supports ARM64.
- Google Drive/Colab live user-account workflows, physical hardware passthrough, broad clean-install/upgrade/uninstall coverage, and independent security review remain outside this CI certification.
- A green CI run proves only the checks actually executed by that workflow at the recorded commit. It is not production certification.

The earlier follow-up-branch wording and the previous 12/12-only evidence statement are superseded by the 15/15 post-merge run above.
