# Specification: Strict Rust Core / Python External API Adapter Separation

## 1. Objective

Supersede conflicting Rust/Python boundary definitions so **Rust is the sole authoritative execution, CLI, and control plane** for every local OS, filesystem, container, tool, hardware, project, SQLite, session, backup, and compute policy operation, while **Python is strictly confined to external Google OAuth, Google Drive, and Google Colab API adapters** invoked by Rust over a versioned JSON protocol.

## 2. Architectural Audit & Boundary Violations in Current Repo

| Current Location | Violation Against New Rule | Required Resolution |
|---|---|---|
| `interfaces/python/cli/main.py` & `pyproject.toml` `[project.scripts]` | Python owns the primary `cuprum` CLI entry point (`cli.main`) and `launcher/cuprum.ps1` invokes Python CLI | Create Rust `cuprum` CLI crate (`core/rust/crates/cuprum-cli`), install `/usr/local/bin/cuprum`, update `launcher/cuprum.ps1` and `provision-debian13.sh`, remove Python CLI ownership |
| `interfaces/python/cuprum_api/diagnostics.py`, `workspace.py` | Python probes OS/WSL/Python/`uv`/disk and discovers repo workspace | Move host diagnostics & workspace discovery completely into Rust (`environment-engine`, `cuprum-core`, `cuprum-cli`); retire local probing from Python |
| `adapters/podman/podman_adapter.py` | Python runs `podman`/`buildah` commands and renders `/etc/containers/storage.conf` | Retire Python Podman adapter; Rust `container-manager` already owns Podman/Buildah/Skopeo and adds `render_storage_conf()` |
| `interfaces/python/cuprum_api/sync_db.py` | Python maintains its own independent SQLite database (`drive_sync.sqlite`) for Drive file-ID mappings & checkpoints | Move `drive_sync_entries` & `drive_sync_checkpoints` tables into Rust `DriveControlStore` (`cuprum_drive.sqlite`); delete `sync_db.py` |
| `workloads/analyzers/footprint_analyzer.py` | Python independently scans project directories (`rglob`) and computes workload estimates | Move directory size measurement and authoritative footprint estimation 100% into Rust `workload-analyzer`; retire independent Python estimation |
| `interfaces/python/cuprum_api/{registry_client,router_client,job_client,storage_client,client}.py` | Python validates/caches/mutates local registry metadata, runs confirmation prompt loop, and orchestrates Colab/Drive jobs directly | Rust CLI + `cuprum-core` owns routing confirmation, local project/registry/storage/job state; Python shrinks strictly to the external service adapter worker |
| `adapters/google-drive/` & `adapters/google-colab/` | Called directly by Python without Rust initiating the external RPC | Introduce Rust -> Python External Adapter Bridge (`external-adapter` module in Rust + `adapters/external_adapter.py` JSON worker): Rust validates -> checks policy -> builds request -> calls Python adapter -> validates response -> enforces Rust retry policy -> persists state/events |
| `installer/configure-wsl.ps1`, `installer/provision-debian13.sh` | Provisioning/dependency steps lack Rust orchestration | Add Rust WSL2/Debian orchestration & project management (`projects.rs`, `provision.rs`) using safe `Command::new` arg arrays |

## 3. Functional Requirements

1. **Authoritative Rust CLI (`cuprum-cli`)**:
   - Compiled Rust binary `cuprum` handling all subcommands (`health`, `doctor`, `env`, `storage`, `category`, `query`, `resolve`, `analyze`, `route`, `run`, `cancel`, `config`, `tools`, `containers`, `projects`, `session`, `backup`, `restore`, `shutdown`, `provision`, `drive`, `colab`).
   - Interactive compute routing prompt (`"Where do you want to run this simulation?"`) implemented in Rust CLI + `execution-policy`.
2. **Rust Complete Local Ownership**:
   - `environment-engine`: Full host diagnostics (OS/Debian version, WSL2 status & distros, Podman/Buildah/Skopeo, Git, Python/WindowsApps detection, `uv.toml` parsing via `toml`, CUDA, real disk capacity).
   - `cuprum-core::projects`: Persistent SQLite `projects` + project-tool association (`CURRENT_SCHEMA_VERSION = 3` with pre-migration backup).
   - `cuprum-core::provision`: Safe Rust orchestrator for Debian dependency checks (`podman`, `buildah`, `skopeo`, `uidmap`, `passt`, `sqlite3`) and non-destructive WSL2 Debian checks/launch via `Command::new` arg arrays.
   - `container-manager`: Adds `render_storage_conf()` replacing `adapters/podman/podman_adapter.py`.
   - `workload-analyzer`: Adds safe `measure_directory_bytes()` replacing Python `footprint_analyzer.py` local disk scan.
   - `cuprum-core::drive`: Incorporates `drive_sync_entries` & `drive_sync_checkpoints` directly into Rust SQLite (`cuprum_drive.sqlite`), replacing `sync_db.py`.
3. **Rust -> Python Versioned JSON External Adapter Protocol**:
   - Versioned JSON protocol (`"protocol_version": "1.0"`) over isolated subprocess stdio / dedicated socket (`adapters/external_adapter.py`).
   - 8-step lifecycle in Rust: request validation -> policy/auth check -> construct request -> invoke Python adapter with explicit timeout -> validate JSON response -> Rust retry policy (idempotent only; never blind-retry non-idempotent Colab execution!) -> persist SQLite state -> record redacted `activity_events`.
   - Zero OAuth access/refresh tokens logged in Rust events or exposed in IPC logs.
   - Graceful offline degradation: Rust works 100% locally when Python external adapter is missing or fails, returning structured `EXTERNAL_ADAPTER_UNAVAILABLE` only for Google Drive/Colab commands.
4. **Python Stripped to Pure External API Adapter**:
   - Permitted modules only: `adapters/external_adapter.py`, `adapters/google-drive/google_drive_v3.py`, `adapters/google-colab/colab_cli_adapter.py`, and stateless Python helpers under `interfaces/python/cuprum_external/` (or pared-down `cuprum_api` strictly exposing `authentication`, `drive_adapter`, `colab_adapter`, `serialization` — zero local OS/Podman/SQLite/registry/workload/CLI code).

## 4. Non-Functional & Security Guarantees

- No shell string concatenation (`sh -c` with untrusted inputs disallowed).
- Python adapter launched with least-privilege env and no arbitrary system-management authority.
- Existing SQLite databases backed up before migrating to schema v3 (`projects` table).
- Zero fabricated live Google Drive or Colab results in tests; offline mocks allowed for unit/contract tests, skipped cleanly when live credentials absent.
