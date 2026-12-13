# Implementation Plan: Cuprum Platform Foundation & Phased Implementation

**Track ID:** cuprum-platform_20261213
**Spec:** spec.md
**Created:** 2026-12-13
**Status:** [x] Complete (Phases 1–6 Implemented & Verified)

## Overview

Build Cuprum incrementally across six gated phases, starting with **Phase 1 (Verified Tool Registry & JSON Schema)** and **Phase 2 (15-Crate Rust Core Foundation)**, followed by Python IPC/Drive, Simulation Footprint Analyzer, Compute Router/Colab/Hybrid Workflows, and End-to-End Integration + Installer/Container Definitions. Every phase ends with compilation, test execution, schema validation, and factual reporting.

## Phase 1: Electronics Engineering Tool Registry & Schema

Research and verify official upstream repositories, package sources, licenses, and metadata for all ~99 distinct tools across categories A–K (excluding ANSYS and COMSOL), formalize the JSON Schema Draft 2020-12 contract, and validate all generated registry manifests.

### Tasks

- [x] Task 1.1: Create repository skeleton (`registry/`, `core/rust/`, `interfaces/python/`, `adapters/`, `environments/`, `workloads/`, `tests/`, `docs/`, `installer/`, `launcher/`).
- [x] Task 1.2: Author formal JSON Schema Draft 2020-12 at `registry/schema/tool-registry.schema.json` enforcing tool IDs, sources, version/verification status, separated size estimates, container config, hardware requirements, execution modes, installation commands, and verification metadata.
- [x] Task 1.3: Research and verify official websites, upstream repositories, licenses, package sources, and latest verifiable versions for all inventory tools in Categories A–K via live web search; mark unverified fields as `null` with explicit status.
- [x] Task 1.4: Populate `registry/data/categories.json`, `registry/data/electronics-tools.json`, `registry/data/dependencies.json`, `registry/data/compatibility.json`, and `registry/data/source-verification.json`.
- [x] Task 1.5: Write automated validation suite in `registry/validation/` and `tests/compatibility/` verifying schema conformance, uniqueness of tool IDs, absence of ANSYS/COMSOL, and source-verification consistency.

### Verification

- [x] Run schema and data integrity validator against all 5 JSON data files and confirm 0 schema errors and complete reporting of verified vs. `null`/unverified fields.

## Phase 2: Rust Core Workspace Foundation

Establish the authoritative 15-crate Rust workspace under `core/rust/` with SQLite persistence, versioned JSON IPC, storage budget enforcement, environment discovery, and Podman/Buildah abstractions.

### Tasks

- [x] Task 2.1: Initialize `core/rust/Cargo.toml` workspace and scaffold all 15 crates: `cuprum-core`, `registry-engine`, `resolver-engine`, `container-manager`, `environment-engine`, `workload-analyzer`, `execution-policy`, `scheduler-engine`, `colab-manager`, `transfer-manager`, `result-manager`, `storage-manager`, `security-manager`, `telemetry-engine`, `ipc-server`.
- [x] Task 2.2: Implement `registry-engine` (JSON manifest loader, SQLite catalog sync, category/tool queries, missing/unverified detection) and `resolver-engine` (dependency graph resolution, conflict/cycle detection, version pinning, source integrity checks).
- [x] Task 2.3: Implement `storage-manager` (50 GB logical budget tracking across Podman cache, package caches, and staging; warnings at 40 GB and 45 GB; hard staging stop at 50 GB; strict non-deletion of user projects/results).
- [x] Task 2.4: Implement `environment-engine` (WSL/Debian, CPU, RAM, disk, NVIDIA driver/GPU, Podman/Buildah, GUI/hardware access detection) and `container-manager` (Podman/Buildah command generation, category image isolation, volume/resource limits, installed tool tracking).
- [x] Task 2.5: Implement `execution-policy`, `security-manager`, `telemetry-engine`, `result-manager`, `transfer-manager`, `colab-manager`, `scheduler-engine`, and `ipc-server` (versioned protocol `1.0`, request validation, timeouts, structured error codes, streaming job events, graceful shutdown over `/run/cuprum/cuprum.sock` on Unix).
- [x] Task 2.6: Write unit and integration tests inside `core/rust/` covering registry queries, dependency cycles/conflicts, storage budget thresholds (40/45/50 GB), execution policy rejection of silent fallback, and IPC message serialization/validation.

### Verification

- [x] Run `cargo check --workspace` and `cargo test --workspace` and record exact compiler and test output.

## Phase 3: Python API & Google Drive Synchronization

Build the Python API package and CLI under `interfaces/python/` and Google Drive sync adapter under `adapters/google-drive/`, strictly routing platform operations through the Rust IPC layer.

### Tasks

- [x] Task 3.1: Implement `serialization`, `authentication` (OAuth2 + secure keyring/token handling, log redaction), and Unix Domain Socket IPC client (`cuprum_api` core transport) connecting to `/run/cuprum/cuprum.sock`.
- [x] Task 3.2: Implement `registry_client`, `job_client`, `storage_client`, and `cli` modules matching the documented `CuprumClient` API (`client.registry.load()`, `get_category()`, `export_json()`, `import_json()`, workload submission, status, results).
- [x] Task 3.3: Implement `drive_adapter` (`adapters/google-drive/` + `cuprum_api.drive_adapter`) for registry manifests, schemas, category indexes, user YAML configs, and checksum-verified backups with conflict detection, retry handling, and local caching (never storing binaries/container images).
- [x] Task 3.4: Write automated Python tests for IPC framing, registry round-trips, Drive sync conflict detection, retry behavior, and OAuth credential redaction using mocked Drive APIs.

### Verification

- [x] Run `pytest` on `interfaces/python/tests/` and `tests/unit/` + `tests/security/` and verify all tests pass.

## Phase 4: Simulation Footprint Analyzer

Implement tool-specific workload profiles and the Rust `workload-analyzer` engine to compute transparent pre-run computational footprints without fabricating benchmark data.

### Tasks

- [x] Task 4.1: Define structured YAML/JSON tool workload profile schemas and initial adapters under `workloads/analyzers/` and `workloads/profiles/` (TCAD/DEVSIM/Elmer, IC/ngspice/OpenROAD, FPGA/Verilator/Yosys/nextpnr, PCB/OpenEMS, RF/GNU Radio, AI/ML/PyTorch).
- [x] Task 4.2: Implement Rust `workload-analyzer` estimation logic returning value, unit, confidence level (`low`/`medium`/`high`/`unknown`), estimation method, and `measured` vs `predicted` flag, keeping RAM, temp storage, output artifacts, transfer overhead, and install overhead strictly separate.
- [x] Task 4.3: Integrate `result-manager` actual measured footprint capture after execution without overwriting predicted fields.
- [x] Task 4.4: Add unit tests verifying footprint calculation edge cases, missing parameter handling (`null`), and separation of RAM vs disk metrics.

### Verification

- [x] Run Rust `workload-analyzer` tests and Python footprint profile validation tests.

## Phase 5: Compute Routing Engine, Colab & Hybrid Workflows

Implement hardware vs. Colab capability evaluation, mandatory user confirmation gating, official Colab CLI adapter isolation, and staged hybrid workflow execution.

### Tasks

- [x] Task 5.1: Implement routing decision matrix in `execution-policy` and `cuprum-core` comparing workload footprint against local hardware (`environment-engine`) and Colab runtime capabilities (`colab-manager`).
- [x] Task 5.2: Enforce mandatory interactive confirmation ("Where do you want to run this simulation?") in Rust `execution-policy` + Python CLI/API, blocking execution until explicit confirmation token is recorded and rejecting incompatible environments without silent fallback.
- [x] Task 5.3: Implement isolated Colab adapter (`adapters/google-colab/` + `colab_adapter`) using official Colab CLI/supported runtime APIs for auth, runtime discovery/provisioning, pre-upload transfer approval prompt, bootstrap environment setup, execution, checkpoint/artifact retrieval, and cleanup.
- [x] Task 5.4: Implement staged workflow graph under `workloads/workflows/` and `scheduler-engine` supporting `Local preprocessing -> Colab computation -> Local postprocessing`, with explicit rejection of unpartitionable workflows.
- [x] Task 5.5: Write tests for local/Colab routing decisions, mandatory confirmation enforcement, incompatible mode rejection, job cancellation, and mocked Colab lifecycle.

### Verification

- [x] Run routing, policy, Colab mock, and hybrid workflow tests across Rust and Python.

## Phase 6: Container Environments, Installer, Integration & Docs

Deliver category container recipes, Windows/WSL2 PowerShell installer/launcher scripts targeting `D:\Electronics`, end-to-end integration tests, architecture diagrams, and verified-vs-unverified audit reports.

### Tasks

- [x] Task 6.1: Author modular Podman/Buildah Containerfiles and config manifests under `environments/` (`tcad`, `icdesign`, `fpga`, `pcb`, `embedded`, `rf-dsp`, `aiml`, `instrumentation`, `documentation`) and `adapters/podman/` without monolithic images or proprietary redistribution.
- [x] Task 6.2: Implement `installer/install.ps1`, `installer/configure-wsl.ps1`, `installer/uninstall.ps1`, and `launcher/cuprum.ps1` targeting `D:\Electronics` and `D:\Packages`, safely detecting/reusing compatible Debian 13 WSL2 without overwriting existing distros.
- [x] Task 6.3: Add end-to-end integration, security, and compatibility tests under `tests/integration/`, `tests/security/`, and `tests/compatibility/`.
- [x] Task 6.4: Author documentation under `docs/architecture/`, `docs/installation/`, and `docs/api/` including Mermaid architecture diagrams, verified-vs-unverified integration list, and known limitations.

### Verification

- [x] Run full workspace compilation, full Python/Rust test suites, PowerShell syntax/PSScriptAnalyzer checks (if available), and schema validation; report all executed outputs and unverified runtime items (e.g., live WSL2 Debian 13 / live Colab runtime if not provisioned on host).

## Final Verification

- [x] All acceptance criteria met
- [x] Rust workspace builds cleanly and all unit/integration tests pass
- [x] JSON Schema validation passes across all registry manifests
- [x] Python API/CLI/Drive/Colab/Footprint tests pass
- [x] Documentation, architecture diagrams, and verification audit report complete
