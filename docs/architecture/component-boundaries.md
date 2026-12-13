# Component Boundaries & Ownership Matrix

Cuprum enforces strict separation between platform control logic (Rust) and presentation/external adapters (Python).

## Rust vs. Python Responsibility Matrix

| Concern | Authoritative Owner | Implementation Location | Prohibited Bypass |
|---|---|---|---|
| Tool Registry & SQLite Index | Rust | `registry-engine`, `cuprum-core` | Python must not write SQLite registry tables directly |
| Schema Migrations & Pre-Backups | Rust | `cuprum-core/src/migrations.rs` | Never drops or overwrites legacy tables |
| Demand-Driven Tool & Digest Check | Rust | `cuprum-core/src/installer.rs` | No blind downloads when digest & version match |
| Container Execution & PID Cancel | Rust | `container-manager`, `cuprum-core` | Python cannot invoke `podman run` bypassing policy |
| Workload Analysis & Routing Policy | Rust | `workload-analyzer`, `execution-policy` | Canonical `tool_profiles.json` shared; no silent fallback |
| Persistent Sessions & Provenance | Rust | `cuprum-core/src/sessions.rs` | Secrets redacted via `security-manager` |
| Backups & Cross-Device Restore | Rust | `cuprum-core/src/backup.rs` | Traversal / symlink entries rejected before extraction |
| Storage Budget (50 GB Cap) | Rust | `storage-manager` | 40 GB warn / 45 GB critical / 50 GB block |
| CLI & Human Formatting | Python | `interfaces/python/cli/main.py` | Must dispatch Drive sync & jobs via Rust IPC |
| OAuth2 Browser & Drive HTTP v3 | Python | `authentication.py`, `google_drive_v3.py` | Tokens stay in OS credential store, never IPC |
| Google Colab CLI Wrapper | Python | `adapters/google-colab/colab_cli_adapter.py` | Runs only after Rust `confirm_execution` |

## 2. Component Architecture Diagram

```mermaid
flowchart TD
    subgraph PyLayer["Python Interface & External Adapters"]
        CLI["cli/main.py"]
        Client["cuprum_api.CuprumClient"]
        DriveAdapter["cuprum_api.drive_adapter + google_drive_v3"]
        ColabAdapter["adapters/google-colab/colab_cli_adapter"]
    end

    subgraph RustLayer["Rust Control Plane (ipc-server -> cuprum-core)"]
        IPC["ipc-server (cuprumd UDS / Named Pipe)"]
        Core["cuprum-core (CuprumEngine)"]
        Config["config & migrations"]
        Installer["installer & resolver-engine"]
        ContainerMgr["container-manager (Podman/Buildah/Skopeo)"]
        EnvEng["environment-engine (CPU/RAM/Disk/CUDA)"]
        Policy["workload-analyzer & execution-policy"]
        Scheduler["scheduler-engine & drive control"]
        SessionBk["sessions & backup"]
        StorageMgr["storage-manager & security-manager"]
    end

    CLI --> Client
    Client -->|"JSON-RPC"| IPC
    Client --> DriveAdapter
    Client --> ColabAdapter
    IPC --> Core
    Core --> Config
    Core --> Installer
    Core --> ContainerMgr
    Core --> EnvEng
    Core --> Policy
    Core --> Scheduler
    Core --> SessionBk
    Core --> StorageMgr
```
