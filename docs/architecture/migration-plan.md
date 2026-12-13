# Architecture Migration Plan & Architecture Decision Records (ADRs)

## Module Disposition & Migration Mapping

| Component / Crate | Classification | Summary of Redesign Changes |
|---|---|---|
| `installer/provision-debian13.sh`, `configure-wsl.ps1`, `install.ps1` | **MODIFY** | Added native Debian detection, `skopeo`, rootfs archive guard, configurable workspace/project/result/WSL roots |
| `core/rust/crates/cuprum-core` | **REDESIGN** | Added `config`, `migrations` (`CURRENT_SCHEMA_VERSION=2` + pre-backups), `sessions`, `installer`, `backup`, and PID cancel |
| `core/rust/crates/container-manager` | **MODIFY** | Added `podman images --digests`, `skopeo inspect`, `terminate_pid`, explicit hardware access checks |
| `core/rust/crates/environment-engine` | **MODIFY** | Added `cuda_version` (`nvcc`/`nvidia-smi`) and `runtime_compatibility` reporting |
| `core/rust/crates/ipc-server` | **MODIFY** | Added 14 config/tool/container/session/provenance/backup/restore/shutdown RPCs |
| `workloads/profiles/tool_profiles.yaml` | **REMOVE** | Deleted duplicate YAML; `tool_profiles.json` is single canonical source |
| `interfaces/python/{cuprum_api,cli}` & `google_drive_v3.py` | **MODIFY** | Added `"Anyone with the link — Editor"` guard (`allow_public_link`), CLI `drive sync` routed strictly via Rust |
| `registry-engine`, `resolver-engine`, `storage-manager`, `scheduler-engine`, `security-manager`, `execution-policy` | **KEEP** | Retained core behavior; extended `security-manager` bearer redaction |

## Schema Migration Safety

Before upgrading any existing `cuprum_state.sqlite` to a newer `CURRENT_SCHEMA_VERSION`, `migrations::apply_migrations()` copies the database file to `<db_dir>/backups/<stem>.pre_migration.<ts>.sqlite`, preserves all existing user tables untouched inside additive `CREATE TABLE IF NOT EXISTS` transactions, and records applied migration versions in `schema_migrations`.

## Architecture Decision Records (ADRs)

### ADR-001: Debian-Only Execution Plane
- **Decision**: Execute all tools, containers, registries, and `cuprumd` inside Debian 13 (WSL2 on Windows 11; directly on native Debian). Keep Windows Named Pipes optional only for host dev/tests.
- **Consequences**: Identical container recipes, rootless Podman semantics, and UDS `/run/cuprum/cuprum.sock` paths across platforms.

### ADR-002: Rust Owns Sessions, Config, Tool Digests & Provenance in SQLite
- **Decision**: Consolidate workspace config, tool installation digest tracking, sessions, activity events, provenance, and backup manifests in `cuprum_state.sqlite`.
- **Consequences**: State survives daemon restarts and prevents duplicate image builds or lost provenance.

### ADR-003: Single Canonical Workload Profile (`tool_profiles.json`)
- **Decision**: Remove `workloads/profiles/tool_profiles.yaml` and retain `tool_profiles.json` parsed identically by Rust and Python.
- **Consequences**: Zero unit or threshold drift between analyzer and policy engines.

### ADR-004: Demand-Driven Tool & Container Layer Reuse
- **Decision**: Query `tool_installations` + `podman images --digests` before running `buildah bud`, reusing verified digests automatically.
- **Consequences**: Fast startup and zero redundant container downloads or builds.

### ADR-005: Hardened Google Drive Public-Link Handling
- **Decision**: Block `"Anyone with the link — Editor"` folders by default, requiring explicit `--allow-public-link` / `allow_public_link=True` confirmation and warning output.
- **Consequences**: Builders are protected from accidentally trusting unauthenticated public writable links.

### ADR-006: Two-Pass Traversal-Safe Compressed Backups
- **Decision**: Validate archive SHA-256 and scan every tar header (`..`, absolute, symlinks, hardlinks, manifest hashes) in memory before writing restored files to any workspace root.
- **Consequences**: Safe cross-device recovery without zip/tar-slip or partial corruption.
