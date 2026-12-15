# Cuprum

**A local-first engineering workstation manager and compute orchestration platform for electronics, semiconductor, embedded, FPGA, RF/DSP, AI/ML, and scientific-computing workflows.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Host-Windows%2011%20%7C%20Debian%2013-informational)](#supported-platforms)
[![Core](https://img.shields.io/badge/Core-Rust-orange)](#architecture)
[![Execution](https://img.shields.io/badge/Containers-Rootless%20Podman-blue)](#execution-model)

Cuprum is designed to make a complex engineering workstation reproducible and manageable. It provides a canonical catalog of engineering tools, dependency resolution, isolated container environments, project and workload management, local hardware inspection, and optional user-owned cloud integrations.

Cuprum is **not a centrally operated SaaS platform**. Local workstation state and execution are controlled by the Rust core. Each user authorizes their own Google account for Drive or Colab features. Cuprum does not require a central Cuprum identity server.

> **Project status:** Active development. The repository contains substantial implementation across the Rust core, CLI, registry, installers, container integration, and Google adapters. It is not represented as a production-certified release. Live cloud authorization, hardware-specific validation, and release verification must be assessed on the target machine.

---

## Contents

- [At a glance](#at-a-glance)
- [Project goals](#project-goals)
- [Engineering tool domains](#engineering-tool-domains)
- [Architecture](#architecture)
- [Execution model](#execution-model)
- [Workload analysis and compute routing](#workload-analysis-and-compute-routing)
- [Google Drive integration](#google-drive-integration)
- [Google Colab integration](#google-colab-integration)
- [Installation and deployment](#installation-and-deployment)
- [First launch and CLI](#first-launch-and-cli)
- [Registry and tool lifecycle](#registry-and-tool-lifecycle)
- [Storage and workspace model](#storage-and-workspace-model)
- [Security model](#security-model)
- [Repository layout](#repository-layout)
- [Configuration and environment variables](#configuration-and-environment-variables)
- [Testing and verification](#testing-and-verification)
- [Known limitations and roadmap](#known-limitations-and-roadmap)
- [Contributing](#contributing)
- [License](#license)

---

## At a glance

| Area | Current repository design |
|---|---|
| Product type | Local-first engineering workstation manager |
| Primary control plane | Rust CLI + Rust daemon |
| External service adapters | Python, restricted to supported Google services |
| Windows host | Windows 11 + PowerShell launcher/bootstrap |
| Linux execution environment | Distribution-agnostic Linux control plane (Tier 1 tested: Debian 13 `amd64`, native or WSL2) |
| Container engine | Rootless Podman |
| Image build and registry tooling | Buildah and Skopeo |
| Local state | SQLite and versioned JSON manifests |
| Workload metadata | JSON profiles |
| Cloud storage | Optional, user-authorized Google Drive |
| Remote compute | Google Colab adapter using the official Colab CLI |
| Authentication ownership | Each user authorizes their own Google account |
| Tool catalog | 137 canonical tool records |
| Engineering categories | 11 |

### Design principles

1. **Local authority:** Rust owns local OS operations, workspace state, registry state, container execution, workload state, and user confirmation.
2. **No central account dependency:** Users operate their own local installation and authorize their own provider accounts.
3. **Linux execution plane with container isolation:** Engineering tools run inside upstream-matched rootless OCI containers on Linux hosts (Tier 1: Debian 13; Tier 2 capability-checked distros; WSL2 on Windows 11), not as Windows-native workloads.
4. **Explicit execution consent:** Workload analysis and routing do not start computation; an execution target must be confirmed.
5. **Offline continuity:** Local registry, project, and container operations do not require a Google account.
6. **Least privilege:** Google Drive integration is documented around the `drive.file` scope and user-selected or Cuprum-created files/folders.
7. **No fabricated verification:** Unknown tool metadata and unverified upstream sources remain explicitly unverified.
8. **Preserve user data:** Synchronization conflicts preserve both versions instead of silently overwriting either side.

---

## Project goals

Cuprum addresses recurring engineering-workstation problems:

- Engineering tools have different operating-system, compiler, library, and runtime requirements.
- Toolchains often conflict when installed globally on one machine.
- Rebuilding a workstation after OS changes or hardware upgrades is expensive.
- Simulation workloads can exceed available RAM, GPU memory, or temporary storage.
- Tool installation status, image versions, and project dependencies need traceability.
- Cloud synchronization must not require users to hand over account ownership to a platform operator.

Cuprum provides a common control plane for these concerns. It does not replace the engineering applications themselves, vendor licensing systems, or specialist GUI workflows.

### Explicit non-goals

- A centrally hosted Cuprum account or identity service.
- A cloud service that stores users' provider tokens.
- A general-purpose Kubernetes replacement.
- Arbitrary distributed execution across unrelated machines.
- Automatic redistribution of proprietary engineering software.
- Replacement of externally managed ANSYS or COMSOL installations.

---

## Engineering tool domains

The checked-in catalog currently defines **137 canonical tool records across 11 categories**. The category catalog is the source of the counts below; tools associated with multiple categories are represented by one canonical tool record.

| Category | Catalog entries |
|---|---:|
| Semiconductor Engineering and TCAD | 17 |
| Analog, Digital and Mixed-Signal IC Design | 14 |
| FPGA, RTL and Hardware Verification | 16 |
| PCB Design and Electronic CAD | 10 |
| Embedded Systems and Firmware | 19 |
| Programming Languages and Build Systems | 15 |
| Instrumentation, Testing and Measurement | 10 |
| RF Engineering and DSP | 8 |
| AI, ML and Scientific Computing | 9 |
| Engineering Infrastructure and DevOps | 12 |
| Technical Documentation and Data Processing | 10 |
| **Total category associations** | **140** |

The category association total can exceed the number of unique tools because a tool may belong to more than one engineering domain.

Examples of cataloged software include:

- **TCAD / scientific computing:** DEVSIM, Gmsh, Elmer FEM, MOOSE, PETSc, LAMMPS, ASE, OVITO, Quantum ESPRESSO, GPAW.
- **IC design:** Xschem, ngspice, Magic, KLayout, Netgen, OpenVAF, Icarus Verilog, Verilator.
- **FPGA / RTL:** Yosys, ABC, GHDL, Surelog, Verible, SymbiYosys, Z3, OpenSTA, OpenROAD, nextpnr.
- **PCB / CAD:** KiCad, KiKit, SKiDL, Gerbonara, FreeCAD, openEMS, LibrePCB.
- **Embedded:** GCC, LLVM/Clang, ARM GNU Toolchain, RISC-V GNU Toolchain, GDB, OpenOCD, probe-rs, ESP-IDF, Zephyr, PlatformIO, Renode, QEMU.
- **Programming/build:** Python, Rust/Cargo, Go, Java JDK, Node.js, CMake, Ninja, Meson, Make, MLIR, GNU binutils, GFortran.
- **Instrumentation:** sigrok, PulseView, OpenHTF, PyVISA, PySerial, Wireshark, USB utilities.
- **RF/DSP:** GNU Radio, Gqrx, SoapySDR, gr-osmosdr, liquid-dsp, GNU Octave, scikit-rf.
- **AI/ML:** PyTorch, ONNX Runtime, LiteRT, OpenCV, and scientific Python components.

The exact current catalog and metadata are maintained in [registry/catalog/tools.json](registry/catalog/tools.json), [registry/catalog/categories.json](registry/catalog/categories.json), and [registry/catalog/dependencies.json](registry/catalog/dependencies.json).

**Catalog presence is not proof of installation or upstream verification.** Source verification, compatibility, license restrictions, and local installation state are separate fields/states. Refer to [the source verification policy](docs/tool-library/source-verification.md).

ANSYS and COMSOL are treated as externally managed applications and are excluded from automated Cuprum container installation.

---

## Architecture

Cuprum uses a Rust-authoritative local control plane and a narrow Python external-service boundary.

```mermaid
flowchart TD
    User["Engineer / User"]
    Launcher["Windows PowerShell launcher"]
    CLI["Rust CLI: cuprum"]
    Daemon["Rust daemon: cuprumd"]
    Core["Rust core and engines"]
    State["SQLite state and JSON manifests"]
    Podman["Rootless Podman"]
    Build["Buildah / Skopeo"]
    Containers["Debian engineering containers"]
    Adapter["Python external adapter"]
    Google["Google OAuth / Drive v3"]
    Colab["Official Google Colab CLI"]
    
    User --> Launcher
    Launcher --> CLI
    User --> CLI
    CLI --> Daemon
    Daemon --> Core
    Core --> State
    Core --> Podman
    Core --> Build
    Podman --> Containers
    Core --> Adapter
    Adapter --> Google
    Adapter --> Colab
```

### Component ownership

| Component | Responsibility |
|---|---|
| `cuprum` Rust CLI | User-facing commands and interactive routing confirmation |
| `cuprumd` Rust daemon | Local control-plane service and IPC request processing |
| `cuprum-core` | Configuration, projects, provisioning, sessions, backups, Drive control state, and external adapter orchestration |
| `environment-engine` | Host, Debian/WSL, hardware, and storage discovery |
| `registry-engine` | Tool catalog and installation metadata |
| `resolver-engine` | Dependency graph and compatibility resolution |
| `container-manager` | Podman / Buildah operations and container lifecycle |
| `workload-analyzer` | Resource estimation and workload profile evaluation |
| `execution-policy` | Eligible execution targets and explicit user confirmation |
| `adapters/external_adapter.py` | Restricted bridge to external Google services |
| `adapters/google-drive/` | Google Drive v3 transport implementation |
| `adapters/google-colab/` | Google Colab CLI adapter |
| PowerShell scripts | Windows bootstrap, WSL2 delegation, and launcher integration |

Python is not intended to be a second local state manager. The architecture documentation assigns local OS, container, registry, project, SQLite, CLI, session, and backup operations to Rust.

### Inter-process communication

The documented IPC protocol is versioned newline-delimited JSON (NDJSON).

- Debian / WSL2 socket: `/run/cuprum/cuprum.sock`
- Windows development/test pipe: `\\.\pipe\cuprum-ipc`
- Protocol version: `1.0`

Requests carry a protocol version, request identifier, operation, and payload. The daemon validates operation and payload structure before dispatch. The external adapter bridge is allowlisted and rejects secret-bearing request fields.

See [IPC protocol](docs/architecture/ipc-protocol.md), [component boundaries](docs/architecture/component-boundaries.md), and [data flow](docs/architecture/data-flow.md).

---

## Execution model

The control plane runs natively on Linux (Debian 13 is the Tier 1 tested reference platform; native WSL2 Linux distributions are supported on Windows 11).

On Windows, PowerShell is a thin bootstrap/launcher layer that delegates Cuprum execution to the configured WSL2 Linux distribution. Engineering containers are run through rootless Podman with per-tool OCI images.

### Why rootless Podman?

Cuprum uses rootless container execution to reduce the privileges available to engineering workloads. Buildah and Skopeo support image construction and image operations.

Container isolation is not a substitute for reviewing individual tools, mounts, network permissions, hardware passthrough, or upstream licensing constraints. Workload/container policy must be validated for each workload.

### Tool installation lifecycle

The intended managed flow is:

1. Resolve a canonical tool ID from the registry.
2. Inspect the tool's dependency requirements and verification metadata.
3. Resolve the dependency graph.
4. Validate compatibility and license constraints.
5. Reuse an existing image when the expected image digest matches.
6. Otherwise build or obtain the required image through the configured container toolchain.
7. Verify the installed tool state.
8. Persist installation state and image digest in local state.

An image existing on the machine does not prove that every tool in its category is installed. Tool-level installation state is distinct from catalog presence.

---

## Workload analysis and compute routing

Cuprum includes workload profiles under [workloads/profiles/tool_profiles.json](workloads/profiles/tool_profiles.json).

The profiles describe characteristics such as:

- Tool category and workload adapter.
- Parallelization support.
- Baseline RAM.
- RAM scaling inputs, where defined.
- Temporary storage and output multipliers.
- GPU support.

The environment engine is designed to inspect local CPU, memory, available storage, WSL/native Debian context, and NVIDIA GPU/driver/CUDA details where available.

### Routing policy

The documented routing policy evaluates supported targets without starting a job. Eligible targets may include:

- Local Debian CPU execution.
- Local Debian/Podman GPU execution where compatible.
- Google Colab CPU.
- Google Colab GPU.
- Google Colab TPU where the workload and runtime are compatible.
- Hybrid staged workflows for explicitly supported pipelines.

The flow is:

1. Analyze the workload.
2. Inspect local hardware and available remote-runtime capabilities.
3. Estimate resource requirements and identify uncertainty.
4. Present compatible execution choices.
5. Require explicit user confirmation.
6. Execute only the confirmed target.
7. Record execution provenance and outputs.

Cuprum must not silently fall back from GPU to CPU or from Colab to local execution. A proposed route is not proof that a remote runtime is available. Predictions and estimates must be distinguished from measured values.

See [compute orchestration](docs/architecture/compute-orchestration.md).

---

## Google Drive integration

Google Drive is optional. Local engineering workflows should remain available when the user has not connected Google Drive.

The checked-in Drive architecture describes:

- Per-user Google OAuth 2.0 authorization using PKCE.
- A least-privilege `drive.file` scope.
- User-selected or Cuprum-created folder access.
- Google Drive API v3 transport through the Python external adapter.
- Rust-owned account, folder, sync, and conflict metadata.
- Per-user credential protection using Windows DPAPI, including a WSL2-to-Windows DPAPI bridge.
- Bidirectional synchronization with SHA-256 verification.
- Conflict preservation rather than silent overwrite.

### Developer setup versus user setup

The repository documentation separates one-time application configuration from each user's authorization.

**Maintainer responsibilities:**
- Configure the Cuprum Google Cloud project.
- Enable the Google Drive API and Google Picker API when used.
- Configure the OAuth consent screen.
- Create the Desktop OAuth client configuration.
- Complete required Google verification/publishing steps before broad public distribution.

**Individual user responsibilities:**
- Sign in with their own Google account through the system browser.
- Authorize the requested access.
- Select or connect a Drive folder.
- Manage or revoke their own authorization.

The current repository's documented onboarding is CLI-based:

```powershell
cuprum drive auth
cuprum drive picker
cuprum drive status
```

Where manual folder connection is supported by the configured OAuth permissions:

```powershell
cuprum drive connect https://drive.google.com/drive/folders/<FOLDER_ID>
```

Under the documented `drive.file` policy, a raw folder URL is not by itself sufficient authorization. A folder must be created by Cuprum or explicitly selected through the supported Picker flow. See [Google Drive permissions](docs/google-drive-permissions.md).

### Synchronization behavior

The documented synchronization implementation tracks Drive file IDs and SHA-256 state, scopes queries to the selected folder, and uses pagination. Simultaneous local and remote changes are preserved as a conflict copy and recorded for user resolution.

Example conflict-resolution command from the repository documentation:

```powershell
cuprum drive resolve-conflict <CONFLICT_ID> keep_local
cuprum drive resolve-conflict <CONFLICT_ID> keep_remote
cuprum drive resolve-conflict <CONFLICT_ID> keep_both
```

Optional project and simulation-result synchronization is separate from registry/schema/configuration synchronization and is opt-in.

See:
- [Google Drive architecture](docs/google-drive-architecture.md)
- [OAuth setup](docs/google-oauth-setup.md)
- [Permissions](docs/google-drive-permissions.md)
- [Security](docs/google-drive-security.md)
- [Synchronization](docs/google-drive-sync.md)
- [Integration testing](docs/google-drive-testing.md)

---

## Google Colab integration

Cuprum contains a Google Colab adapter under `adapters/google-colab/`. The architecture routes Colab operations through the restricted external adapter boundary and documents use of the official Colab CLI.

The workload policy is designed to inspect remote runtime capabilities and ask for an explicit execution decision before dispatch.

Important constraints:

- Colab authorization belongs to the individual user.
- Drive authorization and Colab runtime authorization are separate concerns.
- Runtime availability, GPU type, memory, TPU compatibility, session limits, and provider policy are not guaranteed by Cuprum.
- Hybrid execution is limited to defined stages with data transfer and provenance, not arbitrary distributed execution.
- Live Colab validation requires an authenticated user session and cannot be established by a mock adapter test.

---

## Installation and deployment

### Supported platforms

| Host / environment | Role |
|---|---|
| Windows 11 x64 / ARM64 | Supported bootstrap host in the Windows installer |
| Debian 13 (`amd64`) native / WSL2 | Tier 1 tested Linux host & container execution environment |
| Ubuntu, Fedora, RHEL/Rocky/Alma, Arch, openSUSE, Alpine | Tier 2 capability-compatible Linux hosts (`HostPlatform` + per-tool OCI containers) |
| Android, ChromeOS, embedded / incomplete userns | Tier 3 unsupported/blocked (fail-closed kernel capability gate) |

### Windows 11 + WSL2

The standalone Windows bootstrapper is located at:

`distribution/windows/install.ps1`

The repository also contains a broader workstation provisioning path at:

`installer/install.ps1`

These scripts have different responsibilities and parameters. Inspect the script's help and the current installation documentation before running either one. Do not assume the two paths are interchangeable.

The distribution bootstrapper is designed to:
- Verify a signed release manifest and archive.
- Detect Windows architecture.
- Detect or install WSL2 when authorized.
- Reuse a compatible existing Debian WSL2 distribution.
- Avoid importing an ISO as a WSL root filesystem.
- Delegate installation to Debian.
- Create a thin Windows launcher.

From a PowerShell session in a checked-out repository, inspect available parameters:

```powershell
Get-Help .\distribution\windows\install.ps1 -Full
Get-Help .\installer\install.ps1 -Full
```

Example invocation for the repository-based workstation installer:

```powershell
.\installer\install.ps1 -WhatIf
```

Review the planned changes before invoking without `-WhatIf`. Provisioning may require administrator approval, WSL changes, package downloads, and disk space.

### Linux Hosts (`installer/provision-linux.sh` & `distribution/linux/install.sh`)

The Linux provisioner auto-detects `/etc/os-release` and supported host package managers (`apt`, `dnf`/`dnf5`/`microdnf`, `pacman`, `zypper`, `apk`, `xbps`, `emerge`), validates kernel capabilities (`user_namespaces`, subuid/subgid, cgroups, `/dev/fuse`, seccomp), configures rootless Podman/Buildah/Skopeo, and keeps `systemd` optional. Debian 13 (`amd64`) is Tier 1 tested; other families run as Tier 2 when capabilities pass.

### Installation safety

- Back up important work before provisioning.
- Do not run scripts copied from unverified sources.
- Review requested administrator actions.
- Do not disable OS security controls to work around a failed installation.
- Use an existing compatible Debian distribution only after checking that it is the intended environment.
- The project does not claim that a clean installation has been tested on every Windows hardware/driver configuration.

---

## First launch and CLI

The authoritative CLI is the Rust `cuprum` binary. On Windows, the PowerShell launcher delegates execution into the configured Debian WSL2 distribution.

The launcher defaults to a status command when no arguments are supplied. The repository's IPC and architecture documents list command domains for health/diagnostics, workspace and projects, registry, tools/containers, workloads/jobs, provenance, storage, sessions/backups, and Google Drive.

Start by inspecting the CLI's own help:

```powershell
cuprum --help
cuprum doctor
cuprum status
cuprum version
```

For detailed Drive onboarding:

```powershell
cuprum drive --help
cuprum drive auth
cuprum drive status
```

The exact available subcommands depend on the binary version installed. Use `cuprum <command> --help` for current argument syntax; this README does not invent command flags not confirmed by the CLI source.

### Local browser registration wizard: planned

A localhost registration experience at `127.0.0.1:5204` has been specified as a future first-run UX. The requested form includes profile details, date picker, logo, Google integration configuration, Drive folder selection, and generation/synchronization of `admin.json`.

**This browser registration wizard is not documented as implemented in the inspected `main` branch.** Current Google Drive setup documentation uses the CLI commands above. Do not expect the browser form to launch until its server, frontend, validation, schema, and tests have been implemented and released.

---

## Registry and tool lifecycle

The registry separates canonical tool metadata, category associations, dependency metadata, and installation state.

Relevant paths:

| Path | Purpose |
|---|---|
| `registry/catalog/tools.json` | Canonical tool catalog |
| `registry/catalog/categories.json` | Engineering categories and category-to-tool associations |
| `registry/catalog/dependencies.json` | Directed tool dependency graph |
| `registry/schema/` | JSON schema definitions |
| `registry/data/` | Registry source records |
| `registry/reports/` | Generated catalog/source/compatibility reports |

The registry documentation describes SQLite as authoritative for local installed versions, image digests, release discovery state, and update history. JSON catalogs are structured manifests and exports, not a substitute for live installation checks.

### Source verification states

The source verification policy distinguishes:

- `verified`
- `partially_verified`
- `requires_validation`
- `unsupported`
- `deprecated`

Unknown upstream metadata must remain unknown rather than being fabricated. License-restricted software must not be bundled or redistributed unless the license and installer authorization permit it.

---

## Storage and workspace model

Cuprum supports configurable workspace, project, result, WSL storage, and package/cache paths. The deployment documentation describes defaults such as:

- WSL2 workspace: `/mnt/d/Electronics`
- Native Debian workspace: `$HOME/Cuprum`
- Projects under the configured workspace unless separately configured.
- Results under the configured workspace unless separately configured.
- Package caches under `D:\Packages` (mapped into WSL2) or Linux cache paths.

### Logical cache budget

The workstation design reserves a 50 GB logical cache/temporary-data budget:

| Resource | Budget |
|---|---:|
| Podman cache/build | 15 GB |
| APT cache | 3 GB |
| Git/build | 7 GB |
| Python/Rust/Go package caches | 8 GB |
| Colab staging | 5 GB |
| Simulation temporary data | 7 GB |
| Installer/download staging | 3 GB |
| Headroom | 2 GB |
| **Total** | **50 GB** |

Design thresholds:
- Warning at 40 GB.
- Critical at 45 GB.
- Hard ceiling at 50 GB.

This is a logical budget policy, not a guarantee that the WSL virtual disk file will remain exactly 50 GB. Deleting files inside WSL does not necessarily shrink the physical VHDX immediately.

User project files and simulation results must not be automatically deleted as cache cleanup. Cleanup should be inspectable and should require explicit user intent for user-owned data.

---

## Security model

Cuprum's security architecture is local-first and account-scoped.

### Existing documented controls

- User-owned Google OAuth authorization using PKCE.
- Least-privilege Drive scope documentation.
- DPAPI-protected per-user credential storage, including the WSL2 bridge.
- Rust IPC checks rejecting raw OAuth token/secret fields.
- Sensitive-text redaction in logs and diagnostics.
- Account-scoped Drive folder binding and cross-account checks.
- Folder-scoped Drive queries.
- SHA-256 verification for synchronized files.
- Conflict preservation.
- Signed release-manifest and archive verification in the Windows distribution bootstrapper.

These are descriptions in repository documentation and source. Their presence does not by itself constitute independent security certification.

### Secrets

Do not commit credentials, API keys, OAuth tokens, refresh tokens, private keys, or client secrets.

The existing Google Drive security documentation says tokens are protected using Windows DPAPI and that Rust IPC rejects raw token fields. Public application identifiers, OAuth client configuration, API keys, and end-user OAuth tokens have different security properties; do not assume every value labelled “API key” is an OAuth credential.

### Planned credential recovery and registration features

The following were discussed as future requirements but are **not claimed as implemented by this README**:

- Browser registration at `127.0.0.1:5204`.
- A profile `admin.json` synchronized to a user-selected Drive folder.
- AES-256-GCM encryption of sensitive configuration values in that JSON.
- Envelope encryption and recovery-wrapped data-encryption keys.
- Offline 256-bit recovery key.
- TOTP and/or WebAuthn 2FA for sensitive operations and recovery.
- New-device recovery and device revocation.

Do not store encryption keys beside the ciphertext they protect. A recovery factor verifies or restores access only when a complete cryptographic key-recovery design exists. 2FA does not, by itself, decrypt a backup. These items must remain labelled planned until implemented, tested, and documented in the source.

### Privacy statement

Cuprum is intended to keep workstation data under the user's control. Local-only features should not require a Cuprum-operated cloud service. When users enable Google integrations, the selected data is transmitted to their own Google account according to the configured OAuth scopes and synchronization settings. Users should inspect the data categories and consent settings before enabling synchronization.

---

## Repository layout

The following is a high-level map of the current repository structure.

```text
cuprum/
├── .github/
│   └── workflows/           # GitHub Actions workflow definitions
├── adapters/
│   ├── google-colab/        # Google Colab external adapter
│   ├── google-drive/        # Google Drive v3 adapter
│   ├── podman/              # Container-related templates/adapters
│   └── external_adapter.py  # Restricted external-service entry point
├── audit/                   # Architecture, security, test and audit material
├── conductor/               # Workstation orchestration-related components
├── core/
│   └── rust/                # Rust workspace and core crates
├── distribution/
│   ├── common/
│   ├── linux/
│   ├── release/
│   └── windows/              # Windows distribution bootstrapper
├── docs/
│   ├── api/
│   ├── architecture/
│   ├── installation/
│   ├── reports/
│   ├── tool-library/
│   └── google-drive-*.md
├── environments/             # Engineering environment definitions
├── installer/                # Workstation / WSL2 provisioning
├── interfaces/
│   └── python/                # Python external-service interface packages
├── launcher/                  # Windows-to-Debian launcher
├── registry/
│   ├── catalog/
│   ├── data/
│   ├── reports/
│   ├── schema/
│   └── validation/
├── tests/
│   ├── compatibility/
│   ├── integration/
│   └── security/
└── workloads/
    └── profiles/              # Workload resource profiles
```

This is a navigational overview, not an exhaustive file manifest. The repository tree is the authoritative source for the current layout.

---

## Configuration and environment variables

The checked-in documentation explicitly references the following configuration variables:

| Variable | Purpose |
|---|---|
| `CUPRUM_GOOGLE_CLIENT_ID` | Google Desktop OAuth client ID configuration |
| `CUPRUM_GOOGLE_OAUTH_CLIENT` | Path to an external OAuth client configuration file in documented live Drive tests |
| `CUPRUM_ENV` | Selects the documented `dev` or `prod` Google app configuration |
| `CUPRUM_TEST_DRIVE_FOLDER` | Drive folder URL for live integration tests |
| `CUPRUM_RELEASE_REPO` | Optional release repository override in Windows bootstrapper |
| `CUPRUM_PINNED_RELEASE_CERT_PEM` | Pinned release certificate input for the Windows bootstrapper |
| `CUPRUM_WSL_DISTRO` | Optional WSL distribution override in launcher |
| `CUPRUM_WORKSPACE_ROOT` | Optional workspace root override |
| `CUPRUM_HOME` | Optional repository/home override used by launcher |

Do not put credentials in shell history, command-line arguments, checked-in configuration, or diagnostic output. Store sensitive values using the credential mechanisms supported by the installed version.

For exact variable parsing and precedence, inspect the relevant source files and script help for the release being used.

---

## Testing and verification

The repository includes Rust, Python, installer, compatibility, integration, and security test areas. The Google Drive testing guide documents deterministic tests using mocks and a real local Rust daemon, plus separate live tests that require an authenticated Google account and a configured test folder.

### Rust

From the Rust workspace directory:

```bash
cd core/rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo audit --file Cargo.lock
```

### Python adapters

Use the repository's configured Python environment and test dependencies. The Google Drive testing guide gives these targeted test paths:

```bash
pytest tests/integration/test_google_drive_user_auth_full.py \
  interfaces/python/tests/test_drive_bidirectional_and_oauth.py \
  interfaces/python/tests/test_drive_folder_connection.py
```

Run commands from the repository root and ensure required dependencies are installed first. Some tests may be located in or require a specific Python environment; inspect their fixture and configuration before interpreting failures.

### Live Google Drive checks

The documented live integration test requires a real Google test account and folder:

```powershell
$env:CUPRUM_GOOGLE_OAUTH_CLIENT = "D:\Electronics\secrets\google-oauth-client.json"
$env:CUPRUM_TEST_DRIVE_FOLDER = "https://drive.google.com/drive/folders/<YOUR_TEST_FOLDER_ID>"
pytest tests/integration/test_live_external_checks.py -k drive -v
```

This test must be reported as skipped/blocked when the required credentials are absent. A mocked adapter test is not a live Google Drive validation.

### CI status

`.github/workflows/ci.yml` defines Linux (`ubuntu-latest`), Windows (`windows-latest`), 7-distro container matrix (`debian`, `ubuntu`, `fedora`, `rockylinux`, `alpine`, `archlinux`, `opensuse`), and security audit jobs. Always check live GitHub Actions workflow runs after pushing before treating remote CI jobs as passing; local Podman container matrix runs validate userspace and package-manager behavior rather than native distro kernels.

### Verification discipline

Always report:
- Exact command and working directory.
- OS and runtime versions.
- Passed, failed, skipped, and blocked tests.
- Whether cloud tests used real accounts or mocks.
- Whether hardware-specific checks used actual hardware.
- Relevant commit SHA.

A passing unit suite does not prove a complete Windows install, real cloud authorization, or hardware passthrough.

---

## Known limitations and roadmap

This section deliberately distinguishes existing repository structure from proposed work.

### Implemented/documented foundations

- Rust CLI and daemon architecture.
- Rust-authoritative local state and execution boundaries.
- Versioned NDJSON IPC.
- Tool catalog and JSON schemas.
- Workload profiles and routing policy.
- Distribution-agnostic Linux & Debian 13 deployment model.
- Windows bootstrap and WSL2 launcher.
- Rootless Podman / Buildah / Skopeo integration points.
- Per-user Google Drive OAuth/Picker and Drive synchronization architecture.
- Google Colab external adapter.
- Audit and test directories.

### Validation still required for a production claim

- Clean install on supported Windows 11 variants.
- Clean native Linux VM installs across non-Debian Tier 2 families (`Ubuntu`, `Fedora`, `Rocky`, `Arch`, `openSUSE`, `Alpine`) beyond container matrix runs and ARM64 hardware pass.
- Real workload builds and representative engineering tool execution.
- Hardware passthrough on supported CPU/GPU configurations.
- Live Google OAuth, Drive Picker, Drive sync and conflict recovery.
- Live Colab authorization and remote runtime execution.
- Cross-Windows-user isolation tests.
- Complete upgrade, rollback, and uninstall lifecycle.
- Current CI workflow runs and signed release artifacts.
- Independent security review and reproducible adversarial tests.

### Planned enhancements (not current capabilities)

- Local browser registration wizard at `127.0.0.1:5204`.
- Unified registration profile and `admin.json` configuration lifecycle.
- Explicit opt-in field-level profile synchronization.
- Encrypted API credential fields in `admin.json` using envelope encryption.
- Offline recovery key, 2FA/passkeys, recovery codes, and new-device recovery.
- Formal device enrollment and revocation lifecycle.

These items must not be advertised as available until the implementation and tests land in the repository.

---

## Contributing

Contributions should preserve the project's component boundaries and security model.

### Before opening a change

1. Read [architecture overview](docs/architecture/overview.md).
2. Read [component boundaries](docs/architecture/component-boundaries.md).
3. Read [IPC protocol](docs/architecture/ipc-protocol.md) before changing RPC contracts.
4. Read the relevant tool registry and verification documentation before adding tools.
5. Read Google Drive security and permission documentation before changing OAuth or sync behavior.
6. Add tests for failure paths, malformed input, and authorization boundaries.
7. Update documentation when interfaces, command syntax, schemas, or supported platforms change.

### Engineering requirements

- Do not create a second authority for local state.
- Keep Python limited to documented external-service adapter responsibilities.
- Do not add secrets to Git.
- Do not weaken container restrictions to make a workload pass.
- Do not fabricate tool versions, sources, compatibility, progress, or installation state.
- Preserve existing user data during migrations and cleanup.
- Clearly label mocks, skipped integrations, and unverified hardware behavior.

### Suggested contribution workflow

```bash
git clone https://github.com/callmetechnophile/cuprum.git
cd cuprum
git switch -c feature/<short-description>

# Make a focused change and add tests.

git diff --check
git status --short
git diff

git add <intended-files>
git commit -m "type(scope): describe the change"
git push -u origin feature/<short-description>
```

Do not use destructive Git operations on a working tree containing user changes.

---

## License

Cuprum is distributed under the MIT License. See [LICENSE](LICENSE).

The MIT license for Cuprum does not override the licenses, terms of service, or redistribution restrictions of third-party engineering tools, SDKs, container base images, or cloud services. Users remain responsible for complying with those terms.

---

## Documentation index

| Document | Subject |
|---|---|
| [Architecture overview](docs/architecture/overview.md) | System-level architecture |
| [Component boundaries](docs/architecture/component-boundaries.md) | Rust/Python ownership |
| [Data flow](docs/architecture/data-flow.md) | Local and external service flow |
| [Deployment model](docs/architecture/deployment-model.md) | Linux, WSL2, and storage paths |
| [Linux platform support](docs/architecture/linux-platform-support.md) | Host detection, Tier 1/2/3 matrix, and package adapters |
| [Architecture detection](docs/architecture/architecture-detection.md) | Multi-layer hardware/ABI preflight and `CanonicalArch` |
| [Container runtime](docs/architecture/container-runtime.md) | Rootless Podman/Buildah staged builds, digests, and rollback |
| [Verification policy](docs/tool-library/verification-policy.md) | 6-axis verification, version probing, and SQLite v10 |
| [IPC protocol](docs/architecture/ipc-protocol.md) | NDJSON protocol and RPC operations |
| [Compute orchestration](docs/architecture/compute-orchestration.md) | Workload analysis and routing |
| [Google Drive architecture](docs/google-drive-architecture.md) | Drive control and adapter design |
| [Google OAuth setup](docs/google-oauth-setup.md) | Maintainer and user authorization setup |
| [Google Drive permissions](docs/google-drive-permissions.md) | Scopes and folder access |
| [Google Drive security](docs/google-drive-security.md) | Token isolation and secret handling |
| [Google Drive sync](docs/google-drive-sync.md) | Bidirectional sync and conflicts |
| [Google Drive testing](docs/google-drive-testing.md) | Deterministic and live test procedures |
| [Registry schema](docs/tool-library/registry-schema.md) | Tool metadata and SQLite state |
| [Source verification](docs/tool-library/source-verification.md) | Upstream trust and verification states |

---

**Cuprum — reproducible engineering environments, locally controlled.**
