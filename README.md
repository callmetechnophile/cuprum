<div align="center">

<img src="icon.png" alt="Cuprum platform icon" width="112">

# CUPRUM

### Deterministic, Rootless Linux Engineering Workstations

**A local-first engineering environment manager, tool catalog, and rootless compute control plane built in Rust.**

[![Cuprum Production CI](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml)
[![CodeQL](https://github.com/callmetechnophile/cuprum/actions/workflows/codeql.yml/badge.svg?branch=main)](https://github.com/callmetechnophile/cuprum/actions/workflows/codeql.yml)
[![Release](https://img.shields.io/github/v/release/callmetechnophile/cuprum?label=release)](https://github.com/callmetechnophile/cuprum/releases/tag/v1.0.0)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-orange.svg)](core/rust/rust-toolchain.toml)
[![Target: Linux](https://img.shields.io/badge/target-Linux%20(Native%20%26%20WSL2)-2ea44f.svg)](#platform-support)
[![Runtime: Rootless OCI](https://img.shields.io/badge/runtime-Rootless%20Podman%20%26%20Buildah-blue.svg)](#system-architecture)
[![Catalog: 137 Tools](https://img.shields.io/badge/catalog-137%20Tools%20%7C%2011%20Domains-6f42c1.svg)](registry/data/electronics-tools.json)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

[Quick Start](#quick-start) · [Architecture](#system-architecture) · [CLI Reference](#cli-command-surface) · [Qualification Evidence](#verification--qualification-evidence) · [Security](#security--release-engineering) · [Contributing & Agents](#for-developers--ai-agents)

</div>

---

## Overview

Engineering toolchains across **EDA/PCB, RTL/FPGA/ASIC, Embedded Systems, TCAD/FEM, RF/DSP, Robotics/CV, and AI/ML** frequently conflict on system libraries, compilers, Python interpreters, kernel namespaces, and hardware SDKs.

**Cuprum** provides an authoritative Rust control plane (`cuprum` CLI + `cuprumd` user-session daemon) paired with SQLite state persistence, strict host/architecture preflight gates, and rootless Podman/Buildah OCI containers so every toolchain executes cleanly without polluting the host OS.

### Design Principles

- **Local-First & Offline-Capable:** Zero required SaaS backend, telemetry, or central account. Optional Google Drive / Colab integrations operate strictly with user-owned credentials.
- **Rust Control Plane; Bounded Adapters:** All host inspection, SQLite state, dependency resolution, rootless Podman/Buildah orchestration, job scheduling, and security policy enforcement live in Rust (`core/rust/`). Python (`adapters/`, `interfaces/python/`) is restricted strictly to external Google OAuth, Drive, and Colab APIs.
- **Linux-Native (`target_os = "linux"`):** Runs natively on Linux distributions and inside Windows 11 WSL2. PowerShell scripts serve exclusively as a Windows-side WSL2 bootstrapper.
- **Rootless & Least Privilege:** Containers run rootless with `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` by default, and explicit grant-checked device/network passthrough.
- **Evidence-Gated Catalog:** Tool verification strictly separates metadata from validated artifacts, isolated builds, and executed domain workloads. Global `pip install` and bare `npm install` are prohibited; Python-only tools use isolated `<TOOL_CATEGORY>-<TOOL_NAME>` virtual environments.

---

## Quick Start

### Prerequisites

- **OS:** Linux (Debian 13 `trixie` on `amd64` is Tier 1; native hosts or Windows 11 WSL2).
- **Container Runtime:** Rootless `podman`, `buildah`, `skopeo`, `fuse-overlayfs`, `uidmap`.
- **Source Build (Optional):** Rust **`1.100.1`** ([rust-toolchain.toml](core/rust/rust-toolchain.toml)), `pkg-config`, `libssl-dev`, `libsqlite3-dev`, `python3` (`venv` for adapters/tests).

### Option 1 — Install Debian / Ubuntu Package (`amd64`)

Download the `.deb` and checksum from [GitHub Releases (`v1.0.0`)](https://github.com/callmetechnophile/cuprum/releases/tag/v1.0.0):

```bash
sha256sum -c cuprum_0.1.0_amd64.deb.sha256
sudo apt install ./cuprum_0.1.0_amd64.deb

# Verify binary & host readiness
cuprum --version
cuprum architecture
cuprum doctor
```

> Packages install `cuprum` and `cuprumd` under `/usr/bin/`, registry/schema assets under `/usr/share/cuprum/`, and a **user-session** unit at `/usr/lib/systemd/user/cuprumd.service` (no root daemon is started at install time; user workspaces and SQLite data remain preserved across `apt remove` and `apt purge`).

### Option 2 — Build, Test & Activate from Source

```bash
git clone https://github.com/callmetechnophile/cuprum.git
cd cuprum

# Build and test the 21-crate Rust workspace
cargo build --locked --manifest-path core/rust/Cargo.toml --workspace
cargo test --locked --manifest-path core/rust/Cargo.toml --workspace

# Activate the platform as a regular user (acquires lock, starts cuprumd, probes Podman)
./core/rust/target/debug/cuprum --activate
./core/rust/target/debug/cuprum status
./core/rust/target/debug/cuprum doctor
```

### Option 3 — Release Installer Scripts

```bash
bash distribution/linux/install.sh --help
```

See [installer-entrypoints.md](docs/installation/installer-entrypoints.md) and [one-command-installer.md](docs/installation/one-command-installer.md) for Linux installer flags and Windows 11 WSL2 setup (`distribution/windows/install.ps1` -> `installer/windows/Install-Cuprum.ps1`).

---

## System Architecture

```mermaid
flowchart LR
    User["Developer / AI Agent"] --> CLI["cuprum CLI (Rust)"]
    User -. "First-Run Setup (127.0.0.1:5204)" .-> Reg["registration-server"]
    CLI <--> |"Versioned NDJSON over UDS<br/>/run/cuprum/cuprum.sock"| Daemon["cuprumd Daemon (Rust)"]

    subgraph Core["Rust Control Plane (core/rust)"]
        Daemon --> Engine["cuprum-core"]
        Engine --> Discovery["environment-engine &<br/>workload-analyzer"]
        Engine --> Policy["execution-policy &<br/>security-manager"]
        Engine --> Library["registry-engine, resolver-engine,<br/>tool-library, version-discovery"]
        Engine --> Jobs["scheduler-engine,<br/>telemetry-engine, result-manager"]
        Engine --> Containers["container-manager<br/>(Podman / Buildah)"]
        Engine --> Storage[("Local SQLite<br/>(cuprum*.sqlite, v20)")]
    end

    Containers --> OCI["Rootless OCI Workloads<br/>(Per-Tool Userspace + Scoped Hardware)"]
    Engine -. "Versioned JSON stdio<br/>(User-Authorized Only)" .-> PyBridge["External Adapters (Python)"]
    PyBridge --> Drive["Google Drive v3 / Picker"]
    PyBridge --> Colab["Official Google Colab CLI"]
```

### 21-Crate Rust Workspace (`core/rust/`)

| Layer | Crates | Responsibility |
|---|---|---|
| **Control Plane & IPC** | `cuprum-core`, `ipc-server` (`cuprumd`), `cuprum-cli` (`cuprum`), `registration-server` | Activation, UDS NDJSON IPC, local web onboarding, project/mutation orchestration (`M0`–`M7`) |
| **Platform & Policy** | `environment-engine`, `execution-policy`, `security-manager`, `storage-manager` | Multi-layer arch/kernel preflight, CUDA/hardware discovery, AES-256-GCM keystore, disk budgets |
| **Tooling & Containers** | `registry-engine`, `resolver-engine`, `tool-library`, `version-discovery-engine`, `container-manager` | 137-tool catalog, topological DAG resolution, SSRF-hardened version checks, rootless Podman/Buildah |
| **Workloads & Telemetry** | `workload-analyzer`, `scheduler-engine`, `result-manager`, `telemetry-engine` | Priority + FIFO job queue, resource capacity accounting, 9-stage traces, redacted logs |
| **External & HPC Contracts** | `colab-manager`, `transfer-manager`, `hpc-contracts`, `hpc-control-plane` | Cloud session/transfer contracts and planned OpenPBS cluster schemas/adapters |

---

## Core Capabilities

| Capability | Summary | Reference |
|---|---|---|
| **137-Tool Registry & DAG Resolver** | Schema-driven catalog across 11 engineering domains with topological dependency resolution and isolated Python `<TOOL_CATEGORY>-<TOOL_NAME>` venv containers | [registry-schema.md](docs/tool-library/registry-schema.md) · [tool-requirements-table.md](docs/tool-library/tool-requirements-table.md) |
| **Stage 0 Arch & Distro Preflight** | Separates host arch, process arch, package arch, and OCI image platform (`amd64`, `arm64`, `386`, `armhf`, `armel`); inspects `apt`, `dnf`, `microdnf`, `pacman`, `apk`, `emerge`, `xbps`, `nix` | [architecture-detection.md](docs/architecture/architecture-detection.md) · [linux-platform-support.md](docs/architecture/linux-platform-support.md) |
| **OCI Lifecycle & Rollback** | Digest-pinned Buildah builds, 11-state lifecycle in SQLite v20, edition/license gating (e.g., OVITO Basic/Pro), and `:pre-update` digest rollback | [installation-engine.md](docs/tool-library/installation-engine.md) |
| **Scoped Hardware & CUDA Compute** | Discovers NVIDIA/AMD/Intel GPUs, WSL2 `/dev/dxg`, Vulkan/OpenCL, USB, serial, JTAG/FPGA/SDR, and V4L2 devices; separated CDI vs numeric `/dev/*` validation | [hardware-passthrough-qualification.md](reports/p1/hardware-passthrough-qualification.md) |
| **Persistent Scheduler & Traces** | SQLite job queue (`cuprum_jobs.sqlite`) with DAG cycle detection, CPU/RAM/GPU reservation, SHA-256 artifact manifests, and secret redaction | [scheduler-qualification.md](reports/p1/scheduler-qualification.md) |
| **Optional User-Owned Cloud** | Multi-account Google OAuth2 PKCE (`drive.file`) and Google Cloud ADC (`--mode adc`) with local OS keyrings, `CUPRUM` Drive folder sync, and Colab CLI (`/content/CUPRUM`) | [google-drive-integration.md](docs/architecture/google-drive-integration.md) · [google-oauth-setup.md](docs/google-oauth-setup.md) |

---

## CLI Command Surface

Run `cuprum --help` for authoritative options and subcommand flags.

### Diagnostics, Packaging & Lifecycle

| Command | Description |
|---|---|
| `cuprum --activate [--no-graphics] [--json]` | Initialize workspace, acquire lock, start `cuprumd`, and verify IPC + Podman (Kitty Graphics icon with automatic ANSI/ASCII fallback) |
| `cuprum status` / `cuprum health` / `cuprum doctor` | Live daemon, subsystem, rootless runtime, schema v20, and host diagnostics |
| `cuprum architecture` / `cuprum platform` / `cuprum env` | Multi-layer arch preflight, OS/libc/kernel capability JSON, and support tier |
| `cuprum release verify --manifest ... --artifact ... --arch ...` | Verify Cosign signature, SHA-256 digest, OIDC identity, target architecture, and provenance |
| `cuprum diagnostics [--out <zip>]` / `cuprum shutdown` | Export secret-redacted diagnostic bundle; stop `cuprumd` cleanly |

### Tools, Projects, Scheduler & Cloud

| Command | Description |
|---|---|
| `cuprum library <list\|search\|categories\|inspect>` | Browse all 137 tools across 11 engineering domains |
| `cuprum tool <install\|inspect\|status\|uninstall\|rollback>` | Manage demand-driven per-tool OCI installs, editions, and `:pre-update` rollbacks |
| `cuprum update <check\|list\|inspect\|all\|history>` | Upstream version discovery and user-authorized updates |
| `cuprum resolve <tool_id...>` / `cuprum containers <list\|build>` | Resolve dependency DAGs and inspect/Buildah-build container images |
| `cuprum projects <create\|list\|get\|add-tool>` | Manage engineering projects persisted in local SQLite |
| `cuprum jobs <submit\|list\|inspect\|logs\|queue\|cancel\|retry>` | Submit and monitor prioritized local Podman workloads |
| `cuprum backup <create\|list>` / `cuprum restore <archive>` | Create and verify SHA-256 workspace backups cleanly |
| `cuprum auth <configure\|login\|status\|accounts\|switch\|logout\|revoke>` | Multi-account Google OAuth2 / ADC credential management (`--mode oauth2\|adc`) |
| `cuprum drive <ensure\|status\|connect\|initialize\|sync\|list\|picker>` | Create/connect `CUPRUM` in Google Drive and synchronize manifests/results |
| `cuprum colab <detect\|auth\|new\|ensure-workspace\|sessions\|exec\|stop>` | Manage Google Colab CLI sessions (`cuprum colab new` initializes `/content/CUPRUM`) |

---

## Security & Release Engineering

- **Hardened Upstream Discovery:** Strict `ParsedHttpsUrl` enforcement, exact `api.github.com:443` credential scoping (`UpstreamCredentialProvider`, zero ambient token leakage), and `DnsResolver` socket pinning against SSRF and DNS rebinding (`version-discovery-engine`).
- **Execution Isolation:** Removed environment network bypasses (`CUPRUM_ALLOW_NETWORK`), separated `--privileged` behind explicit `PrivilegedExecutionApproval` + `global_deny_privileged`, and separated CDI (`nvidia.com/gpu=<id>`) from strict numeric `/dev/*` validation (`container-manager`).
- **Supply Chain & CI Hygiene:** Pinned Rust `1.100.1` (`--locked`), commit-SHA-pinned third-party GitHub Actions, least-privilege workflow permissions, CycloneDX 1.5 + SPDX 2.3 SBOMs, `cargo audit`, `pip-audit`, `CodeQL` (`python` + `actions`), `Dependabot` (including grouped `codeql-action`), and GPG `Signed-By` APT staging validation ([apt-readiness-qualification-report.md](reports/release/apt-readiness-qualification-report.md)).

See [release-engineering.md](docs/release/release-engineering.md), [threat-model.md](docs/security/threat-model.md), and [security-architecture.md](docs/security/security-architecture.md).

---

## Verification & Qualification Evidence

Cuprum enforces strict reporting discipline: **a catalog entry or container build is never claimed as live runtime verification.**

### Platform Support

| Tier | Environments | Verification Scope |
|---|---|---|
| **Tier 1 — Tested** | Debian 13 `trixie` `amd64` (native & Windows 11 WSL2) | Full Rust build, daemon/IPC lifecycle, rootless Podman/Buildah, CUDA PTX smoke, `.deb`/APT lifecycle, and 7/7 domain workloads |
| **Tier 2 — Capability-Checked** | Ubuntu 24.04 (`amd64` APT container verified), Fedora 41, Rocky Linux 9, Arch Linux, Alpine 3.21, Gentoo | Host capability probes, package-manager adapters, and container CI matrix checks |
| **Host Only** | Windows 11 (WSL2 host), macOS (remote Linux VM host) | Not native `cuprum` / `cuprumd` runtime targets |
| **Tier 3 — Blocked** | Android, ChromeOS, or hosts lacking user namespaces / seccomp / OverlayFS | Rejected fail-closed during kernel preflight |

### Qualification Metrics & Known Boundaries

- **Registry & Schemas ([tool-verification-matrix.md](reports/p1/tool-verification-matrix.md)):** `137` canonical tools across `11` categories (`134` `verified`, `1` `partially_verified`, `2` `requires_validation`; verification levels `0`–`5`: `10` Level-5, `104` Level-4, `20` Level-3, `0` Level-2, `3` Level-1 blocked). Authoritative JSON schema [tool-pod-spec.schema.json](registry/schema/tool-pod-spec.schema.json) reconciles [tool-pods.json](registry/catalog/tool-pods.json), [pod-manifests.json](registry/catalog/pod-manifests.json), and `environments/` via [schema-update-automation.yml](.github/workflows/schema-update-automation.yml).
- **Domain Workloads ([p1-complete-qualification-report.md](reports/p1/p1-complete-qualification-report.md)):** `7/7` reproducible workloads in `workloads/examples/` (`eda_pcb_rc`, `rtl_verification`, `embedded_firmware`, `tcad_fem`, `rf_dsp_fft`, `aiml_inference`, `robotics_cv`) passed across `20/20` scheduled Podman runs.
- **CI Gates ([ci.yml](.github/workflows/ci.yml)):** `Rust Fmt, Clippy & Security Audit`, `Debian 13 Authoritative Execution & Podman Checks`, `APT Packaging, Repo Signing & Workflow Security Gate`, `Multi-Arch Platform Gate` (`amd64` + `arm64`), `Multi-Distro Matrix`, `Extended Package Manager Probes` (`emerge`, `xbps`), `P1.1 RTL Workload`, `Rootless Podman Rollback`, `Windows WSL2 Bootstrapper`, and `CodeQL`.
- **Honest Blockers:**
  - `openvaf`, `saleae_logic`, and `apache_tvm` remain non-`verified` (LLVM 19 build incompatibility or proprietary license/hardware requirements).
  - Native `arm64` `.deb` APT runtime execution and full VM PID-1 `systemd --user` session activation remain `NOT TESTED` / `BLOCKED` inside `amd64` unprivileged containers.
  - Physical USB/serial/JTAG/V4L2 passthrough requires host hardware attached; live Google Drive/Colab tests require user-owned credentials locally.

---

## Repository Structure

```text
adapters/       Python external-service adapters ONLY (Google OAuth/Drive v3/Picker, Google Colab CLI)
audit/          Security and platform readiness audits
conductor/      Spec-driven Conductor tracks (spec.md, plan.md, tracks.md)
core/rust/      Authoritative 21-crate Rust workspace (cuprum CLI, cuprumd daemon, core engines)
dependencies/   Cross-tool APT/system dependency manifests & locked Python test deps
distribution/   Linux/WSL2 installers, .deb builder (build-deb.sh), APT repo verifier, release helpers
docs/           Architecture, CLI, installation, release, security, and tool-library docs
environments/   Category-level and per-tool rootless Containerfiles
installer/      Windows PowerShell WSL2 installer and Linux provisioning helpers
interfaces/     Python API contracts (cuprum_api) and unit/OAuth test suites
launcher/       Platform launcher helpers
packaging/      Debian .deb control template, copyright, maintainer scripts, and user systemd unit
registry/       Canonical 137-tool catalog, JSON schemas, validators, and compatibility reports
reports/        P0, P1, qualification, release, and security evidence reports
scripts/        Verification and catalog tooling scripts
tests/          Integration, compatibility, packaging, and adversarial security test suites
workloads/      7 engineering domain workload fixtures and qualification runners
```

---

## For Developers & AI Agents

1. **Respect Architecture Boundaries:** Keep host discovery, SQLite ownership, Podman/Buildah control, scheduling, and security policy strictly inside `core/rust/` ([component-boundaries.md](docs/architecture/component-boundaries.md)). Do not add native Windows/macOS compilation targets to Rust crates.
2. **Follow Spec-Driven Tracks (`conductor/`):** Record specs and implementation plans in [`conductor/tracks.md`](conductor/tracks.md) (`spec.md` + `plan.md`) before changing code.
3. **Never Commit Real Credentials:** Never commit emails, OAuth tokens, API keys, folder IDs, or private signing keys (`CUPRUM_SIGNING_*`). Use synthetic `@example.com` vectors in tests.
4. **Verify Everything Locally Before Pushing:**
   ```bash
   cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check
   cargo clippy --manifest-path core/rust/Cargo.toml --workspace --all-targets --all-features --locked -- -D warnings
   cargo test --locked --manifest-path core/rust/Cargo.toml --workspace --all-features
   python3 registry/validation/validate_registry.py
   pytest -ra tests interfaces/python/tests
   ```
   On WSL2/Linux hosts with separate build drives, keep Rust/Python caches off constrained system drives (e.g., export `CARGO_TARGET_DIR`, `CARGO_HOME`, `RUSTUP_HOME` appropriately).

---

## Roadmap Status

- **Implemented on `main`:** Mutation Mode (`M0`–`M7`, SQLite schema `v20`), automatic NVIDIA CUDA GPU discovery and rootless Podman PTX execution (`cuda_compute`), P0/P1 release & security hardening, and Debian/Ubuntu `.deb` + `Signed-By` APT tooling.
- **Planned Proposals (Not Live on `main`):** Multi-node OpenPBS cluster execution (`hpc-contracts` / `hpc-control-plane` remain contract/control-plane foundations; remote cluster scheduling and MCP write operations are unimplemented) and optional SurrealDB cloud state sync ([surrealdb-local-cloud-architecture.md](docs/architecture/surrealdb-local-cloud-architecture.md)).

---

## Contributing, Support & License

- **Contributing:** See [contributor-workflow.md](docs/development/contributor-workflow.md). Distinguish mocked unit tests, container tests, native-host checks, and hardware tests in every PR.
- **Bug Reports:** Include your commit SHA / `cuprum --version`, Linux distro + kernel + architecture (native vs WSL2), redacted `cuprum doctor` / `cuprum diagnostics` output, and reproduction steps.
- **Contact:** [@callmetechnophile on Instagram](https://www.instagram.com/callmetechnophile)
- **License:** [MIT License](LICENSE). Third-party tools, container base images, and cloud services retain their respective licenses.

---

<div align="center">

**Cuprum — engineering environments you can inspect, reproduce, and control.**

</div>
