<div align="center">

<img src="icon.png" alt="Cuprum platform icon" width="112">

# CUPRUM

### One engineering workstation. A reproducible toolchain.

**A local-first, Linux-native engineering workstation manager and compute orchestration control plane built in Rust.**

[![Cuprum Production CI](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-orange.svg)](core/rust/rust-toolchain.toml)
[![Target: Linux](https://img.shields.io/badge/target-Linux%20(Native%20%26%20WSL2)-2ea44f.svg)](#platform-support)
[![Runtime: Rootless OCI](https://img.shields.io/badge/runtime-Rootless%20Podman%20%26%20Buildah-blue.svg)](#system-architecture)
[![Catalog: 137 Tools](https://img.shields.io/badge/catalog-137%20Tools%20%7C%2011%20Domains-6f42c1.svg)](registry/data/electronics-tools.json)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

[Quick Start](#quick-start) · [Architecture](#system-architecture) · [CLI Reference](#cli-command-surface) · [Qualification Evidence](#verification--qualification-evidence) · [AI Agent Guide](#for-ai-agents--contributors) · [HPC Roadmap](#hpc-control-plane--proposed-roadmap)

</div>

---

## Why Cuprum?

Modern hardware, embedded, RTL/FPGA, PCB, TCAD, RF/DSP, robotics, and AI/ML toolchains depend on conflicting compilers, C/C++ libraries, Python runtimes, kernel namespaces, and vendor SDKs. Installing everything directly onto a shared workstation produces brittle setups that cannot be reproduced across engineers or machines.

**Cuprum is an authoritative Rust control plane (`cuprum` CLI + `cuprumd` daemon)** that decouples toolchain resolution, container isolation, hardware passthrough, job scheduling, and local state from individual engineering applications.

### Core Architectural Guarantees

- **Local-First & User-Owned:** Works completely offline for local workflows. No central Cuprum account, SaaS backend, telemetry collector, or shared OAuth app is required.
- **Rust Owns Control; Python Stays Bounded:** All host diagnostics, architecture detection, SQLite state, dependency resolution, Podman/Buildah execution, scheduling, and policy live in Rust. Python is strictly confined to external Google OAuth, Drive, and Colab API adapters (`adapters/`, `interfaces/python/`).
- **Linux-Native (`target_os = "linux"`):** Builds and runs on Linux (native distributions and Windows 11 WSL2). PowerShell provides Windows host bootstrap/launching only.
- **Rootless Containers & Least Privilege:** Workloads execute inside per-tool/category rootless Podman OCI containers (`--cap-drop=ALL`, `--security-opt=no-new-privileges`, explicit device/network/GUI grants) rather than privileged Docker or blanket `/dev` mounts.
- **No Unverified Claims & No Package Hacks:** Verification levels distinguish metadata declarations from real upstream assets, built images, and executed workloads. Global `pip install` and `npm install` are prohibited; Python-only tools use strictly isolated `<TOOL_CATEGORY>-<TOOL_NAME>` virtual environments.

---

## Capabilities Overview

| Domain | Implemented Capabilities | Authoritative Reference |
|---|---|---|
| **Tool Catalog & Registry** | Canonical JSON registry covering **137 engineering tools** across **11 domains** (EDA/PCB, RTL/FPGA/ASIC, Embedded, TCAD/FEM, RF/DSP, AI/ML, Robotics/CV, Simulation, Utilities, Documentation, Cloud) with topological dependency resolution and upstream version discovery. | [registry-schema.md](docs/tool-library/registry-schema.md) |
| **Stage 0 Architecture Preflight** | Multi-layer compatibility gate separating physical host arch, process arch, Linux execution arch, package arch, and OCI image platform (`amd64`, `arm64`, `386`, `armhf`, `armel`). Hard-stops on cross-architecture mismatches. | [architecture-detection.md](docs/architecture/architecture-detection.md) |
| **Distribution-Agnostic Linux** | Host platform + kernel capability inspection across Debian, Ubuntu, Fedora/RHEL/Rocky/Alma, Arch, Alpine, and Gentoo (`apt`, `dnf`, `microdnf`, `pacman`, `apk`, `emerge`, `xbps`, `nix`), plus Tier 1–3 support classification. | [linux-platform-support.md](docs/architecture/linux-platform-support.md) |
| **OCI Lifecycle & Rollback** | Buildah image builds with digest pinning, lock-ordered SQLite v20 installation tracking, an 11-state tool lifecycle, interactive edition/license gating (e.g., OVITO Basic/Pro), and `:pre-update` digest rollback. | [installation-engine.md](docs/tool-library/installation-engine.md) |
| **Scoped Hardware Passthrough** | Discovers NVIDIA/AMD/Intel/DRI GPUs, Vulkan/OpenCL, USB, serial, JTAG/FPGA/SDR, and V4L2 cameras; generates explicit scoped `--device`, `--group-add`, and WSL2 `/dev/dxg` passthrough only on explicit user grant. | [hardware-passthrough-qualification.md](reports/p1/hardware-passthrough-qualification.md) |
| **Persistent Scheduler & Observability** | SQLite-backed priority + FIFO job queue (`cuprum_jobs.sqlite`) with multi-node DAG cycle detection, CPU/RAM/GPU capacity accounting, 9-stage trace recording, secret-redacted logs, and SHA-256 artifact provenance. | [scheduler-qualification.md](reports/p1/scheduler-qualification.md) |
| **Release & Security Hardening** | Pinned Rust `1.100.1`, Cosign OIDC keyless signing, dual SPDX + CycloneDX SBOMs, SLSA-style provenance verification (`cuprum release verify`), strict host env sanitization, and IPC frame/timeout hardening. | [release-engineering.md](docs/release/release-engineering.md) · [threat-model.md](docs/security/threat-model.md) |
| **Optional User-Owned Cloud** | Multi-account Google OAuth2 PKCE (DPAPI bridge on WSL2 / Secret Service on Linux) or Google Cloud ADC (`--mode adc`), automatic app-owned `CUPRUM` Drive folder provisioning (`drive.file`), and Google Colab CLI sessions with `/content/CUPRUM`. | [google-drive-integration.md](docs/architecture/google-drive-integration.md) · [google-oauth-setup.md](docs/google-oauth-setup.md) |

---

## System Architecture

```mermaid
flowchart LR
    User["Engineer / AI Agent"] --> CLI["cuprum CLI (Rust)"]
    User -. "First-Run Setup (127.0.0.1:5204)" .-> Reg["registration-server"]
    CLI <--> |"Versioned NDJSON over UDS<br/>/run/cuprum/cuprum.sock"| Daemon["cuprumd Daemon (Rust)"]

    subgraph Core["Rust Control Plane (core/rust)"]
        Daemon --> Engine["cuprum-core"]
        Engine --> Discovery["environment-engine &<br/>workload-analyzer"]
        Engine --> Policy["execution-policy &<br/>security-manager"]
        Engine --> Library["registry-engine, resolver-engine,<br/>tool-library, version-discovery"]
        Engine --> Jobs["scheduler-engine,<br/>telemetry-engine, result-manager"]
        Engine --> Containers["container-manager<br/>(Podman / Buildah)"]
        Engine --> Storage[("Local SQLite<br/>(cuprum*.sqlite)")]
    end

    Containers --> OCI["Rootless OCI Workloads<br/>(Per-Tool Userspace + Scoped Hardware)"]
    Engine -. "Versioned JSON stdio<br/>(User-Authorized Only)" .-> PyBridge["External Adapters (Python)"]
    PyBridge --> Drive["Google Drive v3 / Picker"]
    PyBridge --> Colab["Official Google Colab CLI"]
```

### 21-Crate Rust Workspace (`core/rust/`)

| Layer | Crates |
|---|---|
| **Control Plane & IPC** | `cuprum-core`, `ipc-server` (`cuprumd`), `cuprum-cli` (`cuprum`), `registration-server` |
| **Platform & Policy** | `environment-engine`, `execution-policy`, `security-manager`, `storage-manager` |
| **Tooling & Containers** | `registry-engine`, `resolver-engine`, `tool-library`, `version-discovery-engine`, `container-manager` |
| **Workloads & Telemetry** | `workload-analyzer`, `scheduler-engine`, `result-manager`, `telemetry-engine` |
| **External Orchestration Contracts** | `colab-manager`, `transfer-manager` |
| **HPC Contracts & Control Plane** | `hpc-contracts`, `hpc-control-plane` |

---

## Quick Start

### Prerequisites

- **Linux host or Windows 11 with WSL2** (Debian 13 `trixie` on `amd64` is the Tier 1 reference target)
- **Rootless container stack:** `podman`, `buildah`, `skopeo`, `fuse-overlayfs`, `uidmap`
- **Build from source:** Rust toolchain **`1.100.1`** (`core/rust/rust-toolchain.toml`), `pkg-config`, OpenSSL & SQLite dev headers, Python 3.11+ (`venv` for adapters/tests)

### Option A — Signed Linux Release Installer

```bash
# Inspect options and review signature verification requirements before running
bash distribution/linux/install.sh --help
```

See [installer-entrypoints.md](docs/installation/installer-entrypoints.md) and [one-command-installer.md](docs/installation/one-command-installer.md) for Linux native and Windows 11 + WSL2 (`distribution/windows/install.ps1` -> `installer/windows/Install-Cuprum.ps1`) setup.

### Option B — Build, Test & Activate from Source

```bash
git clone https://github.com/callmetechnophile/cuprum.git
cd cuprum

# Build and test the 21-crate Rust workspace
cargo build --locked --manifest-path core/rust/Cargo.toml --workspace
cargo test --locked --manifest-path core/rust/Cargo.toml --workspace

# Activate the platform (acquires lock, starts/checks cuprumd, probes host & Podman)
./core/rust/target/debug/cuprum --activate
./core/rust/target/debug/cuprum status
./core/rust/target/debug/cuprum doctor
```

> **Terminal Identity:** `cuprum --activate` renders the embedded `icon.png` branding via the Kitty Graphics Protocol where supported (or clean ANSI/Unicode fallback automatically; pass `--no-graphics` or `--json` for scripted use).

---

## CLI Command Surface

Run `cuprum --help` against your installed binary for the complete, authoritative flags.

### Platform, Diagnostics & Release Verification

| Command | Purpose |
|---|---|
| `cuprum --activate [--no-graphics] [--json]` | Initialize workspace, acquire lock, start `cuprumd`, verify IPC & Podman health |
| `cuprum status` / `cuprum health` / `cuprum doctor` | Live daemon, subsystem, runtime, schema v20, and host diagnostic checks |
| `cuprum architecture` / `cuprum platform` / `cuprum env` | Multi-layer arch preflight report, Linux distro/PM/kernel inspection, and support tier |
| `cuprum release verify --manifest ... --artifact ... --arch ...` | Verify Cosign signature, SHA-256 digest, OIDC identity, target arch, and provenance |
| `cuprum diagnostics [--out <zip>]` / `cuprum shutdown` | Export secret-redacted diagnostic bundle; gracefully stop daemon with backup |

### Tool Library, Workloads, Scheduler & State

| Command | Purpose |
|---|---|
| `cuprum library <list\|search\|categories\|inspect>` | Browse all 137 tools across 11 engineering domains |
| `cuprum tool <install\|inspect\|status\|uninstall\|rollback>` | Manage demand-driven per-tool OCI installs, editions, and `:pre-update` rollbacks |
| `cuprum update <check\|list\|inspect\|all\|history>` | Upstream version discovery and user-authorized batch/single updates |
| `cuprum resolve <tool_id...>` / `cuprum containers <list\|build>` | Resolve dependency DAGs and inspect/Buildah-build container images |
| `cuprum projects <create\|list\|get\|add-tool>` | Manage engineering projects persisted in local SQLite |
| `cuprum jobs <submit\|list\|inspect\|logs\|queue\|cancel\|retry>` | Submit and monitor prioritized local Podman workloads with trace/artifact provenance |
| `cuprum backup <create\|list>` / `cuprum restore <archive>` | Create and verify SHA-256 workspace backups cleanly |

### Optional User-Owned Cloud Integrations

| Command | Purpose |
|---|---|
| `cuprum auth configure` / `cuprum auth login --email <email> [--mode oauth2\|adc]` | Inspect local OAuth/Picker setup and authenticate your personal Google account (automatically creates/connects an app-owned `CUPRUM` folder in Drive under `drive.file` unless `--no-auto-folder`) |
| `cuprum auth <status\|accounts\|switch\|logout\|revoke>` | Multi-account OS-isolated credential management |
| `cuprum drive <ensure\|status\|connect\|initialize\|sync\|list\|picker>` | Create/connect `CUPRUM` in Google Drive, sync manifests/results bidirectionally, or resolve conflicts without committing credentials |
| `cuprum colab <detect\|auth\|new\|ensure-workspace\|sessions\|exec\|stop>` | Manage Google Colab CLI sessions (`--mode adc\|oauth2`); `cuprum colab new` auto-creates `/content/CUPRUM/{projects,manifests,results}` |

---

## Verification & Qualification Evidence

Cuprum enforces strict truthfulness: **a catalog entry or container build is never reported as live runtime verification.**

### Platform Support Classification

| Classification | Environments | Meaning |
|---|---|---|
| **Tier 1 — Tested** | Debian 13 `amd64` (native & Windows 11 WSL2) | Full native build, daemon lifecycle, rootless Podman/Buildah, and domain workloads qualified |
| **Tier 2 — Capability-Checked** | Ubuntu 24.04, Fedora 41, Rocky Linux 9, Arch Linux, Alpine 3.21, Gentoo | Host discovery, package-manager adapters, and container CI matrix verified; per-distro full runtime matrix varies |
| **Host Only** | Windows 11 (WSL2 host), macOS (remote/VM Linux host) | Not native Cuprum runtime targets |
| **Tier 3 — Unsupported / Blocked** | Android, ChromeOS, or hosts lacking user namespaces / seccomp / OverlayFS | Rejected fail-closed during kernel preflight |

### Tool Verification Matrix & P1 Qualification Summary

Per the [P1 Complete Qualification Report](reports/p1/p1-complete-qualification-report.md) and [Tool Verification Matrix](reports/p1/tool-verification-matrix.md):

- **Catalog Consistency:** `137` unique canonical tools across `11` categories (`134` `verified`, `1` `partially_verified`, `2` `requires_validation`).
- **Schema-Driven Tool & Pod Manifests:** Authoritative JSON Schema [tool-pod-spec.schema.json](registry/schema/tool-pod-spec.schema.json) drives [tool-pods.json](registry/catalog/tool-pods.json), [pod-manifests.json](registry/catalog/pod-manifests.json), all `environments/` pod `Containerfile`s (`org.cuprum.schema_sha256` / `org.cuprum.pod_spec_sha256`), and the complete 137-tool [Master Tool Requirements Table](docs/tool-library/tool-requirements-table.md) (running requirements with versions, installation conditions, measured sizes, and repo links). Updating any schema or catalog entry automatically reconciles tool requirements and stale pods via `cuprum schema sync`, `registry/validation/sync_schema_updates.py`, and [schema-update-automation.yml](.github/workflows/schema-update-automation.yml).
- **Verification Levels (`0`–`5`):** `10` Level-5 (full live runtime + workload verified), `104` Level-4 (including 7 isolated `<TOOL_CATEGORY>-<TOOL_NAME>` venv OCI images and all Debian 13 APT tools verified in ephemeral Podman runs), `20` Level-3, `0` Level-2, and `3` Level-1 blocked/restricted entries (`95/95` Debian APT dependencies verified; zero global `pip`/bare `npm` tool installs).
- **7/7 Domain Workloads Passed & Reproduced** (`workloads/examples/`): `eda_pcb_rc`, `rtl_verification` (4-stage DAG: `iverilog`, `verilator`, `yosys`, `sby`+`z3`), `embedded_firmware`, `tcad_fem`, `rf_dsp_fft`, `aiml_inference`, and `robotics_cv` (`20/20` scheduled Podman jobs passed across 2 reproducibility runs).
- **CI Gates ([ci.yml](.github/workflows/ci.yml)):** `Rust Fmt, Clippy & Security Audit` (`cargo fmt`, `clippy -D warnings`, `cargo test`, `cargo audit`), `Debian 13 Authoritative Execution & Podman Checks`, `Multi-Arch Platform Gate` (`amd64` + `arm64`), `Multi-Distro Matrix` (Debian, Ubuntu, Fedora, Rocky, Arch, Alpine), `Extended Package Manager Probes` (`emerge`, `xbps`), `P1.1 RTL Workload`, `Rootless Podman Rollback`, and `Windows WSL2 PowerShell AST`.
- **Honest Known Blockers:**
  - `3` catalog tools (`openvaf`, `saleae_logic`, `apache_tvm`) remain honestly non-`verified` due to LLVM 19 build incompatibility or proprietary EULA/device requirements (the 7 Python-only tools — `semiconductor_tcad-devsim`, `ic_design-cace`, `pcb_cad-kikit`, `pcb_cad-gerbonara`, `pcb_cad-pcb_tools`, `instrumentation-openhtf`, and `ai_ml-litert` — are now installed and verified inside isolated `/opt/cuprum/venvs/<TOOL_CATEGORY>-<TOOL_NAME>` OCI containers and `D:\Packages\venvs\` host venvs).
  - Physical USB/serial/JTAG/V4L2 passthrough requires real host hardware attached (`BLOCKED` in headless/virtual environments lacking `/dev/bus/usb`).
  - Live Google Drive / Colab CI tests stay skipped unless user-owned credentials are supplied locally (`CUPRUM_TEST_DRIVE_*` / `gcloud` ADC).

---

## Repository Structure

```text
adapters/       Python external-service adapters ONLY (Google OAuth/Drive v3/Picker, Google Colab CLI)
audit/          Historical forensic audits and production-readiness baselines
conductor/      Spec-driven Conductor tracks (spec.md, plan.md, metadata)
core/rust/      Authoritative 21-crate Rust workspace (cuprum CLI, cuprumd daemon, core engines)
dependencies/   Cross-tool APT/system dependency manifests
distribution/   Signed-release Linux installer, Windows/WSL2 wrapper, packaging & checksum scripts
docs/           Architecture, CLI, installation, release, security, and tool-library specifications
environments/   Category-level and per-tool rootless Containerfiles
installer/      Windows PowerShell WSL2 installer and Linux provisioning helpers
interfaces/     Python API contracts (cuprum_api) and unit/OAuth test suites
launcher/       Platform launcher helpers
registry/       Canonical 137-tool catalog, JSON schemas, validators, compatibility & verification reports
reports/        P0, P1, qualification, release, and security evidence reports
scripts/        Verification and catalog tooling scripts
tests/          Integration, compatibility, and adversarial security test suites
workloads/      7 engineering domain workload fixtures and qualification runners
```

---

## For AI Agents & Contributors

If you are an AI coding agent or new contributor inspecting this repository, follow these project invariants:

1. **Read the Architecture Boundaries First:**
   - Start with [overview.md](docs/architecture/overview.md), [component-boundaries.md](docs/architecture/component-boundaries.md), and [command-reference.md](docs/cli/command-reference.md).
   - **Never** move local installation, registry state, Podman/Buildah control, host probing, or SQLite ownership from Rust (`core/rust/`) into Python (`adapters/`, `interfaces/`).
   - **Never** add native Windows/macOS targets to Rust crates (`core/rust/crates/cuprum-cli/src/lib.rs` enforces `target_os = "linux"`).
2. **Follow Spec-Driven Tracks (`conductor/`):**
   - Active and historical implementation tracks live in [`conductor/tracks.md`](conductor/tracks.md) (`spec.md` + `plan.md`). Update track docs alongside non-trivial changes.
3. **Preserve Strict Tooling & Security Rules:**
   - **Zero global `pip install` or bare `npm install`** for catalog engineering tools (`registry/data/electronics-tools.json` is the 137-tool source of truth); Python-only tools use strictly isolated `<TOOL_CATEGORY>-<TOOL_NAME>` virtual environments (`/opt/cuprum/venvs/` in OCI containers, `D:\Packages\venvs\` locally).
   - **Zero real emails, tokens, API keys, folder IDs, or client secrets** in commits, tests, fixtures, or reports (`security-manager` / `redact_sensitive_text` test vectors use synthetic `@example.com` and dummy prefixed strings only).
   - **Always verify directly** after editing:
     ```bash
     cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check
     cargo clippy --manifest-path core/rust/Cargo.toml --workspace --all-targets --all-features --locked -- -D warnings
     cargo test --locked --manifest-path core/rust/Cargo.toml --workspace
     python3 registry/validation/validate_registry.py
     pytest -ra tests interfaces/python/tests
     ```
   - On WSL2/Linux hosts with custom build caches, keep Rust/Python caches off constrained system partitions (e.g., set `CARGO_TARGET_DIR` / `CARGO_HOME` / `RUSTUP_HOME` appropriately).

---

## Implemented Features & Planned Roadmap

- **Implemented on `main`:** Single-user/multi-account Mutation Mode (`M0`–`M7`, SQLite schema `v20`, project workspaces, policy authorization, SSH identity, and resource-aware execution), automatic NVIDIA CUDA GPU compute discovery and rootless Podman GPU PTX verification (`cuprum-core::cuda_compute`), and P0/P1 APT distribution & security hardening.
- **Planned Proposals (Not Implemented for Live Sync/Scheduling):** OpenPBS multi-node cluster execution (`hpc-contracts` / `hpc-control-plane` remain contract/control-plane foundations; live cluster scheduling and MCP write operations are unimplemented) and optional SurrealDB cloud state sync ([surrealdb-local-cloud-architecture.md](docs/architecture/surrealdb-local-cloud-architecture.md)).

---

## Contributing, Support & License

- **Contributing:** See [contributor-workflow.md](docs/development/contributor-workflow.md). Distinguish mocked unit tests, container-userspace tests, native-host checks, and physical hardware tests in every PR.
- **Bug Reports:** Include your Git commit / `cuprum --version`, Linux distro + kernel + architecture (native vs WSL2), sanitized `cuprum doctor` / `cuprum diagnostics` output, and reproduction steps.
- **Contact:** [@callmetechnophile on Instagram](https://www.instagram.com/callmetechnophile)
- **License:** Licensed under the [MIT License](LICENSE). Third-party engineering tools, container base images, and external cloud services retain their respective licenses and terms.

---

<div align="center">

**Cuprum — engineering environments you can inspect, reproduce, and control.**

</div>
