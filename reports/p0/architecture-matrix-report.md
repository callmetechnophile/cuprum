# P0 Architecture & ABI Detection Matrix Report (P0-02)

- **Date:** 2026-12-15
- **Track:** `p0-remediation-architecture-provisioning_20261215`
- **Status:** Implemented, Unit-Tested, Container-Tested (`amd64`), Verified Live (`Windows 11 amd64` & `Debian 13 amd64`); Native ARM64 Runner Required for Live ARM64 Hardware Verification

---

## 1. Canonical Architecture Matrix Implemented (`environment-engine/src/architecture.rs`)

| Canonical ID | Accepted Kernel / Host Aliases | Debian Pkg Arch | OCI Platform (`os/arch[/variant]`) | GNU Target Triple (`glibc`) | musl Target Triple (`musl`) | Pointer Width |
|---|---|---|---|---|---|---|
| `amd64` | `amd64`, `x86_64`, `x64`, `x86-64` | `amd64` | `linux/amd64` | `x86_64-unknown-linux-gnu` | `x86_64-unknown-linux-musl` | 64-bit |
| `arm64` | `arm64`, `aarch64`, `armv8`, `arm64v8` | `arm64` | `linux/arm64` | `aarch64-unknown-linux-gnu` | `aarch64-unknown-linux-musl` | 64-bit |
| `386` | `386`, `i386`, `i686`, `x86` | `i386` | `linux/386` | `i686-unknown-linux-gnu` | `i686-unknown-linux-musl` | 32-bit |
| `armhf` | `armhf`, `armv7l`, `armv7`, `arm/v7`, `armv7hl` | `armhf` | `linux/arm/v7` | `armv7-unknown-linux-gnueabihf` | `armv7-unknown-linux-musleabihf` | 32-bit |
| `armv6` | `armv6`, `armv6l`, `arm/v6` | `armhf` | `linux/arm/v6` | `arm-unknown-linux-gnueabihf` | `arm-unknown-linux-musleabihf` | 32-bit |
| `armel` | `armel`, `armv5tel`, `armv5tejl`, `armv5l`, `arm/v5` | `armel` | `linux/arm/v5` | `arm-unknown-linux-gnueabi` | `arm-unknown-linux-musleabi` | 32-bit |
| `noarch` | `noarch`, `all`, `any` | `all` | — | Data/source-only (`none`) | Data/source-only (`none`) | N/A |

---

## 2. Remediated P0-02 Defects

1. **Separated `armv6` from `armel`:** `CanonicalArch::Armv6` (`linux/arm/v6`) no longer collapses into `Armel` (`linux/arm/v5`); JSON schemas (`tool.schema.json`, `tool-registry.schema.json`, `release-manifest.schema.json`), `distribution/linux/install.sh`, and `validate_registry.py` updated to accept `armv6` / `linux/arm/v6` / `linux/arm/v7`.
2. **ABI-Aware Compiler Target Triples:** Added `default_target_triple_for_abi("musl" | "gnu")` + live `rustc -vV` host triple probing so Alpine/`musl` environments resolve `*-musl*` rather than hardcoding `-gnu`.
3. **Windows `IsWow64Process2` Native Process Detection Fix:** When `IsWow64Process2` reports `proc_machine == 0` (process running natively without WOW64 emulation), `detect_windows_host_and_process_arch()` preserves `process_arch` accurately instead of overwriting an x64-emulated/ARM64 process mismatch.
4. **Live Guest & Container Consistency:** `probe_live_architecture()` populates `exec_process_arch`, checks host/guest/container architecture consistency (`architecture_consistent`), detects `musl` via `ldd --version` and `/lib/ld-musl-*`, probes `podman info` host architecture & emulation flags, and standardizes `"linux-unavailable"` (matched explicitly in `cuprum-core`).

---

## 3. Live Observed Measurements vs. Blocked Hardware

| Environment Layer | Measured Live Value (2026-12-15) | Verification Class |
|---|---|---|
| **Windows 11 Host** (`cuprum.exe architecture`) | `host = amd64`, `process_architecture = amd64`, `emulated_process = false`, `method = win32:IsWow64Process2`; unbridged guest state reported as `execution.os = linux-unavailable` | **Verified Live** |
| **WSL2 Debian 13 Guest** (`cuprum architecture`) | `host = debian (amd64)`, `execution = debian 13 (amd64, gnu, 64-bit)`, `compiler_target_triple = x86_64-linux-gnu`, `container = podman (linux/amd64, verified: true, emulated: false)`, `architecture_consistent = true` | **Verified Live** |
| **ELF Inspector & Multi-Layer Fail-Closed Gate** | `elf_header_inspector_verifies_machine_and_arm_float_abi`, `canonical_normalization_separates_variants_and_rejects_unknown`, `multi_layer_mismatches_trigger_fail_closed_gate`, cross-arch reuse blocks | **Unit & Integration Tested** |
| **Physical ARM64 / ARMv7 / ARMv6 Hardware** | Cannot run natively on this x86_64 host; covered by CI `ubuntu-24.04-arm` matrix (`multi-arch-native-and-emulated`) | **Blocked Locally (Hardware Unavailable)** |
