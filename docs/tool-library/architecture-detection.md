# Stage 0 — Mandatory Hardware and Execution Architecture Detection

Cuprum enforces **Stage 0 hardware and execution architecture preflight** before any tool discovery, dependency resolution, package download, container image reuse, Buildah image build, upgrade, backup restore, or workload execution proceeds.

Implementation authority:
- Core engine: `core/rust/crates/environment-engine/src/architecture.rs`
- Container platform inspection & Buildah arch builds: `core/rust/crates/container-manager/src/lib.rs`
- Tool compatibility, dependency validation & lifecycle gating: `core/rust/crates/tool-library/src/{compatibility.rs,dependency_resolver.rs,installation_resolver.rs,update_discovery.rs,registry.rs}`
- Control plane & SQLite schema v10: `core/rust/crates/cuprum-core/src/{lib.rs,installer.rs,migrations.rs}`

---

## 1. Canonical Architecture Taxonomy

| Canonical ID | Accepted Input Aliases | Debian Package Arch | OCI Platform | Default GNU Target Triple | Pointer Width |
|---|---|---|---|---|---|
| `amd64` | `amd64`, `x86_64`, `x64`, `x86-64` | `amd64` | `linux/amd64` | `x86_64-unknown-linux-gnu` | 64-bit |
| `arm64` | `arm64`, `aarch64`, `armv8`, `arm64v8` | `arm64` | `linux/arm64` | `aarch64-unknown-linux-gnu` | 64-bit |
| `386` | `386`, `i386`, `i686`, `x86` | `i386` | `linux/386` | `i686-unknown-linux-gnu` | 32-bit |
| `armhf` | `armhf`, `armv7l`, `armv7`, `arm/v7`, `armv7hl` | `armhf` | `linux/arm/v7` | `armv7-unknown-linux-gnueabihf` | 32-bit |
| `armv6` | `armv6`, `armv6l`, `arm/v6` | `armhf` / RPM `armv6hl` | `linux/arm/v6` | `arm-unknown-linux-gnueabihf` | 32-bit |
| `armel` | `armel`, `armv5tel`, `armv5tejl`, `armv5l`, `arm/v5` | `armel` | `linux/arm/v5` | `arm-unknown-linux-gnueabi` | 32-bit |

Rules enforced by `CanonicalArch::parse`:
- `x86_64` and `x86` (`i386`/`i686`) are never conflated.
- `arm64`, `armhf`, and `armel` are never treated as interchangeable.
- Unrecognized identifiers map to `CanonicalArch::Unknown(raw)` and trigger fail-closed rejection (`ArchitectureError::UnsupportedArchitecture`).
- Pure data assets (PDKs such as `sky130_pdk`, `gf180mcu_pdk`, `asap7_pdk`, or source-only archives like `freertos`) may declare `noarch`/`all`; Cuprum still validates that their host execution tools and transitive dependencies match the target native architecture.

---

## 2. Multi-Layer Independent Detection

Cuprum independently probes and cross-checks three architectural layers (`evaluate_architecture_probe` -> `ArchitectureReport`):

### A. Physical / Virtual Host OS
- **Windows 11 host**: Probes native machine architecture via Win32 `IsWow64Process2` (`IMAGE_FILE_MACHINE_AMD64` / `IMAGE_FILE_MACHINE_ARM64` / `IMAGE_FILE_MACHINE_I386`) with `GetNativeSystemInfo` fallback, and records `ProcessArchitecture` separately from host OS architecture. Never relies solely on `%PROCESSOR_ARCHITECTURE%`, avoiding x64/x86 emulation misreporting on ARM64 Windows.
- **Linux host**: Reads `std::env::consts::ARCH` as process architecture alongside kernel/distribution probes.

### B. Linux Execution Environment (Tier 1 / Tier 2 Host)
- Native Linux or WSL2 Linux (`wsl -d <distro> -- ...`) independently reports:
  - `uname -m` (kernel machine architecture)
  - Distribution package architecture (`dpkg --print-architecture`, `rpm --eval '%{_arch}'`, `apk --print-arch`)
  - `getconf LONG_BIT` (verified 64-bit / 32-bit pointer width)
  - `/etc/os-release` (`ID`, `ID_LIKE`, version ID, codename) and `libc` (`glibc` / `musl` via `ldd --version`)
  - `/proc/cpuinfo` CPU feature flags (`avx`, `avx2`, `neon`, `asimd`, `sve`, `sse4_2`, etc.)
  - `gcc -dumpmachine` (GNU/musl target triple)
- Consistency rules check that `uname -m`, package architecture, and `getconf LONG_BIT` agree. Any disagreement sets `architecture_consistent = false` and populates `consistency_errors`.

### C. Container Runtime & OCI Manifests
- Probes `podman info --format json` and `buildah info --format json` for runtime host architecture.
- Inspects local images via `podman images --digests --format "{{.Repository}}:{{.Tag}}|{{.Digest}}|{{.Size}}"` combined with `podman image inspect --format "{{.Os}}|{{.Architecture}}"` (`LocalImageInfo.os`, `LocalImageInfo.architecture`).
- Inspects remote multi-arch OCI manifest lists with `skopeo inspect --raw` and matches both `os` (`linux`) and `architecture`/`variant` via `select_oci_manifest_platform` (`linux/arm/v7` -> `armhf`, `linux/arm64` -> `arm64`, `linux/amd64` -> `amd64`).

---

## 3. Windows Host vs. WSL2 Linux & Emulation Policy

On Windows 11, Cuprum executes tools inside a WSL2 Linux distribution rather than running native Windows workloads. Both the Windows host (`ArchitectureReport.host`) and Linux execution guest (`ArchitectureReport.execution`) are recorded independently (`linux-unavailable` is surfaced accurately if no WSL2 distro is configured):
- When `IsWow64Process2` reports `process_machine == 0` (native un-emulated Windows process), Cuprum sets `process_architecture` directly from host architecture rather than misreporting emulation.
- When native architectures disagree (or `binfmt_misc` / `qemu-user-static` / Rosetta emulation is detected), `ArchitectureReport` flags `emulated_process` / `container.emulation_enabled`.
- By default (`PreflightPolicy::allow_emulation = false`), cross-architecture emulation is blocked. Emulation requires explicit opt-in and never passes silently as native hardware.

---

## 4. Mandatory 10-Point Preflight Call Graph

`ArchitecturePreflightGate` is invoked fail-closed at every lifecycle stage:

| # | Lifecycle Operation | Authoritative Entry Point |
|---|---|---|
| 1 | Tool discovery & inspection | `tool_library::inspect_tool_status` / `assess_tool_compatibility` |
| 2 | Tool installation before dep/download | `tool_library::install_tool_with_options` / `cuprum_core::ensure_tool_installed` |
| 3 | Container image reuse before digest accept | `inspect_tool_status` & `inspect_tool_readiness_for_arch` & `LiveContainerProvisioner` |
| 4 | Container image construction before Buildah | `LiveContainerProvisioner` + `container_manager::validate_portable_containerfile` + `build_image_for_arch_with_args` |
| 5 | Release asset selection before download | `tool_library::select_release_asset_for_arch` + `install_tool_with_options` (`architecture_artifacts`) |
| 6 | Tool upgrade planning | `tool_library::inspect_single_tool_update` |
| 7 | Batch upgrade (`cuprum update all`) | `tool_library::list_available_updates` & `execute_update_all` |
| 8 | Workload routing & container execution | `execution_policy::evaluate_local` & `CuprumEngine::prepare_local_podman_job` |
| 9 | Dependency installation & transitive walk | `resolver_engine::resolve_dependencies_for_arch` & `tool_library::resolve_tool_dependencies_for_arch` |
| 10 | Recovery, `:pre-update` rollback & backup restore | `ContainerManager::restore_image_tag_for_arch` & `CuprumEngine::restore_backup` |

---

## 5. Container Portability & Buildah Target Enforcement

- `validate_portable_containerfile(path, false)` rejects non-portable compiler flags (`-march=native`, `-mtune=native`) unless explicit non-portable builds are requested.
- `build_image_for_arch_staged` passes `--platform <oci_platform>` (`linux/amd64`, `linux/arm64`, `linux/arm/v7`, `linux/arm/v6`, `linux/arm/v5`, `linux/386`), `--iidfile`, and `--build-arg TARGETARCH=<canonical_arch>` directly to `buildah bud`.
- Post-build, `ContainerManager::inspect_image_platform` confirms the resulting local image OS/architecture matches `target_arch`.
- Pure-Rust ELF validation (`environment_engine::inspect_elf_header` / `ArchitecturePreflightGate::verify_elf_file_matches`) verifies `e_machine` (`EM_X86_64`, `EM_AARCH64`, `EM_386`, `EM_ARM`) and ARM `EF_ARM_ABI_FLOAT_HARD` / `SOFT` flags on local binaries without shell tools.

---

## 6. SQLite Schema v8/v9 Architecture & Platform Persistence

`cuprum-core` schema versions `8` & `9` (`migrations.rs`) and `tool-library` (`registry.rs`) extend `tool_installations` and `sessions` with:
- `host_architecture` (e.g. `amd64`, `arm64`)
- `execution_architecture` (authoritative Linux execution arch)
- `target_architecture` (canonical target arch used for build/install)
- `package_architecture` (selected package/binary arch, e.g. `amd64` / `arm64` / `all`)
- `image_architecture` (verified OCI container image architecture)
- `build_target_triple` (Rust/GNU/musl triplet, e.g. `x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu`)
- `host_distro_id`, `host_distro_family`, `host_libc`, `host_support_tier`, and `container_base_distro` (v9 platform provenance)
- `sessions.os_release` (recorded host OS release label alongside `debian_release` compatibility column)

On upgrade (`cuprum update` / `cuprum update all`), recorded `target_architecture` and `image_architecture` are verified against the active host; cross-architecture images are rejected for reuse and require clean target-native rebuild. On cross-architecture backup restore (`CuprumEngine::restore_backup`), incompatible restored records are marked `update_state = 'rebuild_required_arch_mismatch'` and flagged via `backup_architecture_mismatch` events.

---

## 7. CLI & IPC Diagnostics

- `cuprum architecture [--allow-emulation]` (`environment.architecture_report` RPC) outputs the live multi-layer `ArchitectureReport`.
- `cuprum doctor` includes `architecture_preflight` alongside live `ArchitectureReport`.
- `cuprum health` includes `"architecture": <ArchitectureReport>`.
