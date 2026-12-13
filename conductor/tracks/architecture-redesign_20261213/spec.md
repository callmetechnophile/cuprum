# Specification: Cuprum Debian-Native Master Architecture Redesign

**Track ID:** `architecture-redesign_20261213`  
**Status:** Proposed (Awaiting Architecture Review before Implementation)

## Frozen Non-Negotiable Principles
1. **Debian-Only Execution:** All Cuprum services (`cuprumd`), Rust crates, SQLite databases, containers (Podman/Buildah/Skopeo), engineering tools, and workloads run strictly inside Debian (native Debian 13 or Debian 13 WSL2 on Windows 11). PowerShell on Windows is strictly a bootstrap/WSL2/credential-bridge/launcher host—never a second execution architecture.
2. **User-Owned Configurable Workspace:** Builders independently configure WSL2 distro storage location, Cuprum workspace root inside Debian (`bin/`, `registry/`, `containers/`, `projects/`, `metadata/`, `backups/`, `cache/`, `logs/`, `results/`), project directory, and optional results directory. No hardcoded paths.
3. **Local-First, Rust-Authoritative Execution:** Local Debian is primary; Colab is optional/explicit; Google Drive is external backup/sync only; SQLite (`schema_migrations`-versioned) is the single authoritative local metadata store owned by Rust.
4. **Strict Per-Installation Isolation:** Registry, containers, projects, sessions, OAuth tokens, Drive bindings, and backup archives never cross installations/users.
5. **Reproducibility:** Every engineering run records tool version, container image name/tag/digest, Podman runtime version, resolved dependency versions, execution config, hardware snapshot, input/output checksums, and `session_id`.

## Pre-Implementation Scope
Before changing application code, produce and review all 16 deliverables in [architecture-blueprint.md](architecture-blueprint.md) and approve [plan.md](plan.md).
