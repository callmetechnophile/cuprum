# Cuprum Architecture Overview

> **Superseded Boundary Rule**: Rust is the **sole** authoritative execution, CLI, and control layer for all local system operations. Python is strictly limited to external Google service adapters (`google_oauth`, `google_drive`, `google_colab`) invoked by Rust over versioned JSON.

Cuprum is a Debian-native, local-first electronics engineering workstation manager and compute orchestration platform.

## Architectural Principles

1. **Complete Local Ownership in Rust**: Every operation involving Debian OS discovery, WSL2/Debian dependency orchestration, workspace & project filesystem management, Podman/Buildah/Skopeo execution, tool installation/digest reuse, SQLite state, registry, hardware probes, workload profiling, routing confirmation, sessions, events, compressed backups, restores, and the `cuprum` CLI runs natively in Rust (`cuprum` + `cuprumd`).
2. **Python Confined Strictly to External APIs**: Python executes zero local OS, container, registry, project, workload, or SQLite management code. It runs `adapters/external_adapter.py` (Google OAuth2 PKCE, Google Drive v3 API, Google Colab CLI) solely under Rust validation and retry control.
3. **Debian-Only Execution Plane**: Engineering containers, rootless Podman storage, SQLite databases, and `cuprumd` run inside Debian 13 (native Linux or Windows 11 WSL2). Windows PowerShell (`installer/*.ps1`, `launcher/cuprum.ps1`) acts strictly as the thin WSL2 bootstrap/launcher and DPAPI credential bridge.
4. **Local-First Offline Continuity**: When Python external adapters or network connections are unavailable, Rust remains 100% operational for all local engineering workflows.

## 1. System Context Diagram

```mermaid
flowchart LR
    Builder["Independent Builder / Engineer"] -->|"Authoritative Rust CLI"| RustCLI["cuprum (Rust CLI)"]
    RustCLI -->|"Versioned JSON IPC (/run/cuprum/cuprum.sock)"| RustCore["cuprumd (Rust Core Engine)"]
    RustCore -->|"All Local OS, Projects, Registry, Sessions & Backups"| LocalSys["Debian 13 + SQLite + .tar.gz Archives"]
    RustCore -->|"Rootless Podman / Buildah / Skopeo"| Containers["Category Engineering Containers (Debian 13)"]
    RustCore -->|"8-Step Versioned JSON Subprocess"| PyAdapter["adapters/external_adapter.py (External Only)"]
    PyAdapter -->|"OAuth2 PKCE + Drive v3"| GDrive["Personal Google Drive"]
    PyAdapter -->|"Official google-colab-cli"| GColab["Google Colab Runtime"]
```
