# Cuprum Architecture Audit Report (Agent 1)

## 1. Workspace Layout & Crate Inventory
- 18 member Rust crates under `core/rust/Cargo.toml:1-22` forming an acyclic DAG.
- Python package `cuprum-api` under `interfaces/python/` and service adapters under `adapters/`.

## 2. Verified Findings

### ARCH-001 (CRITICAL): Standalone Release Packaging & `repo_root` Gap
- **Files**: `distribution/common/package-release.sh:46-58`, `cuprum-core/src/lib.rs:223-244`, `environment-engine/src/lib.rs:8-12, 430-498`, `installer/systemd/cuprum-version-check.service:9-11`
- **Evidence**: Packaged releases bundle `cuprum`, `cuprumd`, `registry/`, and `installer/systemd/` only—excluding `.git`, `core/rust/Cargo.toml`, `adapters/`, `interfaces/python/`, and `environments/*/Containerfile`. `discover_workspace_info` requires `.git` + `core/rust/Cargo.toml`, `SubprocessPythonAdapter::discover` looks for `adapters/external_adapter.py`, and Buildah builds look for `environments/*/Containerfile`. Meanwhile `package-release.sh:57` copies `installer/systemd/cuprum-version-check.service` containing hardcoded `User=devgenius` and `CUPRUM_HOME=/mnt/d/cuprum`.

### ARCH-002 (HIGH): Split-Brain Tool Installation & Dual Registry
- **Files**: `cuprum-core/src/installer.rs:1-319` vs `tool-library/src/installation_resolver.rs:1-407`; `registry-engine/src/lib.rs` vs `tool-library/src/catalog.rs`; `ipc-server/src/lib.rs:325-349, 534-549, 1189-1283`; `cuprum-cli/src/lib.rs:289-329, 527-549`
- **Evidence**: Two competing install paths (`tool_install`/`tools install` vs `library_tool_install`/`tool install`). `installer.rs` updates `installed_tools` + `container_images` + `tool_installations`; `tool-library` updates only `tool_installations` + `tool_update_history`, causing `check_installation` RPC to report `installed: false` for tools installed via `cuprum tool install`. Additionally `tool-library/src/registry.rs:46-77` duplicates `migrations.rs` v1/v4 DDL, and `dependency_resolver.rs:56-105` implements a fallback catalog DFS without `system_libraries` or `validate_source_integrity`.

### ARCH-003 (HIGH): Broken Rust-Python `google_drive` / `google_oauth` Wiring & Remaining Local State in Python
- **Files**: `adapters/external_adapter.py:171, 191, 250-253`; `interfaces/python/cuprum_api/drive_adapter.py:345-445, 730-753, 866-1054`; `interfaces/python/cuprum_api/authentication.py:172-176`; `cuprum-core/src/lib.rs:919-953`
- **Evidence**:
  - `external_adapter.py:171` calls `flow.refresh_access_token(tok.refresh_token, existing=tok)` causing `TypeError` (signature accepts `bundle: OAuthTokenBundle`).
  - `external_adapter.py:191` constructs stateless `DriveAdapter` (`config_path=None`), so `google_drive.sync_bidirectional` always fails at `drive_adapter.py:753` (`Folder-scoped backend requires connect_folder() before syncing`).
  - `cuprum-core/src/lib.rs:919-953` only persists `sync_bidirectional` summaries and drops `google_oauth.authenticate` and `google_drive.validate_folder` / `initialize_folder` state from `drive_store` SQLite.
  - `drive_adapter.py` reads/writes local `drive.yaml`, legacy sync snapshots, and `.remote_conflict.*` files; `authentication.py` hardcodes `D:\Electronics\secrets`.

### ARCH-004 (MEDIUM): Silent In-Memory SQLite Fallback & Config Precedence Trap
- **Files**: `ipc-server/src/main.rs:9-51`; `cuprum-core/src/lib.rs:212-218`; `cuprum-core/src/config.rs:47-79`
- **Evidence**: When `CUPRUM_SQLITE_PATH` is unset and `ws_root/registry` does not yet exist, `cuprumd` passes `None` (`open_in_memory()`), silently discarding all persisted state upon daemon exit. Once saved in `cuprum_state.sqlite`, `WorkspaceLayoutConfig::load_from_sqlite` overrides subsequent `CUPRUM_WORKSPACE_ROOT` environment variables.

### ARCH-005 (MEDIUM): Dual Installer/Storage Config Drift & Broken `storage.conf.template` Substitution
- **Files**: `adapters/podman/storage.conf.template:7-8`; `container-manager/src/lib.rs:558-559`; `installer/provision-debian13.sh:109-110`; `distribution/linux/install.sh:271-280`
- **Evidence**: `storage.conf.template` defines `graphroot = "/var/lib/containers/storage"` while `render_storage_conf` and `provision-debian13.sh` run string replacement for `"/mnt/d/Electronics"`, leaving `graphroot` unchanged. `installer/` writes `/etc/containers/storage.conf` and unused `/etc/cuprum/cuprum.yaml`, whereas `distribution/linux/install.sh` writes `~/.config/containers/storage.conf` (`containers/storage`) and `config/installation.yaml`.

### ARCH-006 (MEDIUM): Proprietary Buildah Guard Bypass & `prepare_environment` CWD Bug
- **Files**: `ipc-server/src/lib.rs:360-393, 556-559`; `container-manager/src/lib.rs:391-409`
- **Evidence**: `container_build` calls `build_image_with_buildah` directly without enforcing `proprietary_restrictions`; `prepare_environment` passes `Path::new(".")` instead of `guard.repo_root`. Also `ipc-server` directly mutates `guard.drive_store` and `guard.scheduler`, bypassing `CuprumEngine` activity logging.

### ARCH-007 (LOW): Dead `adapters/podman/__init__.py` & Heavy `cuprum-cli` Dependency Graph
- **Files**: `adapters/podman/__init__.py:3-8`; `core/rust/crates/cuprum-cli/Cargo.toml:12`
- **Evidence**: `adapters/podman/__init__.py` imports deleted `.podman_adapter` (`ModuleNotFoundError`); `cuprum-cli` links `cuprum-core` (plus `rusqlite`, `ureq`, `tar`) in non-test builds solely for `#[cfg(test)]`.
