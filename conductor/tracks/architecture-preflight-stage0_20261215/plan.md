# Implementation Plan: Stage 0 — Hardware and Execution Architecture Detection & Preflight Gate

**Track ID:** `architecture-preflight-stage0_20261215`  
**Spec:** [spec.md](file:///d:/cuprum/conductor/tracks/architecture-preflight-stage0_20261215/spec.md)  
**Created:** 2026-12-15  
**Status:** [x] Completed (Verified on Windows 11 + WSL2 Debian 13.5)

---

## Phase 1: Authoritative Architecture Detection, Report & Preflight Gate (`environment-engine`)

- [x] Task 1.1: Create `core/rust/crates/environment-engine/src/architecture.rs` implementing:
  - `CanonicalArch` (`Amd64`, `Arm64`, `X86`, `Armhf`, `Armel`, `Unknown(String)`) with strict `parse`, `parse_oci_platform`, `canonical_id`, `debian_arch`, `oci_platform`, `default_target_triple`, `aliases`, `matches_tool_arch`, `inspect_elf_header`, and zero silent fallback between `amd64`, `386`, `arm64`, `armhf`, and `armel`.
  - Pluggable `RawArchitectureProbe` + `probe_live_architecture()` (Win32 `IsWow64Process2` / `GetNativeSystemInfo` on Windows; `uname -m`, `dpkg --print-architecture`, `getconf LONG_BIT`, `/etc/os-release`, `/proc/cpuinfo`, `gcc -dumpmachine`, `podman info`, `buildah info` natively or via validated `wsl` args).
  - `ArchitectureReport` and `ArchitecturePreflightGate::validate`, `check_tool_support`, `check_image_platform`, `verify_elf_file_matches` enforcing fail-closed hard-stop conditions.
- [x] Task 1.2: Wire `ArchitectureReport` into `discover_host_diagnostics`, `cuprum-core` (`architecture_report`, `doctor` `architecture_preflight`), `ipc-server` (`environment.architecture_report`, `health`, `doctor`), and `cuprum-cli` (`cuprum architecture`, `cuprum doctor`, `cuprum health`).

## Phase 2: Container Runtime, Manifest, & Binary Platform Enforcement (`container-manager` + Source Builds)

- [x] Task 2.1: Add `environment-engine` dependency to `container-manager/Cargo.toml` and extend `LocalImageInfo` with batched `os` & `architecture` inspection via `podman image inspect`.
- [x] Task 2.2: Add `ContainerManager::inspect_image_platform`, `select_oci_manifest_platform`, `skopeo_inspect_raw`, `build_image_for_arch_with_args`, `restore_image_tag_for_arch`, and `validate_portable_containerfile` rejecting `-march=native` / `-mtune=native`.
- [x] Task 2.3: Enforce `ArchitecturePreflightGate` before container image reuse, Buildah image builds (`--arch`, `--os linux`, `--build-arg TARGETARCH=...`), and `:pre-update` snapshot/restore.

## Phase 3: Architecture-Aware Tool Registry Schema, Resolver, & Release Artifact Matcher

- [x] Task 3.1: Extend `registry/schema/{tool.schema.json,tool-registry.schema.json}` and `registry/validation/{build_registry_data.py,export_tool_catalog.py,validate_registry.py}` with `architecture_artifacts` and honest separation of `amd64`-only (`37` tools), `noarch` (`4` PDK/source tools), and `amd64+arm64` Debian/multi-arch entries across all `137` tools.
- [x] Task 3.2: Extend `registry-engine`, `tool-library` (`tool_metadata.rs`, `compatibility.rs`), and `resolver-engine` (`resolve_dependencies_for_arch`, `resolve_tool_dependencies_for_arch`) plus metadata-driven `select_release_asset_for_arch`.

## Phase 4: SQLite Schema v8 Persistence, Reuse/Upgrade Guards, & Batch Update All

- [x] Task 4.1: Add SQLite migration **v8** in `cuprum-core/src/migrations.rs` and `tool-library/src/registry.rs` (`host_architecture`, `execution_architecture`, `target_architecture`, `package_architecture`, `image_architecture`, `build_target_triple`).
- [x] Task 4.2: Wire `ArchitecturePreflightGate` across all 10 lifecycle call sites (`tool-library`, `cuprum-core`, `execution-policy`, `container-manager`), including cross-arch image reuse rejection, `:pre-update` snapshot verification, batch upgrade skipping, and cross-arch backup restore flagging (`rebuild_required_arch_mismatch`).

## Phase 5: Documentation, Tables, Architecture Test Matrix, & Cross-Platform Verification

- [x] Task 5.1: Create `docs/tool-library/architecture-detection.md` and regenerate `docs/tool-library/installation-procedures.md` (`20` cols) and `docs/tool-library/installation-commands.md` (`10` cols) with `Supported Architectures` & `Container Platform`.
- [x] Task 5.2: Implement all 14 Section 0.11 architecture test scenarios across `environment-engine`, `container-manager`, `resolver-engine`, `tool-library`, `cuprum-core`, and `tests/integration/test_tool_library.py` (ARM64 live runtime remains unverified due to x86_64/amd64 hardware host; ARM64 paths verified via deterministic probe/manifest/ELF tests).
- [x] Task 5.3: Verified `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` on both Windows 11 and WSL2 Debian 13.5, plus `validate_registry.py` (`11` categories, `137` tools) and `pytest -ra tests interfaces/python/tests` (`82 passed, 8 skipped`) in Debian 13.5.
