# Specification: Stage 0 — Mandatory Hardware and Execution Architecture Detection

**Track ID:** `architecture-preflight-stage0_20261215`  
**Priority:** ABSOLUTE — executes prior to every discovery, installation, container build/reuse, upgrade, verification, or execution operation.

## 1. Canonical Architecture Normalization & Unknown Rejection

- Authoritative canonical architecture enum (`CanonicalArch`) in `environment-engine`:
  - `Amd64` (`amd64` <- `x86_64`, `x64`, `amd64`)
  - `Arm64` (`arm64` <- `aarch64`, `arm64`, `arm64/v8`)
  - `X86` (`386` <- `i386`, `i686`, `x86`, `386`)
  - `Armhf` (`armhf` <- `armv7l`, `armhf`, `armv7`)
  - `Armel` (`armel` <- `armv5tejl`, `armv6l`, `armel`)
  - `Unknown(String)` — fails closed whenever normalized for execution or artifact matching.
- Catalog package-scope pseudo-architectures (`noarch`, `all`) apply **only** to pure architecture-independent scripts/data, and native runtime dependencies (`deps`, `system_libraries`) must still validate against the concrete `CanonicalArch` target.

## 2. Independent Multi-Layer System Detection

Cuprum independently probes and cross-validates four distinct layers without assuming host == process == guest == container:

1. **Physical/Virtual Host OS**:
   - **Windows 11**: Uses Win32 `GetNativeSystemInfo` / `IsWow64Process2` (or .NET `RuntimeInformation.OSArchitecture` + `RuntimeInformation.ProcessArchitecture` fallback) to distinguish underlying physical machine architecture from WOW64/emulated process architecture, never relying solely on `$env:PROCESSOR_ARCHITECTURE`.
   - **Linux**: Reads kernel (`uname -m`), distribution package arch (`dpkg --print-architecture`), ABI (`getconf LONG_BIT`), and compiled Rust `std::env::consts::ARCH`.
2. **Debian 13 Execution Environment** (authoritative tool target):
   - Independently captures `uname -m`, `dpkg --print-architecture`, `getconf LONG_BIT`, `/etc/os-release`, CPU ISA flags (`/proc/cpuinfo` `Flags`/`Features`), and Rust process architecture inside native Debian or WSL2 Debian.
3. **Container Runtime & Image Platform**:
   - Probes `podman info --format json` (host arch/OS), `buildah info --format json` (target arch), `podman image inspect` (local image `Architecture`/`Os`), and `skopeo inspect --raw` (multi-arch OCI manifest list platforms).
4. **Structured Architecture Consistency Report (`ArchitectureReport`)**:
   - Serializable JSON report containing `host`, `execution`, `container`, `cpu_capabilities`, `aliases`, `compiler_target_triple`, `canonical_target`, `architecture_consistent`, and explicit mismatch diagnostics (`blocking_reasons`). Exposed via `cuprum doctor`, `cuprum health`, and `cuprum architecture` (plus IPC method `environment.architecture_report`).

## 3. Authoritative Architecture Preflight Gate (`ArchitecturePreflightGate`)

Single authoritative gate in `environment-engine` consumed (never duplicated) across all crates at all 10 required call sites:
1. Tool discovery (`cuprum library search/list/inspect` when evaluating compatibility candidates).
2. Tool installation (`tool-library::install_tool_with_options`, before dependency resolution & downloads).
3. Container image reuse (`installation_resolver` & `cuprum-core::installer`, rejecting mismatched platform even on matching tool version or digest).
4. Container build (`LiveContainerProvisioner` / `ContainerManager::build_image_with_buildah_args`, asserting target platform and forbidding `-march=native` in portable Containerfiles).
5. Artifact selection (matching explicit upstream release/package metadata + SHA-256 verification + ELF/`.deb`/binary architecture check via `file`/`readelf`/`dpkg-deb`).
6. Tool upgrade planning (`update_discovery::plan_update`).
7. Batch upgrade (`cuprum update all`, excluding arch-incompatible tools per item and continuing eligible compatible tools).
8. Workload execution (`execution-policy` + `cuprum-core::run_job`).
9. Dependency installation (`resolver-engine` + `dependency_resolver`, blocking when any transitive dependency lacks a matching architecture).
10. Update and recovery (`snapshot_image_tag` / `restore_image_tag` validating `:pre-update` image platform).

### Hard-Stop Rules (Fail Closed)
- Abort if host architecture or Debian execution architecture is undetected/unknown.
- Abort if container runtime conflicts with Debian execution target or emulation (`qemu`/`binfmt`) is unrequested.
- Block tool/dependency lacking explicit target architecture support (`amd64` vs `arm64`, never falling back across architectures).
- Verify ELF/binary/deb/OCI platform before installation/reuse.

## 4. Architecture-Aware Tool Registry, Builds, & SQLite v8 State

- Extend `tool.schema.json`, `tool-registry.schema.json`, `build_registry_data.py`, `export_tool_catalog.py`, `tool_metadata.rs`, and `resolver-engine` with per-architecture artifacts (`architecture_artifacts` keyed by `amd64`, `arm64`, etc.: `package_name`, `artifact_url`, `sha256`, `asset_architecture`, `oci_platforms`, `dependencies`, `install_command`, `update_command`, `verification_command`).
- Source Containerfiles derive target platform (`--arch` / `TARGETARCH`), record compiler target triple (`gcc -dumpmachine`), validate produced binary ELF machine type, and forbid `-march=native`.
- Bump SQLite schema to **v8** (`migrations.rs`, `tool-library/src/registry.rs`): persist `host_architecture`, `execution_architecture`, `target_architecture`, `package_architecture`, `image_architecture`, `build_target_triple` on `tool_installations`.

## 5. Documentation & Test Matrix

- Author `docs/tool-library/architecture-detection.md` covering all 14 required sections.
- Add architecture columns (`Supported Architectures`, `Container Platform` / `Target Architecture`) to `docs/tool-library/installation-procedures.md` and `docs/tool-library/installation-commands.md` via `generate_installation_docs.py` and enforce them in `validate_registry.py`.
- Implement mocked probe unit tests covering all 14 architecture matrix scenarios plus native host/WSL2 execution checks (honestly reporting `arm64` native hardware checks as blocked if no ARM64 runner/host is attached).
