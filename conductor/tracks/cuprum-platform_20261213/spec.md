# Specification: Cuprum Platform Foundation & Phased Implementation

**Track ID:** cuprum-platform_20261213
**Type:** Feature
**Created:** 2026-12-13
**Status:** Draft

## Summary

Design and implement **Cuprum**, a modular electronics engineering workstation and compute orchestration platform anchored by a verified JSON tool registry, a 15-crate Rust core engine, a Python API/CLI over Unix Domain Sockets, Google Drive manifest synchronization, Podman/Buildah category containers on `D:\Electronics`, a Simulation Footprint Analyzer, and a confirmation-gated Compute Routing Engine supporting Local WSL2, Google Colab, and staged Hybrid workflows.

## Context

`D:\cuprum` is currently an empty workspace. Host discovery confirms Windows 11 with Rust `1.100.0`, Node `v22.22.3`, Git `2.56.1`, Conda Python `3.11.18`, `uv 0.11.14`, NVIDIA RTX 5050 Laptop GPU (`8151 MiB`), 16 logical CPUs, ~23.3 GiB RAM, and ~251.7 GiB free on `D:`. WSL2 currently has only `docker-desktop` registered and `wsl -l -v` fails with a missing path error; Debian 13 Minimal, Podman, and Buildah are not yet provisioned on the host.

## User Story

As an electronics engineer, I want a unified workstation manager with a verified tool registry, isolated category containers, accurate pre-run computational footprint estimates, and explicit confirmation-gated local/Colab execution routing so that I can run TCAD, IC design, FPGA, PCB, embedded, RF/DSP, and ML workloads reliably without silent fallbacks, dependency conflicts, or uncontrolled disk usage.

## Acceptance Criteria

- [ ] **Phase 1 (Registry)**: Formal JSON Schema Draft 2020-12 (`registry/schema/tool-registry.schema.json`) and complete verified manifests (`electronics-tools.json`, `categories.json`, `dependencies.json`, `compatibility.json`, `source-verification.json`) covering all 11 categories and all listed tools (excluding ANSYS and COMSOL), with zero invented URLs/versions/measurements and automated schema validation passing.
- [ ] **Phase 2 (Rust Core)**: Cargo workspace under `core/rust/` containing all 15 required crates (`cuprum-core`, `registry-engine`, `resolver-engine`, `container-manager`, `environment-engine`, `workload-analyzer`, `execution-policy`, `scheduler-engine`, `colab-manager`, `transfer-manager`, `result-manager`, `storage-manager`, `security-manager`, `telemetry-engine`, `ipc-server`), SQLite registry persistence, 50 GB logical cache budget enforcement (warn at 40 GB, critical at 45 GB, block staging at 50 GB), environment discovery, Podman/Buildah command abstraction, and versioned JSON IPC over `/run/cuprum/cuprum.sock` (with unit tests passing).
- [ ] **Phase 3 (Python API & Drive)**: Python package under `interfaces/python/` (`cuprum_api`, `registry_client`, `drive_adapter`, `colab_adapter`, `job_client`, `storage_client`, `cli`, `serialization`, `authentication`) communicating via Rust IPC, plus OAuth2 Google Drive sync for manifests/schemas/configs only (no binaries, no credential leaks), verified by round-trip and mocked unit tests.
- [ ] **Phase 4 (Footprint Analyzer)**: Tool-specific workload profiles under `workloads/` distinguishing static install, runtime RAM, runtime temp storage, output artifact, transfer, and measured footprints with confidence & estimation method metadata.
- [ ] **Phase 5 (Compute Router & Colab/Hybrid)**: Hardware & Colab capability assessment, mandatory confirmation prompt before any execution, rejection of incompatible modes without silent fallback, official Colab CLI adapter isolation, and staged Hybrid workflow graph (`Local preprocessing -> Colab computation -> Local postprocessing`).
- [ ] **Phase 6 (Integration & Installer)**: PowerShell installer/WSL2 Debian 13 detector (`D:\Electronics`, non-destructive to existing distros), category container definitions under `environments/`, end-to-end mocked/local tests, architecture diagrams, and complete verified-vs-unverified integration report.

## Dependencies

- Live web lookup (`search_web`) for upstream tool repositories, official sites, licenses, and latest stable releases during Phase 1. (Note: Context7 MCP server is not mounted in this session; `search_web` will be used for live lookup.)
- Rust `cargo` (`1.100.0` installed on Windows; Linux target/WSL2 Debian 13 required for native Linux UDS/Podman runtime execution).
- Python (`3.11.18` Conda / `uv` available on Windows for Phase 1 validation and Phase 3 tests).

## Out of Scope

- Adding ANSYS or COMSOL to the installation catalogue (externally managed).
- Hosting software binaries, container layers, or upstream mirrors in Google Drive.
- Reverse-engineering undocumented Google Colab endpoints or assuming nested Podman inside Colab.
- Claiming real authenticated Colab execution passes without running against an authenticated Colab runtime.
- Modifying/installing WSL2 system packages or creating `D:\Electronics` until installer/WSL phases are explicitly approved.

## Technical Notes

- **Cross-platform IPC development**: Windows Rust (`x86_64-pc-windows-gnu`) supports compiling shared Rust crates and unit tests immediately; Unix Domain Sockets (`/run/cuprum/cuprum.sock`) require `#[cfg(unix)]` (with explicit transport abstraction / named-pipe or TCP-loopback-dev-disabled error on Windows, and full UDS verification inside Linux/WSL2).
- **Zero-fabrication policy**: Unknown sizes, versions, CUDA specs, or Colab compatibility must remain `null` with `verification_status: "unverified"` or `"requires_validation"`.
