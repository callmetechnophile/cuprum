# Cuprum Architecture Overview

Cuprum is a Debian-native, local-first electronics engineering workstation manager and compute orchestration platform. It separates user presentation and external cloud API adapters (Python) from the authoritative control plane and SQLite persistence engine (Rust `cuprumd`), executing containerized EDA/TCAD/FPGA/embedded workflows inside rootless Podman/Buildah category environments on Debian 13 (native Linux or Windows 11 WSL2).

## Architectural Principles

1. **Debian-Only Execution Plane**: All engineering tools, rootless Podman containers, registries, SQLite stores, and `cuprumd` operate inside Debian 13. On Windows 11, PowerShell (`installer/install.ps1`, `installer/configure-wsl.ps1`, `launcher/cuprum.ps1`) acts strictly as the WSL2 bootstrap, DPAPI credential bridge, and CLI launcher.
2. **Authoritative Rust Control Plane**: Rust owns registry loading, SQLite migrations, dependency resolution, workload analysis, mandatory execution policy, job lifecycle, persistent sessions, activity events, compressed backups, and Google Drive synchronization control state.
3. **User-Owned Workspace Isolation**: Users configure `workspace_root`, `projects_root`, `results_root`, and optional `wsl_storage_root` independently without hardcoded paths or shared cloud accounts.
4. **Local-First Execution & Reproducibility**: SQLite is the single authoritative metadata store (`cuprum.sqlite`, `cuprum_jobs.sqlite`, `cuprum_drive.sqlite`, `cuprum_state.sqlite`), recording exact tool versions, container image digests, Podman versions, hardware snapshots, and IO provenance.

## 1. System Context Diagram

```mermaid
flowchart LR
    Builder["Independent Builder / Engineer"] -->|"CLI / Python API"| PyCLI["Python CLI & cuprum_api"]
    PyCLI -->|"Versioned JSON IPC (/run/cuprum/cuprum.sock)"| RustCore["cuprumd Authoritative Rust Core"]
    RustCore -->|"SQLite ACID Store"| SqliteDB["Local SQLite Databases & .tar.gz Backups"]
    RustCore -->|"Rootless Podman / Buildah / Skopeo"| Containers["Category Engineering Containers (Debian 13)"]
    PyCLI -->|"Explicit OAuth2 PKCE + Picker / Folder URL"| GDrive["Builder Personal Google Drive"]
    PyCLI -->|"Confirmed Colab Jobs Only (google-colab-cli)"| GColab["Google Colab Runtime"]
    WinHost["Windows 11 Bootstrap & DPAPI Bridge"] -.->|"WSL2 Debian 13 Launch & Secret Bridge"| PyCLI
```

## Further Reading

- [Component Boundaries](component-boundaries.md)
- [Data Flow](data-flow.md)
- [Debian Deployment Model](deployment-model.md)
- [IPC Protocol](ipc-protocol.md)
- [Security Model](security-model.md)
- [Storage Model](storage-model.md)
- [Compute Orchestration](compute-orchestration.md)
- [Google Drive Integration](google-drive-integration.md)
- [Session and Backup Architecture](session-and-backup.md)
- [Migration Plan & ADRs](migration-plan.md)
