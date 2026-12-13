# Incremental Implementation & Migration Plan

**Track ID:** `architecture-redesign_20261213`  
**Spec:** [spec.md](spec.md)  
**Blueprint & ADRs:** [architecture-blueprint.md](architecture-blueprint.md)  
**Status:** [ ] Awaiting Architecture Review

## Phase 0: Pre-Implementation Gate (Complete in Track Docs)
- Complete 15-area architecture audit (`KEEP / MODIFY / REDESIGN / REMOVE / ADD`).
- Freeze 9-layer component boundaries, dependency DAG, DB migration schemas, IPC extensions, and ADRs 001–007.

## Phase 1: Debian-Only Bootstrap & Configurable Workspace (`MODIFY` / `ADD`)
- Add `configuration-manager` crate + persistent user config (`workspace_root`, `projects_root`, `results_root`, `wsl_storage_root`).
- Unify `installer/provision-debian13.sh` to support both **native Debian 13** (skipping WSL/Windows steps) and **WSL2 Debian 13** (non-destructive reuse, tarball import only via explicit `-AuthorizeDebianInstall`, `wsl --manage` relocation guidance).
- Deprecate Windows dual-execution path (`cuprumd.exe` Windows Named Pipe / `GetDiskFreeSpaceExW` kept temporarily behind a deprecated dev feature or migrated cleanly to Debian UDS `/run/cuprum/cuprum.sock`).

## Phase 2: Database Migrations & Persistent Session/Provenance/Backup Stores (`ADD` / `MODIFY`)
- Implement `migration-manager` with pre-migration SQLite snapshot backups and `schema_migrations` versioning preserving existing `installed_tools`, `jobs`, and `drive_*` tables.
- Upgrade `registry-engine` (`tool_installations`, `container_images`, `image_digest`, `project_associations`).
- Move `telemetry-engine` and `result-manager` from in-memory `Vec`/`HashMap` to SQLite (`sessions`, `activity_events`, `execution_provenance`, `backups`, `restore_history`).

## Phase 3: Demand-Driven Tool Installer & Container/Image Manager (`ADD` / `MODIFY`)
- Add `installation-manager` + `skopeo` inspection wrapper inside `container-manager`:
  1. Query SQLite `registry-engine` & `installed_tools`.
  2. Query live `podman images --format json` (tags & `@sha256:` digests).
  3. Reuse matching image/version; invoke Buildah/Skopeo/Podman only on version/digest mismatch or missing install.
  4. Enforce explicit opt-in for USB/JTAG/GPU/host binds.

## Phase 4: Hardware Intelligence, Canonical Profiles & Async IPC (`MODIFY` / `REMOVE`)
- Remove duplicated `workloads/profiles/tool_profiles.yaml` leaving `workloads/profiles/tool_profiles.json` as sole canonical profile source.
- Add CUDA/driver & runtime compatibility inspection inside Debian `environment-engine`.
- Extend `ipc-server` UDS (`/run/cuprum/cuprum.sock`) with non-blocking Tokio task handles, genuine mid-run `cancel_job`, tool install/update RPCs, session/backup/restore RPCs, and graceful daemon flush + shutdown.

## Phase 5: Session Backup, Cross-Device Restore & Drive Public-Link Guard (`ADD` / `MODIFY`)
- Implement `backup-manager` (`tar.gz` / `tar.zst` compression + SHA-256 checksums + JSON session manifest + optional YAML export + continuous checkpoints + clean shutdown flush).
- Implement `restore-manager` (safe tar extraction preventing path traversal, digest/checksum verification, cross-device path rebinding).
- Enhance Google Drive adapter & Rust `DriveControlStore` with explicit security warning and allowlist handling when a user supplies an `"Anyone with the link — Editor"` folder URL under `drive.file` limitations.

## Phase 6: Documentation (`docs/architecture/*.md`), Migration Tests & Full Verification
- Write/update all 11 required files under `docs/architecture/*.md` with all 9 Mermaid diagrams.
- Execute the full unit, integration, security, recovery, and Debian WSL2 container/UDS/backup-restore test matrix without claiming skipped tests as passed.
