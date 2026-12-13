# Cuprum System Architecture

Cuprum is a modular electronics engineering workstation and compute orchestration platform designed around a **Rust-authoritative core** running inside Debian 13 Minimal on WSL2, paired with a Python API/CLI, modular Podman category containers stored on `D:\Electronics`, Google Drive manifest synchronization, and confirmation-gated Google Colab offloading.

## High-Level Component Architecture

```mermaid
flowchart TB
    User["User / Engineer (Windows 11 / WSL2)"] --> CLI["Python CLI & CuprumClient (interfaces/python)"]
    CLI -->|"Versioned JSON over /run/cuprum/cuprum.sock"| IPC["ipc-server (cuprumd)"]
    IPC --> Core["cuprum-core Orchestrator"]

    subgraph Rust["Authoritative Rust Workspace (core/rust/crates)"]
        Core --> Reg["registry-engine (JSON + SQLite)"]
        Core --> Res["resolver-engine"]
        Core --> Env["environment-engine"]
        Core --> WA["workload-analyzer"]
        Core --> Pol["execution-policy"]
        Core --> Sch["scheduler-engine"]
        Core --> Sto["storage-manager (50 GB Budget)"]
        Core --> Con["container-manager (Podman/Buildah)"]
        Core --> Sec["security-manager"]
        Core --> Col["colab-manager"]
        Core --> Trn["transfer-manager"]
        Core --> Out["result-manager"]
        Core --> Tel["telemetry-engine"]
    end

    Con -->|"Category Containers (D:\\Electronics\\podman)"| Podman["Podman / Buildah"]
    CLI -->|"Manifests & Configs Only"| GDrive["Google Drive Adapter"]
    CLI -->|"Official Colab CLI (No Nested Podman)"| Colab["Google Colab Runtime"]
```

## Confirmation-Gated Compute Routing Flow

```mermaid
sequenceDiagram
    participant U as User
    participant Py as Python CuprumClient
    participant R as Rust Core (cuprumd)
    participant E as Execution Runtime (Podman / Colab)

    U->>Py: Submit workload metadata
    Py->>R: IPC analyze_workload (protocol 1.0)
    R->>R: Resolve deps + analyze footprint + probe hardware
    R-->>Py: RoutingDecision (user_confirmation_required=true, execution_started=false)
    Py->>U: "Where do you want to run this simulation?"
    U-->>Py: Explicit environment choice
    Py->>R: IPC confirm_execution
    alt Incompatible or unconfirmed
        R-->>Py: POLICY_REJECTED (no silent fallback)
    else Confirmed & compatible
        R-->>Py: ScheduledJob (queued)
        R->>E: Dispatch local Podman or Colab CLI stage
        E-->>R: Artifacts & measured consumption
    end
```
