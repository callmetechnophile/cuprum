# Component Boundaries & Strict Rust/Python Ownership

**Strict Separation Rule**: Rust performs all local work. Python communicates strictly with external cloud APIs when requested by Rust.

## Authoritative Responsibility Matrix

| Domain / Subsystem | Sole Owner | Implementation Location | Notes |
|---|---|---|---|
| Workstation CLI (`cuprum`) | **Rust** | `core/rust/crates/cuprum-cli` | Owns all subcommands & interactive routing prompts; Python CLI removed |
| Host, WSL2 & Debian Discovery | **Rust** | `environment-engine`, `cuprum-core::provision` | Native TOML `uv.toml`, Python/WindowsApps, Podman/Buildah/Skopeo, CUDA & disk checks |
| Workspace & Projects | **Rust** | `cuprum-core::config`, `cuprum-core::projects` | Independent workspace/project/result roots & SQLite `projects` table |
| Tool Registry, Deps & Digests | **Rust** | `registry-engine`, `resolver-engine`, `cuprum-core::installer` | Single SQLite registry + Podman/Skopeo digest reuse |
| Podman & Buildah Execution | **Rust** | `container-manager` | Safe `Command::new` arg arrays, `render_storage_conf`, PID termination, hardware grants |
| Workload Analyzer & Routing Policy | **Rust** | `workload-analyzer`, `execution-policy` | Reads `tool_profiles.json` + measures project bytes in Rust |
| Sessions, Events, Backups & Restores | **Rust** | `sessions.rs`, `migrations.rs`, `backup.rs` | Schema v3 + pre-migration backups + SHA-256 & traversal-safe `.tar.gz` restore |
| Drive Control & Sync Mapping State | **Rust** | `cuprum-core::drive` (`cuprum_drive.sqlite`) | Sole SQLite DB for accounts, folder bindings, conflicts, `drive_sync_entries` & checkpoints |
| External Adapter Bridge | **Rust → Python** | `cuprum-core::external_adapter` -> `adapters/external_adapter.py` | Rust validates, controls idempotent-only retries, validates JSON, and updates SQLite |
| Google OAuth / Drive / Colab SDKs | **Python** | `adapters/{external_adapter.py,google-drive,google-colab}`, `interfaces/python/cuprum_api` | Pure stateless external API adapters; zero local OS/SQLite/Podman/CLI code |

## 2. Component Architecture Diagram

```mermaid
flowchart TD
    RustCLI["cuprum-cli (Authoritative Rust CLI)"] -->|"JSON IPC"| IPC["ipc-server (cuprumd)"]
    IPC --> Core["cuprum-core (CuprumEngine)"]
    Core --> EnvProv["environment-engine & provision"]
    Core --> ProjCfg["config, projects & migrations (v3)"]
    Core --> InstCont["installer & container-manager"]
    Core --> WorkPol["workload-analyzer & execution-policy"]
    Core --> SessBk["sessions & backup"]
    Core --> ExtBridge["external_adapter Bridge (8-Step + Retry Policy)"]
    ExtBridge -->|"Versioned JSON Stdin/Stdout"| PyExt["adapters/external_adapter.py"]
    PyExt --> PyAuth["Google OAuth2 PKCE + DPAPI"]
    PyExt --> PyDrive["Google Drive v3 REST"]
    PyExt --> PyColab["Official Colab CLI Adapter"]
```
