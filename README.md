# CUPRUM
### Local-First Engineering Workstation and Compute Control Plane

[![Rust](https://img.shields.io/badge/core-Rust-orange)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20WSL2-blue)](#platform-and-runtime)
[![Containers](https://img.shields.io/badge/runtime-rootless%20OCI-2496ED)](https://podman.io/)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)

CUPRUM is a Rust-based engineering environment manager designed to make complex electronics, semiconductor, embedded, robotics, and AI toolchains reproducible without contaminating the host operating system.

It combines a local control plane, a structured engineering-tool registry, dependency resolution, rootless OCI workload isolation, persistent job management, and evidence-oriented diagnostics. The platform is designed for engineers who need multiple specialist toolchains with explicit resource and security boundaries.

**Repository:** [github.com/callmetechnophile/cuprum](https://github.com/callmetechnophile/cuprum)

---

## Engineering problem

Engineering applications frequently require incompatible system libraries, compiler versions, Python environments, SDKs, and hardware access. Installing every tool directly on the host creates dependency conflicts, weakens reproducibility, and makes cleanup difficult.

CUPRUM addresses this through isolated per-tool environments and a single local control plane for discovery, setup, execution, and result handling.

## System architecture

```mermaid
flowchart TD
    U[Engineer / Agent] --> CLI[cuprum CLI - Rust]
    CLI <--> IPC[Versioned local IPC]
    IPC <--> D[cuprumd user daemon]
    D --> CORE[Control plane]
    CORE --> REG[Tool registry and resolver]
    CORE --> POL[Execution and security policy]
    CORE --> SCH[Scheduler and result manager]
    CORE --> DB[(Local SQLite)]
    REG --> OCI[Rootless Podman / Buildah]
    POL --> OCI
    SCH --> OCI
    OCI --> W[Isolated engineering workloads]
    CORE -. optional user-authorized adapters .-> EXT[Drive / Colab]
```

### Core engineering components

| Component | Engineering responsibility |
|---|---|
| Rust CLI and user daemon | Local lifecycle, command interface, IPC, and orchestration |
| Tool registry and resolver | Structured tool metadata and dependency-DAG resolution |
| Environment engine | Host, architecture, distribution, kernel, and hardware preflight |
| Container manager | Rootless Podman/Buildah image and workload lifecycle |
| Execution policy and security manager | Least-privilege execution, explicit device/network grants, and secret handling |
| Scheduler and result manager | Persistent jobs, resource accounting, logs, and artifact manifests |
| SQLite storage | Local project, environment, and workload state |
| External adapters | Optional user-authorized Google Drive and Colab integration |

## Implemented engineering scope

The repository documents a 21-crate Rust workspace and a catalogue of 137 engineering tools across 11 domains. The domains include EDA/PCB, RTL/FPGA/ASIC, embedded systems, TCAD/FEM, RF/DSP, robotics/computer vision, and AI/ML.

Key capabilities represented in the project include:

- **Environment qualification:** host and process architecture checks, distribution detection, kernel capability checks, and hardware discovery.
- **Reproducible tool environments:** schema-driven tool definitions, dependency resolution, isolated environments, and OCI lifecycle management.
- **Controlled execution:** rootless containers, least-privilege defaults, explicit hardware/network access, and workload scheduling.
- **Operational observability:** daemon diagnostics, job state, redacted logs, resource accounting, and artifact manifests.
- **Lifecycle management:** update discovery, rollback support, workspace backup, and restore operations.
- **Optional cloud handoff:** user-owned Google Drive and Colab integrations through bounded adapters.

### 21-Crate Rust Workspace

Workspace members in `core/rust/Cargo.toml`:

- **Core & CLI:** `cuprum-core`, `cuprum-cli`, `ipc-server`, `registration-server`
- **Registry & environment:** `registry-engine`, `resolver-engine`, `version-discovery-engine`, `tool-library`, `environment-engine`, `container-manager`
- **Policy, security & execution:** `execution-policy`, `security-manager`, `workload-analyzer`, `scheduler-engine`, `result-manager`
- **Storage, telemetry & transfer:** `storage-manager`, `telemetry-engine`, `transfer-manager`, `colab-manager`
- **HPC control plane:** `hpc-contracts`, `hpc-control-plane`

## Platform and runtime

- **Primary target:** Debian 13 `amd64`.
- **Additional execution context:** Linux distributions and Windows 11 WSL2, subject to the documented support tier.
- **Control plane:** Rust.
- **Workload runtime:** rootless Podman and Buildah.
- **State:** local SQLite.
- **External integrations:** Python adapters for selected Google APIs; these do not own core host or execution policy.

## Qualification evidence and boundaries

The repository's qualification reports describe seven example engineering workloads and 20 scheduled Podman runs. Consult the linked reports for the exact test scope and environment.

CUPRUM distinguishes tool metadata, validated artifacts, isolated builds, and executed workloads. A catalogue entry or successful image build is not treated as proof that the engineering application itself works.

Known limitations are documented in the repository. Physical device access requires corresponding host hardware and explicit grants. Live cloud integration requires user-owned credentials. Native ARM64 release execution and some full systemd-user-session scenarios are not claimed as qualified by the current README evidence.

## Selected repository areas

- `core/rust/` — Rust workspace and control plane
- `registry/` — tool catalogue, schemas, and validation
- `environments/` — OCI environment definitions
- `workloads/` — engineering workload fixtures
- `reports/` — qualification, security, and release evidence
- `docs/` — architecture, installation, security, and CLI documentation
- `tests/` — integration and adversarial test suites

## Build and test

See the [installation and developer documentation](docs/) for the authoritative prerequisites and commands. The source workflow uses the pinned Rust toolchain and locked Cargo dependencies.

## Project role

CUPRUM is the **execution and environment foundation** of the engineering ecosystem. Domain applications and research agents may request workloads through it, but they do not bypass its isolation, resource, or security controls.

**Engineering focus:** systems programming · Rust · Linux · OCI containers · dependency resolution · workload scheduling · security engineering · reproducible engineering environments
