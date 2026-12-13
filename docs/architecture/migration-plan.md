# Architecture Migration Plan & ADRs

## Module Disposition & Final Architecture Separation

| Component / Crate | Classification | Summary of Final Changes |
|---|---|---|
| `core/rust/crates/cuprum-cli` & `launcher/cuprum.ps1` | **INTRODUCED** | Native Rust `cuprum` CLI binary owns all workstation commands & routing prompts |
| `core/rust/crates/cuprum-core` (`external_adapter`, `projects`, `provision`, `config`, `migrations`, `sessions`, `installer`, `backup`, `drive`) | **REDESIGNED** | Sole local control plane; schema v3 (`projects`); Rust->Python JSON bridge; owns `drive_sync_entries` & checkpoints |
| `core/rust/crates/environment-engine`, `container-manager`, `workload-analyzer` | **MODIFIED** | Ported host/WSL/`uv.toml` diagnostics, workspace discovery, `render_storage_conf`, and directory size measurement into Rust |
| `core/rust/crates/ipc-server` | **MODIFIED** | Exposed `doctor`, `discover_workspace`, `project_*`, `provision_plan`, `adapter_external_op`, `drive_sync_entries_*` |
| `adapters/external_adapter.py` | **INTRODUCED** | Single restricted versioned-JSON Python adapter entrypoint for Google OAuth/Drive/Colab only |
| `interfaces/python/cli/`, `diagnostics.py`, `workspace.py`, `sync_db.py`, `registry_client.py`, `storage_client.py`, `job_client.py`, `router_client.py`, `client.py`, `adapters/podman/podman_adapter.py`, `workloads/analyzers/`, `workloads/workflows/` | **REMOVED** | Eliminated all duplicate/non-permitted local system management from Python |

## Additional ADR

### ADR-007: Strict Rust Local Ownership / Python External API Adapter Separation
- **Decision**: Rust executes every local OS, container, project, registry, workload, SQLite, CLI, session, and backup operation; Python is limited exclusively to external Google OAuth, Drive v3, and Colab CLI adapters invoked by Rust over versioned JSON (`adapters/external_adapter.py`).
- **Consequences**: Zero split-brain state, zero Python SQLite databases, offline Rust resilience when external adapters fail or are absent.
