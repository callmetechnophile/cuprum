# CUPRUM

<div align="center">

<img src="icon.png" alt="Cuprum platform icon" width="96">

### One engineering workstation. A reproducible toolchain.

**A local-first, Linux-native control plane for engineering software, isolated tool environments, and compute workflows.**

[![CI](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/callmetechnophile/cuprum/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Core: Rust](https://img.shields.io/badge/core-Rust-orange.svg)](#architecture)
[![Runtime: Rootless OCI](https://img.shields.io/badge/runtime-rootless%20OCI-blue.svg)](#execution-model)

[Explore the architecture](docs/architecture/overview.md) · [Review verification policy](docs/tool-library/verification-policy.md) · [Contribute](#contributing)

</div>

---

## The problem

Engineering workstations are difficult to reproduce. EDA, FPGA, embedded, RF, simulation, and AI tools bring incompatible dependencies, compiler versions, operating-system assumptions, and hardware requirements. Global installations turn a workstation into a fragile collection of one-off fixes.

**Cuprum is building a consistent control plane for that complexity.**

It gives engineers one place to discover tools, resolve dependencies, provision isolated environments, inspect local capabilities, and make explicit decisions about where workloads run—without moving workstation authority into a Cuprum-operated cloud service.

## What Cuprum does

| Capability | What it means in practice |
|---|---|
| Engineering tool catalog | A canonical registry spanning 11 engineering domains and 137 unique tool records. |
| Reproducible environments | Per-tool OCI images keep toolchains and dependencies isolated from host userspace. |
| Linux distribution awareness | Detects Linux distribution, package manager, kernel capabilities, and execution architecture instead of assuming every Linux host is Debian. |
| Architecture-aware provisioning | Separates host architecture, Linux execution architecture, and tool/image compatibility. |
| Workload analysis | Evaluates CPU, memory, storage, GPU, and workload profile requirements before execution. |
| Local project and state management | Rust-owned control plane with SQLite-backed state and versioned manifests. |
| Optional cloud adapters | User-authorized Google Drive and Colab integrations; local workflows do not require them. |

Cuprum manages engineering environments. It does not replace EDA applications, vendor licensing systems, specialist GUI workflows, or the engineering judgment required to validate results.

## Who it is for

- **Electronics and PCB engineers** managing KiCad, ngspice, FreeCAD, and related toolchains.
- **FPGA and digital-design engineers** working with Yosys, Verilator, GHDL, OpenROAD, and verification utilities.
- **Embedded and firmware engineers** using GCC, LLVM, OpenOCD, ESP-IDF, Zephyr, Renode, and cross-compilers.
- **Semiconductor and scientific-computing researchers** working with TCAD, numerical simulation, and materials-science software.
- **RF, DSP, and AI/ML practitioners** who need repeatable environments without polluting the host operating system.

## How it works

```mermaid
flowchart TD
    Engineer[Engineer] --> CLI[Cuprum Rust CLI]
    CLI --> Daemon[Local Rust daemon]
    Daemon --> Core[Registry · Resolver · Policy]
    Core --> State[(Local SQLite state)]
    Core --> Runtime[Rootless Podman]
    Runtime --> Images[Per-tool OCI environments]
    Core --> Analyzer[Workload and hardware analysis]
    Analyzer --> Decision[Explicit execution choice]
    Core -. optional, user-authorized .-> Adapters[Google Drive / Colab adapters]
```

**Rust owns the local control plane.** The CLI and daemon coordinate registry state, dependency resolution, provisioning, containers, projects, and workload policy. Python is a narrow adapter boundary for supported external services—not a second local state manager.

### Execution model

- **Cuprum is built and executed exclusively on Linux systems** (`target_os = "linux"`). Native Windows and macOS builds are not supported.
- Debian 13 on `amd64` is the current Tier 1 reference environment.
- Other Linux distributions are capability-checked and classified separately; a passing container-userspace test is not proof of native-kernel support.
- Non-Linux machines (such as Windows 11 via WSL2, or macOS via Linux VMs/remote Linux) serve strictly as host devices running Linux. On Windows, the PowerShell scripts act only as a WSL2 bootstrap and launcher host.
- Engineering tools execute in rootless OCI containers where their runtime and hardware requirements are supported.
- Workload routing proposes eligible targets; it does not execute until the user confirms.

## Verification, not inflated compatibility claims

Cuprum distinguishes registry metadata from evidence. A tool being listed does not mean it is installed, its image builds, or its runtime works.

The current generated architecture/compatibility evidence uses separate verification levels:

| Evidence level | Meaning |
|---|---|
| `metadata_declared` | Registry metadata exists; runtime support is not established. |
| `upstream_asset_verified` | An upstream package, binary, or image asset was checked. |
| `container_build_verified` | The relevant image was built successfully. |
| `runtime_smoke_passed` | A representative command was executed successfully inside the built image. |

The latest checked-in remediation report records **4 representative runtime smoke passes**, **98 upstream-asset verifications**, and **35 metadata-only records**. These are evidence counts, not a claim that all 137 tools have been built or executed. Heavy source-build tools and hardware-specific workflows still require broader validation.

See [verification policy](docs/tool-library/verification-policy.md), [source verification](docs/tool-library/source-verification.md), and the generated [compatibility report](registry/reports/compatibility-report.json).

### First executable engineering workload

The repository now includes a small RTL reference workload at [`workloads/examples/rtl_verification/`](workloads/examples/rtl_verification/). CI executes it through the Rust daemon's project creation, workload analysis, explicit routing confirmation, scheduled Podman jobs, and execution-provenance APIs. Four registry-backed jobs run Icarus Verilog simulation and negative control, Verilator lint, Yosys synthesis elaboration, and a SymbiYosys/Z3 formal proof in rootless OCI containers. CI uploads logs, a generated netlist, hashes, and a run manifest. This is a qualification fixture—not a claim of full FPGA flow, timing closure, or hardware validation.

The Linux installer lifecycle integration test also injects a corrupted signed-release archive during upgrade, verifies that installed binaries and user data remain unchanged, and exercises recovery using the last trusted bundle.

See the [P1.0/P1.1 qualification plan and evidence boundaries](docs/qualification/p1-install-lifecycle-rtl-workload.md).

## Get started

Cuprum is under active development. Do not treat the repository as a production-certified release or assume a published installer is available.

### Build from source

Prerequisites:
- A supported Linux environment with the required kernel/user-namespace capabilities.
- Rust stable toolchain.
- Git and the native build dependencies listed by the workspace.
- Rootless Podman, Buildah, and Skopeo for container workflows.

```bash
git clone https://github.com/callmetechnophile/cuprum.git
cd cuprum

# Inspect the current CLI and workspace before building.
cargo --version
rustc --version
cargo build --locked --manifest-path core/rust/Cargo.toml --workspace

# Run the deterministic Rust test suite.
cargo test --locked --manifest-path core/rust/Cargo.toml --workspace
```

For installation and platform-specific setup, read [the one-command installer guide](docs/installation/one-command-installer.md) and [Linux platform support](docs/architecture/linux-platform-support.md) before running provisioning scripts. Inspect script help and review privileged operations first.

## Architecture

| Layer | Implementation | Authority |
|---|---|---|
| User interface | `cuprum` Rust CLI | Commands and explicit user confirmation |
| Local service | `cuprumd` Rust daemon | Local IPC and request dispatch |
| Core services | Rust workspace | Projects, provisioning, registry, policy, and state |
| Container runtime | Rootless Podman / Buildah / Skopeo | Image and container lifecycle |
| External adapters | Python | Supported Google service integration only |
| Windows WSL2 bootstrap | PowerShell + WSL2 | Host-side Linux provisioning and launch delegation only |
| Persistence | SQLite + versioned JSON | Local authoritative state and manifests |

The IPC contract is versioned NDJSON over Linux Unix Domain Sockets (`/run/cuprum/cuprum.sock`), described in [the IPC protocol](docs/architecture/ipc-protocol.md).

## Platform support

| Environment | Current classification |
|---|---|
| Debian 13 `amd64`, native / WSL2 | Tier 1 reference platform |
| Ubuntu, Fedora, Rocky/RHEL, Arch, Alpine | Tier 2 capability-checked Linux environments |
| Windows 11 (host only) | Not a native build target; hosts Linux/Debian via WSL2 (`launcher/cuprum.ps1`) |
| macOS (host only) | Not a native build target; connect to or host a Linux environment |
| Android, ChromeOS, restricted/incomplete user namespaces | Unsupported or blocked; fail closed |

Architecture support is evaluated at the host, Linux guest, OCI image, and tool-asset layers. An ARM64 host does not imply that every cataloged tool has an ARM64 build.

## Security and user control

- No central Cuprum account or identity server is required for local operation.
- Local state and execution remain under the user's workstation authority.
- Rootless containers reduce privilege; they do not eliminate the need to review mounts, network access, hardware passthrough, and individual tool behavior.
- Google integrations are optional and authorized by each user.
- Synchronization is scoped to user-selected data; conflict handling is designed to preserve both versions.
- Proprietary tools are not automatically redistributed. Users remain responsible for third-party licenses and terms.

Read the [security model](docs/google-drive-security.md), [Drive permissions](docs/google-drive-permissions.md), and [source verification policy](docs/tool-library/source-verification.md).

## Current boundaries and roadmap

**Working foundations**
- Rust CLI/daemon architecture and versioned IPC.
- Canonical engineering registry and dependency metadata.
- Linux platform and architecture detection.
- Rootless container integration and staged image-installation logic.
- Workload profiles and explicit execution policy.
- Optional Google Drive and Colab adapter foundations.

**Validation still in progress**
- Broad per-tool image builds and runtime smoke coverage across all 137 catalog records.
- Native-kernel and physical-hardware validation across non-Debian distributions and ARM64 configurations.
- Hardware passthrough and specialist GUI workflows.
- Live user-authorized Drive and Colab end-to-end validation.
- Full clean-install, upgrade, rollback, and uninstall lifecycle coverage across supported hosts.
- Independent security review and production release qualification.

Cuprum will report these as incomplete until the corresponding tests and evidence exist. A green CI run is evidence for the jobs it actually executes—not a blanket certification of every platform or tool.

## Repository map

```text
adapters/       External-service adapters
core/rust/      CLI, daemon, and core Rust crates
distribution/   Linux and Windows distribution tooling
docs/           Architecture, installation, security, and tool-library docs
environments/   Category and per-tool Containerfiles
installer/      Host provisioning and WSL configuration
registry/       Canonical catalog, schemas, validation, and reports
tests/          Integration, compatibility, and security tests
workloads/      Workload profiles and execution metadata
```

Start with [architecture overview](docs/architecture/overview.md), [component boundaries](docs/architecture/component-boundaries.md), and [deployment model](docs/architecture/deployment-model.md).

## Contributing

Contributions should improve reproducibility, measurable verification, and user control.

1. Read the architecture and component-boundary documents.
2. Make a focused change; preserve Rust ownership of local state and execution.
3. Add positive, negative, timeout, and authorization tests where applicable.
4. Record the exact environment and command for operational validation.
5. Distinguish mocked tests, container-userspace tests, native-host tests, and hardware tests.
6. Update documentation and generated reports when interfaces or evidence change.

```bash
git switch -c feature/<short-description>
git diff --check
git status --short
git diff
```

Do not commit credentials, tokens, private keys, or user data. Do not weaken security controls to make a test pass.

## License

Cuprum is licensed under the [MIT License](LICENSE). Third-party tools, SDKs, base images, and cloud services retain their own licenses and terms.

---

<div align="center">

**Cuprum — engineering environments you can inspect, reproduce, and control.**

</div>


## Platform activation and CLI branding

Run `cuprum --activate` inside Debian 13 (or through `launcher/cuprum.ps1 --activate` on Windows + WSL2) to validate the Debian host and workspace, acquire the cross-process activation lock, verify or start `cuprumd`, wait for IPC health and rootless Podman/Buildah/Skopeo readiness, and display the startup status panel alongside the embedded Cuprum logo (`icon.png` over Kitty Graphics Protocol when supported, or an ANSI/Unicode fallback in standard terminals).

Common lifecycle commands:

- `cuprum --activate [--no-graphics] [--json]` — Idempotently initialize, verify, and activate the platform
- `cuprum status` — Report live daemon, workspace, container runtime, and update status (or stopped state when offline)
- `cuprum doctor` — Run workstation, rootless Podman, Python venv, and host platform diagnostics
- `cuprum --version` (`-V` / `version`) — Display installed version and update policy
- `cuprum shutdown [--no-backup]` — Perform controlled daemon shutdown, flush SQLite session state, and unlink the Unix socket
