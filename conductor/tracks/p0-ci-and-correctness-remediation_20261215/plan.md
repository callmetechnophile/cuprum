# Implementation Plan & Remediation Checklist: Cuprum P0-A through P0-J

Execute strictly in the 10-phase order mandated by Section 12, verifying focused + crate + integration suites after every phase.

---

## Remediation Checklist

- [x] **Phase 1 (P0-A): OVITO Edition-Selection Regression**
  - *Files:* `core/rust/crates/tool-library/src/installation_resolver.rs`, `core/rust/crates/tool-library/tests/library_tests.rs`, `registry/data/electronics-tools.json` (if needed).
  - *Root Cause:* `install_tool_with_options()` rejects `Incompatible` before resolving edition selection, causing `ovito` on `arm64` runners (`HostTargetSpec::default()`) to return `Incompatible` instead of handling edition selection/explicit host fixtures.
  - *Fix & Acceptance Tests:* Trace and order edition resolution (`EditionSelectionRequired`, unknown edition, `LicenseRequired`) cleanly relative to compatibility enforcement (never bypassing compatibility before provisioning/execution); add tests for no edition, Basic, Pro without license, Pro with license, existing Pro upgrade, Basic->Pro switch requiring selection/license, and failed edition switch preserving prior working image/SQLite row on Linux & Windows.
- [x] **Phase 2 (P0-B): Eliminate Fabricated Linux Host Defaults**
  - *Files:* `core/rust/crates/tool-library/src/compatibility.rs`, `core/rust/crates/cuprum-core/src/lib.rs`, `core/rust/crates/cuprum-core/src/installer.rs`, `core/rust/crates/environment-engine/src/{architecture.rs,linux_platform.rs}`, `core/rust/crates/tool-library/tests/library_tests.rs`.
  - *Root Cause:* `HostTargetSpec::default()`, serde defaults, `HostTargetSpec::new()`, `from_architecture_report()`, `from_platform_reports()`, and `cuprum-core::host_target_spec()` fabricate Debian/APT/systemd/Tier-1/`true` capabilities on unprobed or unrecognized hosts; unconfirmed `tool install` preview also hard-fails when CI container host lacks userns.
  - *Fix & Acceptance Tests:* Default unknown/unprobed fields to `"unknown"`/`false`/`"tier3_unsupported_or_blocked"`; use authoritative `HostPlatform` + `LinuxPlatformReport` + `ArchitectureReport`; allow read-only `confirmed == false` inspection preview to report `compatible: false` in `ToolStatusSummary` while blocking `confirmed == true` execution; add test matrix across Debian 13, Ubuntu 24.04, Fedora, Rocky, Arch, openSUSE, Alpine, Gentoo, unknown distro, Windows+WSL2, Windows without WSL2, unknown arch, and missing kernel capabilities.
- [x] **Phase 3 (P0-C): Installed-Version Verification Integrity**
  - *Files:* `core/rust/crates/tool-library/src/{installation_resolver.rs,update_discovery.rs,registry.rs}`, `core/rust/crates/tool-library/tests/library_tests.rs`.
  - *Root Cause:* Fallback `parsed_measured_ver.or(target_version).or(latest_available_version)` allows requested/catalog versions to masquerade as verified installed runtime versions.
  - *Fix & Acceptance Tests:* Remove all catalog/requested fallbacks from `installed_version`; use structured non-collapsed verification taxonomy (`installation_verified`, `runtime_verified`, `version_verified`/`version_unverified`, `source_verified`, `architecture_verified`, `license_verified`, `hardware_not_tested`) persisted in SQLite with full probe provenance; prevent unverified unknown versions from promoting or entering "verified up-to-date" state; test matching, older, newer, missing output, malformed output, non-zero exit, unparseable banner, and differing catalog version.
- [x] **Phase 4 (P0-D): Windows Architecture Reporting Contract**
  - *Files:* `core/rust/crates/environment-engine/src/architecture.rs`, `core/rust/crates/environment-engine/src/linux_platform.rs`, `core/rust/crates/cuprum-core/src/lib.rs`, `tests/integration/test_tool_library.py`.
  - *Root Cause:* Windows without an active WSL2 guest emits `canonical_target = "undetected"` cleanly distinguishing unavailable execution, while downstream CLI/API/tests (`test_tool_library.py:195`) lack an explicit structured Linux-execution-availability contract and expected `"amd64"|"arm64"|...|"unknown"`.
  - *Fix & Acceptance Tests:* Expose explicit structured Linux execution availability (`linux_execution_available`, `execution_status`, `reason`), preserve physical host arch & process arch separately (native vs emulated), keep `canonical_target` consistent across IPC/CLI/policy, and test all 8 Windows/WSL2/Linux arch combinations.
- [x] **Phase 5 (P0-E): Repair Distribution CI Matrix (All 7 Images)**
  - *Files:* `.github/workflows/ci.yml`, `distribution/common/package-release.sh`, `distribution/linux/install.sh`, `installer/provision-linux.sh`.
  - *Fixes:*
    1. Install `python3` across all matrix distros (`debian`, `ubuntu`, `fedora`, `rockylinux`, `alpine`, `archlinux`, `opensuse`) so `package-release.sh` SBOM/manifest generation succeeds.
    2. Alpine 3.21: do not use outdated `cargo 1.83`; install compatible stable Rust via `rustup` with explicit `RUSTUP_HOME`/`CARGO_HOME` + musl target support.
    3. Rocky 9 Minimal: avoid `curl-minimal` vs `curl` conflict cleanly (detect existing `curl` binary before requesting package; keep existing system packages untouched).
    4. openSUSE Leap 15.6: preserve `/usr/local/bin:/usr/bin:/bin` in `GITHUB_PATH` since the container image starts with empty `Env PATH`.
    5. Arch Linux & all matrix jobs: fix `grep` check against actual `cuprum platform` JSON (`"family"`) and `cuprum host-platform` (`"distro_family"`), verify `installation.yaml` + clean daemon shutdown, and label CI container vs native kernel scope honestly.
- [x] **Phase 6 (P0-F): Resolve Cargo Dependency Security Findings**
  - *Files:* `core/rust/Cargo.toml`, `core/rust/Cargo.lock`, workspace crate manifests & `chrono` call sites.
  - *Fixes:*
    1. Upgrade `rusqlite` in `core/rust/Cargo.toml` so `libsqlite3-sys >= 0.39.0` resolves `RUSTSEC-2026-0459` (`CVE-2026-119375`); verify bundled SQLite + all v1..v10 migrations.
    2. Audit all `chrono` usages across workspace; replace with maintained `jiff`/`time` (with UTC/RFC3339/local-offset/date parsing parity tests) or, if blocked by transitive dependency, isolate and document minimal risk decision; run `cargo audit`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
- [x] **Phase 7 (P0-G): Transactional Image Installation, Stale Locks & Live Rollback**
  - *Files:* `core/rust/crates/container-manager/src/lib.rs`, `core/rust/crates/tool-library/src/installation_resolver.rs`, `core/rust/crates/container-manager/tests/p0_live_podman_rollback.rs`.
  - *Fixes & Acceptance Tests:* Audit and handle stale PID lock detection (dead-PID check on Unix/Windows rather than 30-min mtime alone), cleanup of dangling staging tags, failed `podman tag` promotion & rollback paths, wrong-arch rollback block, concurrent lock contention, and SQLite state preservation; expand live rootless Podman/Buildah tests and execute on WSL2 Debian.
- [x] **Phase 8 (P0-H): Audit & Validate Actual Tool Architecture Support**
  - *Files:* `registry/data/compatibility.json`, `registry/catalog/tools.json`, `registry/data/electronics-tools.json`, `environments/**/tools/*.Containerfile`, `registry/reports/compatibility-report.json`, `registry/validation/*.py`.
  - *Fixes:* Audit all 137 tools & Containerfiles for real ARM64 vs AMD64-only asset/base/binary support (`TARGETARCH` usage, upstream URLs, `libc`/ABI constraints), correct inaccurate ARM64 declarations, regenerate catalog & reports honestly distinguishing `metadata_declared` vs `upstream_asset_verified` vs `container_build_verified` vs `runtime_smoke_passed`, and run real `buildah` builds in WSL2 Debian (`amd64`) for representative native/per-tool Containerfiles.
- [x] **Phase 9 (P0-I): Verify Package-Manager Adapters**
  - *Files:* `core/rust/crates/cuprum-core/src/pkg_adapter.rs`, integration tests.
  - *Fixes & Tests:* Expand comprehensive unit & mock-free command-construction tests for APT, DNF (`dnf5`/`dnf`/`microdnf`/`yum`), Pacman, Zypper, APK, Emerge (plus scoped XBPS/Nix boundaries) covering package validation, version parsing, installed queries, refresh, install plan vs execution, explicit authorization, non-zero error propagation, timeouts, partial failures, binary selection, and real Debian `apt-cache` repo validation inside WSL2 Debian.
- [x] **Phase 10 (P0-J): Reconcile Docs, Final Verification & Deliverables**
  - *Files:* `README.md`, `docs/architecture/*`, `docs/tool-library/*`, `reports/p0/{remediation-final-report.md,remediation-test-matrix.json,remaining-blockers.md}`, `conductor/tracks*`.
  - *Deliverables:* Sync Tier 1/2/3 claims cleanly to CI-proven vs local vs blocked reality, regenerate canonical registry reports, run final full verification gate (`fmt`, `clippy`, `cargo test --locked`, `cargo audit`, `pytest`, live Podman test, PowerShell AST, Windows tests), and write final evidence deliverables.
