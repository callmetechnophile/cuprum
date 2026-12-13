# Cuprum Architecture Audit Report

**Audit Verdict**: The high-level Rust workspace forms a clean acyclic crate graph and separates `version-discovery-engine` cleanly from `container-manager`. However, standalone release packaging, runtime job execution, Google OAuth/Drive/Colab IPC wiring, and tool-installation state persistence contain severe architectural breaks (`ARCH-001` through `ARCH-007`).

---

## 1. System Component Architecture

```mermaid
flowchart TD
    WinHost["Windows 11 Host (WSL2 Launcher / PowerShell Bootstrap)"] -->|"wsl.exe -d Debian"| Cli["cuprum CLI (Rust)"]
    LinuxUser["Debian 13 Shell / systemd"] --> Cli
    Cli -->|"Unix Socket /run/cuprum/cuprum.sock"| Ipc["cuprumd (ipc-server)"]
    Cli -->|"Named Pipe (Windows Dev Test)"| Ipc
    Ipc -->|"tokio::sync::Mutex Lock"| Core["cuprum-core (Authoritative Engine)"]
    Core --> SQLite["SQLite State Store (cuprum_state.sqlite)"]
    Core --> ToolLib["tool-library & version-discovery-engine"]
    Core --> ContMgr["container-manager (Podman / Buildah)"]
    Core --> EnvEng["environment-engine (Host / GPU / WSL Probe)"]
    Core --> PyBridge["SubprocessPythonAdapter (JSON stdin/stdout)"]
    PyBridge --> ExtPy["adapters/external_adapter.py"]
    ExtPy --> OAuth["cuprum_api.authentication & google_drive_v3"]
    ExtPy --> Colab["cuprum_api.colab_adapter / colab_cli_adapter"]
    OAuth -->|"HTTPS OAuth2 & Drive v3"| GoogleDrive["Google Drive API"]
    Colab -->|"colab CLI"| GoogleColab["Google Colab Runtime"]
```

---

## 2. Rust Workspace Dependency Graph

All 18 crates in [Cargo.toml](file:///d:/cuprum/core/rust/Cargo.toml#L1-L22) compile cleanly with zero circular dependencies, though `cuprum-cli` links `cuprum-core` (and transitive `rusqlite`, `ureq`, `tar`) in non-test builds strictly for unit-test helpers (`ARCH-007`).

```mermaid
flowchart LR
    cli["cuprum-cli"] --> core["cuprum-core"]
    ipc["ipc-server"] --> core
    ipc --> env["environment-engine"]
    ipc --> tl["tool-library"]
    ipc --> cm["container-manager"]
    core --> cm
    core --> reg["registry-engine"]
    core --> res["resolver-engine"]
    core --> env
    core --> wa["workload-analyzer"]
    core --> ep["execution-policy"]
    core --> sch["scheduler-engine"]
    core --> rm["result-manager"]
    core --> sm["storage-manager"]
    core --> sec["security-manager"]
    core --> tel["telemetry-engine"]
    core --> colab["colab-manager"]
    core --> tm["transfer-manager"]
    tl --> vde["version-discovery-engine"]
    tl --> reg
    tl --> cm
    tl --> sm
```

---

## 3. Verified Architectural Findings

### ARCH-001 (Critical): Standalone Release Packaging & `repo_root` Gap
- **Affected Files**: [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh#L46-L58), [lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L223-L244), [environment-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/environment-engine/src/lib.rs#L430-L498), [cuprum-version-check.service](file:///d:/cuprum/installer/systemd/cuprum-version-check.service#L9-L11)
- **Root Cause**: Packaged release archives include only `cuprum`, `cuprumd`, `registry/`, and `installer/systemd/`. They omit `.git`, `core/rust/Cargo.toml`, `adapters/`, `interfaces/python/`, and `environments/*/Containerfile`.
- **Impact**: `discover_workspace_info` fails workspace validation without `.git` + `Cargo.toml`, `SubprocessPythonAdapter::discover` fails finding `adapters/external_adapter.py`, and Buildah builds cannot find `Containerfile`s in standalone user installs. Simultaneously, `package-release.sh:57` ships `installer/systemd/cuprum-version-check.service` containing hardcoded `User=devgenius` and `CUPRUM_HOME=/mnt/d/cuprum`.

### ARCH-002 (High): Split-Brain Tool Installation & Dual Registry State
- **Affected Files**: [installer.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/installer.rs#L1-L319), [installation_resolver.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/installation_resolver.rs#L1-L407), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L325-L349), [tool-library/src/registry.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/registry.rs#L46-L77)
- **Root Cause**: Two separate installers and SQLite schemas coexist: `tool_install` writes `installed_tools` + `container_images` + `tool_installations`, while `library_tool_install` writes only `tool_installations` + `tool_update_history`. `tool-library/src/registry.rs` duplicates `migrations.rs` v1/v4 DDL, and `dependency_resolver.rs` duplicates catalog DFS resolution without `system_libraries` or `validate_source_integrity`.
- **Impact**: Installing via `cuprum tool install <tool>` leaves `check_installation` RPC returning `installed: false`.

### ARCH-003 (High): Broken Rust-Python Google Drive/OAuth/Colab Wiring
- **Affected Files**: [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L171-L264), [drive_adapter.py](file:///d:/cuprum/interfaces/python/cuprum_api/drive_adapter.py#L345-L753), [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L919-L953)
- **Root Cause**: `external_adapter.py:171` calls `refresh_access_token` with mismatched arguments (`TypeError`); `external_adapter.py:191` creates a stateless `DriveAdapter(config_path=None)`, causing `sync_bidirectional` to always fail (`Folder-scoped backend requires connect_folder()`); Rust persists only `sync_bidirectional` summaries and ignores `google_oauth.authenticate` / `validate_folder` / `initialize_folder` updates for `drive_store`.

### ARCH-004 (Medium): Silent In-Memory SQLite Fallback & Precedence Trap
- **Affected Files**: [ipc-server/src/main.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/main.rs#L9-L51), [config.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/config.rs#L47-L79)
- **Root Cause**: When `CUPRUM_SQLITE_PATH` is unset and `ws_root/registry` does not yet exist, `cuprumd` falls back silently to `open_in_memory()`, losing all state on restart. Conversely, once saved in SQLite, `WorkspaceLayoutConfig::load_from_sqlite` overrides subsequent `CUPRUM_WORKSPACE_ROOT` environment variables.

### ARCH-005 (Medium): Dual Installer Config Drift & Broken `storage.conf.template` Substitution
- **Affected Files**: [storage.conf.template](file:///d:/cuprum/adapters/podman/storage.conf.template#L7-L8), [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs#L558-L559), [provision-debian13.sh](file:///d:/cuprum/installer/provision-debian13.sh#L109-L110), [install.sh](file:///d:/cuprum/distribution/linux/install.sh#L271-L280)
- **Root Cause**: `storage.conf.template` contains `graphroot = "/var/lib/containers/storage"`, but string replacement searches for `"/mnt/d/Electronics"`, leaving `graphroot` untouched. Legacy `installer/` and newer `distribution/` scripts write conflicting config files (`/etc/cuprum/cuprum.yaml` vs `config/installation.yaml`; `/etc/containers/storage.conf` vs `~/.config/containers/storage.conf`).

### ARCH-006 (Medium): Proprietary Buildah Guard Bypass & `prepare_environment` CWD Bug
- **Affected Files**: [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L360-L393), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L556-L559)
- **Root Cause**: `container_build` invokes Buildah without verifying `proprietary_restrictions`; `prepare_environment` passes `Path::new(".")` rather than `guard.repo_root`; `ipc-server` directly mutates `drive_store` and `scheduler` bypassing `CuprumEngine` activity logging.

### ARCH-007 (Low): Broken `adapters/podman/__init__.py` & Heavy `cuprum-cli` Crate Coupling
- **Affected Files**: [adapters/podman/__init__.py](file:///d:/cuprum/adapters/podman/__init__.py#L3-L8), [cuprum-cli/Cargo.toml](file:///d:/cuprum/core/rust/crates/cuprum-cli/Cargo.toml#L12)
- **Root Cause**: `adapters/podman/__init__.py` imports deleted `.podman_adapter`, causing immediate `ModuleNotFoundError`; `cuprum-cli` links `cuprum-core` in `[dependencies]` solely for `#[cfg(test)]`.

---

## 4. Rust-Python Interaction Sequence

```mermaid
sequenceDiagram
    participant CLI as cuprum CLI / User
    participant IPC as cuprumd (ipc-server)
    participant Core as CuprumEngine (cuprum-core)
    participant Py as external_adapter.py
    participant API as Google Drive / Colab

    CLI->>IPC: JSON RPC ("google_sync_now" / "google_colab.authenticate")
    IPC->>Core: Acquire MutexGuard & Check Allowlist
    alt Blocked Operation (e.g. google_colab.authenticate)
        Core-->>IPC: SECURITY_ERROR (Allowlist rejection)
        IPC-->>CLI: Error Response
    else Allowed External Operation (e.g. adapter_external_op)
        Core->>Core: Ensure no secret keys in IPC payload
        Core->>Py: Spawn subprocess + JSON on stdin
        Note over Core,Py: BUG D-01: Pipes buffered until process exit (>64KB deadlocks)
        Py->>API: Execute OAuth / Drive / Colab call
        API-->>Py: HTTPS / CLI Response
        Py-->>Core: Structured JSON on stdout
        Note over Core: BUG ARCH-003: Only sync_bidirectional persisted to drive_store
        Core->>Core: Persist state to SQLite
        Core-->>IPC: Redacted RPC Result
        IPC-->>CLI: JSON Response
    end
```
