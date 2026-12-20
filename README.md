<div align="center">

<img src="icon.png" alt="Cuprum platform icon" width="104">

# CUPRUM

### One engineering workstation. A reproducible toolchain.

**A local-first, Linux-native control plane for engineering tools, isolated environments, and compute workflows.**

[![CI](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Core: Rust](https://img.shields.io/badge/core-Rust-orange.svg)](#architecture)
[![Runtime: Rootless OCI](https://img.shields.io/badge/runtime-rootless%20OCI-blue.svg)](#execution-model)

[Architecture](docs/architecture/overview.md) · [HPC architecture proposal](docs/architecture/hpc-control-plane.md) · [Verification policy](docs/tool-library/verification-policy.md) · [Contributing](#contributing)

</div>

---

## What is Cuprum?

Engineering toolchains are difficult to reproduce. EDA, FPGA, embedded, RF, simulation, scientific-computing, and AI workloads depend on incompatible libraries, compilers, operating-system assumptions, hardware capabilities, and vendor tooling. Installing everything globally creates fragile workstations that are difficult to inspect, maintain, and reproduce.

**Cuprum is a Rust-based control plane for managing that complexity on Linux.**

It brings together an engineering-tool catalog, environment provisioning, platform and architecture discovery, workload analysis, local execution, project state, and explicit execution policy. The local workstation remains under the user's authority. Optional external integrations are user-authorized.

Cuprum is designed to grow from a local engineering workstation platform into an optional HPC-aware workload interface. The proposed HPC control plane is documented separately and is **not represented as implemented functionality**.

## Core capabilities

| Area | Current capability |
|---|---|
| Engineering tool catalog | Canonical registry spanning 11 engineering domains and 137 unique tool records. |
| Environment isolation | Per-tool OCI environments using rootless container workflows where supported. |
| Linux platform discovery | Detects distribution, package manager, kernel capabilities, and execution architecture. |
| Architecture-aware compatibility | Separates host architecture, Linux execution architecture, image architecture, and tool-asset compatibility. |
| Workload analysis | Evaluates CPU, memory, storage, GPU, and runtime requirements from available tool/workload metadata. |
| Local control plane | Rust CLI and daemon coordinate registry, projects, provisioning, policy, and local execution. |
| Persistent local state | SQLite-backed state and versioned manifests. |
| Execution policy | Evaluates eligible execution paths and requires explicit confirmation before workload routing. |
| Optional integrations | User-authorized Google Drive and Colab adapter foundations. |
| Verification evidence | Distinguishes metadata declarations, upstream asset checks, image builds, and runtime smoke tests. |

Cuprum manages engineering environments and workload execution. It does not replace engineering applications, vendor licensing systems, specialist GUI workflows, or the engineering validation performed by the user.

## Intended users

- **Electronics and PCB engineers** working with KiCad, ngspice, FreeCAD, and related toolchains.
- **FPGA and digital-design engineers** using Yosys, Verilator, GHDL, OpenROAD, and verification utilities.
- **Embedded and firmware engineers** using GCC, LLVM, OpenOCD, ESP-IDF, Zephyr, Renode, and cross-compilers.
- **Semiconductor and scientific-computing researchers** working with simulation and numerical software.
- **RF, DSP, and AI/ML practitioners** who need repeatable environments and explicit resource decisions.

## System architecture

### Local workstation control plane

```mermaid
flowchart TD
    User[Engineer] --> CLI[Cuprum Rust CLI]
    CLI --> IPC[Versioned local IPC]
    IPC --> Daemon[Cuprum Rust daemon]
    Daemon --> Core[Core services]
    Core --> Registry[Tool registry and resolver]
    Core --> Policy[Execution policy]
    Core --> Analyzer[Workload analyzer]
    Core --> Projects[Project and state management]
    Projects --> DB[(Local SQLite)]
    Policy --> Runtime[Rootless Podman workflow]
    Runtime --> OCI[Per-tool OCI environments]
    Core -. optional, user-authorized .-> Adapters[External service adapters]
```

**Rust owns the local control plane.** The CLI and daemon coordinate registry state, dependency resolution, provisioning, containers, projects, and workload policy. Python is a narrow adapter boundary for supported external services, not a second local state manager.

### Execution model

- Cuprum is built and executed on Linux (`target_os = "linux"`). Native Windows and macOS builds are not supported.
- Debian 13 on `amd64` is the current Tier 1 reference environment.
- Other Linux distributions are capability-checked. Distribution detection alone does not establish compatibility.
- Windows systems may host Linux through WSL2. PowerShell scripts act as bootstrap/launcher tooling; they do not provide a native Windows execution plane.
- macOS systems may connect to or host a Linux environment through a VM or remote Linux host.
- Engineering tools execute in rootless OCI containers where runtime, kernel, architecture, and hardware requirements are supported.
- Workload routing identifies eligible targets; execution requires the applicable user confirmation and policy checks.

### Local IPC

The CLI-to-daemon contract is versioned NDJSON over Linux Unix Domain Sockets. The current socket path is:

```text
/run/cuprum/cuprum.sock
```

See [IPC protocol](docs/architecture/ipc-protocol.md). This local IPC interface is not a remote cluster protocol.

## Verification and compatibility

Cuprum distinguishes registry metadata from executable evidence. A tool appearing in the catalog does not prove that it installs, builds, launches, or works with a particular hardware configuration.

| Evidence level | Meaning |
|---|---|
| `metadata_declared` | Registry metadata exists. Runtime support is not established. |
| `upstream_asset_verified` | An upstream package, binary, or image asset was checked. |
| `container_build_verified` | The relevant container image built successfully. |
| `runtime_smoke_passed` | A representative command ran successfully inside the built image. |

The checked-in remediation report records 4 representative runtime smoke passes, 98 upstream-asset verifications, and 35 metadata-only records. These are evidence counts, not a claim that all 137 catalog entries have been built or executed. Heavy source-build tools, proprietary tools, GUI applications, accelerators, and physical hardware workflows need their own qualification.

Relevant evidence:
- [Verification policy](docs/tool-library/verification-policy.md)
- [Source verification policy](docs/tool-library/source-verification.md)
- [Generated compatibility report](registry/reports/compatibility-report.json)
- [P1 install lifecycle and RTL workload qualification](docs/qualification/p1-install-lifecycle-rtl-workload.md)

### Reference RTL workload

The repository includes a reference RTL workload in [`workloads/examples/rtl_verification/`](workloads/examples/rtl_verification/). The CI qualification path exercises project creation, workload analysis, explicit routing confirmation, scheduled Podman jobs, and execution-provenance APIs. The fixture includes Icarus Verilog simulation and a negative control, Verilator lint, Yosys synthesis elaboration, and a SymbiYosys/Z3 formal proof.

This is a bounded qualification workload. It is not proof of a complete FPGA implementation flow, timing closure, board bring-up, or hardware validation.

## Get started

Cuprum is under active development. Do not treat the repository as a production-certified release or assume that a published installer is available for every platform.

### Prerequisites

- Supported Linux environment with required kernel and user-namespace capabilities.
- Rust stable toolchain.
- Git and native build dependencies required by the Rust workspace.
- Rootless Podman, Buildah, and Skopeo for container workflows.

### Clone, build, and test

```bash
git clone https://github.com/callmetechnophile/cuprum.git
cd cuprum

cargo --version
rustc --version

cargo build --locked --manifest-path core/rust/Cargo.toml --workspace
cargo test --locked --manifest-path core/rust/Cargo.toml --workspace
```

Before running provisioning scripts, read:
- [One-command installer guide](docs/installation/one-command-installer.md)
- [Linux platform support](docs/architecture/linux-platform-support.md)

Inspect script help and review privileged operations before execution.

## CLI reference

The following are the primary lifecycle and diagnostic commands currently documented by the project. Use `cuprum --help` and command-specific help to confirm options available in the installed build.

| Command | Purpose |
|---|---|
| `cuprum --activate` | Initialize, validate, and activate the local Cuprum platform. |
| `cuprum --activate --no-graphics` | Activate without terminal graphics. |
| `cuprum --activate --json` | Emit activation status in JSON form. |
| `cuprum status` | Report daemon, workspace, runtime, and update status. |
| `cuprum doctor` | Run workstation, runtime, Python environment, and host diagnostics. |
| `cuprum --version` / `cuprum -V` | Display the installed version and update policy. |
| `cuprum version` | Display version information. |
| `cuprum shutdown` | Perform controlled daemon shutdown and local IPC cleanup. |
| `cuprum shutdown --no-backup` | Shut down without requesting the normal backup step. |

### Activation behavior

Run `cuprum --activate` inside the supported Linux environment. On Windows + WSL2, use the PowerShell launcher documented in the repository.

Activation is intended to validate the host/workspace, coordinate an activation lock, verify or start the daemon, check IPC health, and verify container-runtime readiness. Terminal branding uses `icon.png` with Kitty Graphics Protocol when supported and a text fallback otherwise.

## Platform support

Cuprum is Linux-native. Compatibility is assessed at multiple layers: host, Linux guest, CPU architecture, OCI image, tool asset, kernel capability, and hardware integration.

| Environment | Classification |
|---|---|
| Debian 13 `amd64`, native or WSL2 | Tier 1 reference platform |
| Ubuntu, Fedora, Rocky/RHEL, Arch, Alpine | Tier 2 capability-checked Linux environments |
| Windows 11 | Host only; runs Linux through WSL2. Not a native Cuprum build target. |
| macOS | Host only; connect to or host a Linux environment. Not a native Cuprum build target. |
| Android, ChromeOS, or restricted/incomplete user namespaces | Unsupported or blocked; fail closed. |

An ARM64 host does not imply that every cataloged tool has an ARM64 image or upstream binary. Likewise, a successful container-userspace test does not prove native-kernel compatibility.

See [Linux platform support](docs/architecture/linux-platform-support.md).

## Security and user control

- Local operation does not require a central Cuprum account or identity server.
- Local state and execution remain under the user's workstation authority.
- Rootless containers reduce privilege; they do not remove the need to review mounts, networking, hardware passthrough, and tool behavior.
- External integrations are optional and require user authorization.
- Synchronization is scoped to user-selected data; conflict handling is designed to preserve both versions.
- Proprietary tools are not automatically redistributed. Users remain responsible for third-party licenses and terms.
- Credentials, tokens, private keys, and user data must not be committed to the repository.

Read the [security model](docs/google-drive-security.md), [Drive permissions](docs/google-drive-permissions.md), and [source verification policy](docs/tool-library/source-verification.md).

## HPC control plane — proposed roadmap

Cuprum has a separate architecture proposal for an optional HPC control plane. This is a **planned extension**, not a claim that cluster management, remote agents, scheduler integration, or MCP support is currently implemented.

### Selected initial target

| Decision | Initial direction |
|---|---|
| Scheduler | **OpenPBS** is the scheduler of record. |
| Container runtime | **Rootless Podman**, executed as the submitting user inside a PBS allocation. |
| Deployment | A new, small, single-cluster deployment on already-prepared Linux hosts. |
| Control topology | Central Cuprum controller with distributed node agents. |
| AI interface | Constrained MCP server; read-only operations first, authorized mutations later. |

OpenPBS remains authoritative for queueing, placement, and resource allocation. Cuprum will not implement a competing batch scheduler. Podman must not execute HPC workloads outside scheduler allocations, and the design explicitly rejects silent fallback to rootful Podman.

### Proposed HPC topology

```text
Engineer workstation
  Cuprum CLI / local daemon
       | authenticated controller API
       v
HPC control host
  Cuprum controller + durable local state
  OpenPBS server + scheduler + accounting
       |
       +--------------------------+
       |                          |
Login / submit host          Execution nodes
                             OpenPBS MOM
                             Rootless Podman
                             CPU / optional qualified GPU
       |                          |
       +---- administrator-provided shared storage ----+
```

The first deployment assumes prepared Linux hosts, working networking, stable hostnames/DNS, synchronized time, and administrator-approved access. Cuprum v1 is not intended to provision bare metal, firmware, BMCs, switches, IPAM, rack power, or a distributed filesystem.

### Nine implementation milestones

The architecture proposal is organized as nine dependent implementation requests. Each stage has its own acceptance criteria; later stages depend on earlier work being reviewed and merged.

| Milestone | Planned deliverable |
|---|---|
| H0 | Architecture contracts, domain types, protocol schemas, manifest, threat model |
| H1 | Linux host inventory and read-only preflight |
| H2 | Pinned OpenPBS single-host adapter and lab qualification |
| H3 | Multi-node OpenPBS cluster qualification |
| H4 | Rootless Podman execution inside PBS allocations |
| H5 | Cuprum controller, node agents, mTLS enrollment, heartbeat, telemetry |
| H6 | Resource accounting, scheduler allocation reconciliation, provenance |
| H7 | MCP read-only tools and policy-authorized mutations |
| H8 | New-cluster bootstrap, deployment profiles, plan/apply/rollback lifecycle |

**Current status:** PR #11 contains the architecture proposal. PRs #12–#20 are draft milestone request PRs. They define intended scope and acceptance criteria; they do not mean the corresponding runtime capabilities are complete or production-ready.

- [HPC architecture specification](docs/architecture/hpc-control-plane.md)
- [Architecture proposal PR #11](https://github.com/callmetechnophile/cuprum/pull/11)
- [H0–H8 implementation PRs](https://github.com/callmetechnophile/cuprum/pulls?q=is%3Apr+is%3Aopen+HPC)

### HPC safety and scope boundaries

- Scheduler allocations are authoritative; Cuprum must not independently allocate cluster resources.
- Requested, allocated, observed, available, and unknown resource values remain distinct.
- Agents use authenticated, revocable identities. Local Unix-socket IPC is not repurposed as a remote protocol.
- MCP tools never receive unrestricted root or shell access.
- State-changing AI operations require policy checks, authorization, approval, idempotency, and audit.
- Rootless Podman must pass user-namespace, subordinate-ID, cgroup, storage, and site-policy checks. Failure is a hard preflight failure.
- GPU, MPI, RDMA, and high-performance networking remain unsupported until qualified on the actual target hardware and site configuration.
- OpenPBS HA, multi-cluster federation, custom scheduling, distributed filesystem deployment, and bare-metal provisioning are outside the initial scope.

## Current limitations and qualification gaps

The project reports incomplete work explicitly. Areas requiring additional evidence include:

- Broad per-tool image builds and runtime smoke coverage across the full catalog.
- Native-kernel and physical-hardware validation across supported distributions and ARM64 configurations.
- Hardware passthrough and specialist GUI workflows.
- Live user-authorized Google Drive and Colab end-to-end validation.
- Clean-install, upgrade, rollback, and uninstall coverage across supported hosts.
- Independent security review and production release qualification.
- All HPC milestones, including OpenPBS deployment and remote control-plane functionality.

A green CI run is evidence only for the jobs it actually executes. It is not blanket certification of every tool, platform, architecture, or hardware configuration.

## Repository structure

```text
adapters/       External-service adapters
core/rust/      Rust CLI, daemon, and core crates
distribution/   Linux and Windows/WSL2 distribution tooling
docs/           Architecture, installation, security, and tool-library docs
environments/   Category and per-tool Containerfiles
installer/      Host provisioning and WSL configuration
registry/       Canonical catalog, schemas, validation, and reports
tests/          Integration, compatibility, and security tests
workloads/      Workload profiles and execution metadata
```

Start with:
- [Architecture overview](docs/architecture/overview.md)
- [Component boundaries](docs/architecture/component-boundaries.md)
- [Deployment model](docs/architecture/deployment-model.md)
- [IPC protocol](docs/architecture/ipc-protocol.md)

## Contributing

Contributions should improve reproducibility, measurable verification, and user control.

1. Read the architecture and component-boundary documents.
2. Keep changes focused and preserve Rust ownership of local state and execution.
3. Add positive, negative, timeout, and authorization tests where applicable.
4. Record the exact environment and command used for operational validation.
5. Distinguish mocked tests, container-userspace tests, native-host tests, and hardware tests.
6. Update documentation and generated reports when interfaces or evidence change.
7. For HPC work, follow the H0–H8 dependency order and do not bypass OpenPBS authority or the rootless execution contract.

Example branch and review workflow:

```bash
git switch -c feature/<short-description>
git diff --check
git status --short
git diff
```

Do not commit credentials, tokens, private keys, or user data. Do not weaken security controls to make a test pass.

## Support and issue reporting

For repository issues, include:
- Cuprum version and Git commit.
- Linux distribution, kernel, architecture, and execution environment (native or WSL2).
- Exact command and sanitized output.
- Relevant logs and diagnostic results.
- Whether the behavior is reproduced on a clean environment.

For project contact, use [@callmetechnophile on Instagram](https://www.instagram.com/callmetechnophile).

## License

Cuprum is licensed under the [MIT License](LICENSE). Third-party tools, SDKs, base images, and cloud services retain their own licenses and terms.

---

<div align="center">

**Cuprum — engineering environments you can inspect, reproduce, and control.**

</div>
