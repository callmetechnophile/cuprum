# Cuprum Master Architecture Audit & Target Redesign Blueprint

**Track ID:** `architecture-redesign_20261213`  
**Status:** Pre-Implementation Deliverable (Awaiting Review)

---

## 1. Existing Architecture Audit & 2. Gap Analysis

| Area | Classification | Observed Current State | Architectural Gap / Action |
|---|---|---|---|
| **Bootstrap** (`installer/*`, `launcher/cuprum.ps1`) | **REDESIGN** | `install.ps1` + `configure-wsl.ps1` assume Windows + WSL2 + fixed `D:\Electronics`/`D:\Packages` defaults; `provision-debian13.sh` assumes `/mnt/d` paths and lacks native Debian detection/skip-WSL path. | Support native Debian (skip WSL) OR Windows 11 WSL2 (non-destructive reuse, verified tarball import via explicit flag only, `wsl --manage` relocation); accept independent user workspace/project/results roots. |
| **Rust Core** (`cuprum-core`, 15 crates) | **MODIFY** | Strong crate split, good `Result<T, CoreError>` types; however lacks `configuration-manager`, `session-manager`, `backup-manager`, `restore-manager`, `installation-manager`, and holds `ExecutionProvenance` + `TelemetryLog` in memory. | Add persistent SQLite-backed session/event/provenance/backup/install stores; enforce acyclic layer dependency DAG and clean shutdown flush. |
| **Python API & CLI** (`interfaces/python/*`) | **MODIFY** | `CuprumClient` + `cli/main.py` orchestrate through Rust IPC cleanly for jobs and Drive, though CLI still parses `files` via direct `drive.sync_now()` branch and runs both on Windows and Debian. | Make Debian CLI the single execution path (Windows `cuprum.ps1` forwards to Debian `cuprum`); remove bypass fallback paths. |
| **IPC** (`ipc-server`, `ipc.py`) | **MODIFY** | Versioned `1.0` JSON NDJSON exists (`process_request_json` + `process_request_stream`), **plus** a dual Windows Named Pipe (`\\.\pipe\cuprum-ipc`) implementation. `start_job` emits static event array instead of async streaming; `cancel_job` does not kill live spawned child PIDs; lacks tool install, session, backup, restore, and shutdown RPCs. | Standardize on Debian UDS (`/run/cuprum/cuprum.sock`), deprecate/remove dual Windows daemon runtime, stream real child-process events asynchronously, add process-tree cancellation by PID, add graceful daemon shutdown flush, and expose all missing RPCs. |
| **Registry** (`registry-engine`, `registry/data/*`) | **MODIFY** | 138 tools, 11 categories, SQLite `categories`/`tools`/`installed_tools`, forbids ANSYS/COMSOL, validation schema Draft 2020-12. Missing `approved_version`, `image_digest`, `install_state`, `update_state`, `installation_source`, `project_associations`, and schema versioning (`schema_migrations`). Note `138` tool versions & sizes remain unverified `null`. | Add `tool_installations` & `container_images` SQLite tables + `schema_migrations`; retain `electronics-tools.json` + strict anti-fabrication rules. |
| **Container Manager** (`container-manager`) | **MODIFY** | Real `std::process::Command` subprocess execution, timeout kill, rootless defaults, Containerfile check, proprietary block. Missing image digest tracking (`@sha256:`), `podman images`/`skopeo inspect` caching, explicit USB/JTAG/GPU device policy prompts, and persistent volume mount validation. | Add `image-manager` & `skopeo` inspection, digest-based reuse, strict device/volume allowlist (`validate_relative_path` + host bind approval). |
| **Tool Installer** *(absent)* | **ADD** | `prepare_environment` only resolves the category `Containerfile` path without querying SQLite installed state, checking `podman images`, comparing digests, or running Buildah/Skopeo/apt/pip installers. | Add `installation-manager` & `update-manager` implementing: Query SQLite → Inspect local Podman images → Compare version/digest → Reuse or Build/Pull on demand. |
| **Workload Analyzer** (`workload-analyzer`, `workloads/*`) | **MODIFY** | Canonical `tool_profiles.json` formulas shared between Rust & Python, separating RAM/disk/transfer with `Confidence` and `unknown`. **Duplication defect:** stale `workloads/profiles/tool_profiles.yaml` still exists alongside `tool_profiles.json`. | **REMOVE** duplicate `tool_profiles.yaml`; keep `tool_profiles.json` as sole canonical profile source; extend Rust analyzer for CUDA version & runtime compatibility matrix. |
| **Compute Router** (`execution-policy`, `colab-manager`, `scheduler-engine`) | **KEEP / MODIFY** | Excellent foundation: mandatory confirmation, no silent fallback, 12-state SQLite `cuprum_jobs.sqlite`, hybrid DAG validation, official `google-colab-cli 0.8.1` adapter. | Minor **MODIFY**: bind every job to active `session_id` and persist `ExecutionProvenance` (with container digest & Podman version) to SQLite instead of `HashMap`. |
| **Google Drive** (`cuprum-core/src/drive.rs`, `authentication.py`, `google_drive_v3.py`, `drive_adapter.py`) | **KEEP / MODIFY** | Strong foundation: 12 Rust RPCs in `cuprum_drive.sqlite`, PKCE loopback, DPAPI + WSL2 DPAPI bridge, `/drive/v3/about` email identity, Google Picker flow, media `PATCH` zero-duplicate updates, `keep_both` conflict resolution. | Minor **MODIFY**: handle `"Anyone with the link — Editor"` URLs explicitly with a mandatory security warning + managed-ID allowlist, and force CLI `sync` paths strictly through Rust `google_sync_now`. |
| **Storage Manager** (`storage-manager`) | **MODIFY** | Enforces 50 GB (40/45/50 thresholds) cache budget & refuses auto-deleting user projects. Missing explicit tracking of user-configured `Cuprum/{bin,registry,containers,projects,metadata,backups,cache,logs,results}` roots and VHDX growth measurement. | Add configurable workspace layout manager (`workspace-manager`) decoupling workspace, projects, and results paths. |
| **Session Manager & Event Journal** (`telemetry-engine`, `result-manager`) | **ADD / REDESIGN** | `TelemetryLog` is an in-memory `Vec` and `provenance_records` is an in-memory `HashMap`. Everything vanishes on restart! | **REDESIGN** into SQLite-backed `session-manager` & `event-journal` recording device/Debian/container/tool/activity/provenance events transactionally. |
| **Backup & Restore Manager** *(absent)* | **ADD** | No backup compression, no session manifest archive, no continuous checkpoints, no SQLite pre-migration snapshot, no cross-device restore extraction validation. | Add `backup-manager`, `archive-engine` (`tar.gz`/`tar.zst` + SHA-256), `manifest-manager`, `restore-manager`, and `integrity-validator`. |
| **Security** (`security-manager`, `authentication.py`) | **KEEP** | Token field IPC rejection, `redact_secrets`, relative path traversal rejection, DPAPI + WSL2 bridge, cross-account folder isolation, privilege check. | Extend archive path-traversal checks inside `restore-manager` (`reject ..`, symlinks escaping workspace). |
| **Testing** (`cargo test`, `pytest`) | **MODIFY** | Good unit/IPC/Drive/Podman/UDS coverage on Windows + Debian (`23` Rust, `49` Debian Python), but lacks migration tests, backup/restore corruption & cross-device tests, demand-driven tool reuse/update tests, and real cancellation PID tests. | Expand per Section 8 test matrix; keep `SKIPPED` strictly separate from `PASS`. |

---

## 3. Target Component Architecture & 4. Component Dependency Graph

```mermaid
flowchart TD
    L1["Layer 1: Bootstrap & Provisioner (install.ps1 / configure-wsl.ps1 / provision-debian13.sh)"] --> L2
    PY["Python Interface Layer (CLI / OAuth Browser / Drive REST / Colab CLI)"] -->|Debian UDS JSON 1.0/1.1| IPC["ipc-server (cuprumd)"]
    IPC --> CORE["Layer 2: cuprum-core + config-manager + security-manager"]
    CORE --> REG["Layer 3: registry-engine + installation-manager"]
    CORE --> CONT["Layer 4: container-manager (Podman/Buildah/Skopeo)"]
    CORE --> HW["Layer 5: environment-engine + workload-analyzer + execution-policy"]
    CORE --> ORCH["Layer 6: scheduler-engine + transfer-manager + result-manager"]
    CORE --> DRV["Layer 7: drive-controller (12 RPCs metadata & policy)"]
    CORE --> SESS["Layer 8: session-manager + event-journal + storage-manager"]
    CORE --> BKP["Layer 9: backup-manager + restore-manager"]
    REG --> CONT
    HW --> CONT
    ORCH --> HW
    ORCH --> SESS
    BKP --> SESS
    BKP --> DRV
```

*(Dependency rule: strict downward DAG inside Rust core; no crate imports `ipc-server` or Python; Python never calls Podman, SQLite registries, or Drive sync policy outside Rust control.)*

---

## 5. Architecture & Data-Flow Diagrams (All 9 Required Flows)

### 5.1 System Context & 5.2 Component Architecture
See Layer diagram above; external actors are **Builder (CLI/Browser)**, **Debian 13 Host (Native or WSL2)**, **Google Identity + Drive API v3 + Picker**, **Google Colab CLI/Runtime**, and **OCI Registries (Docker/GHCR)**.

### 5.3 Debian Bootstrap Flow (Native Debian vs. Windows 11 WSL2)
```mermaid
flowchart TD
    Start["Start Bootstrap"] --> CheckOS{"Host OS?"}
    CheckOS -->|Native Debian| CheckDebVer["Verify /etc/os-release Debian 13+"]
    CheckOS -->|Windows 11| CheckWSL{"WSL2 & Debian distro present?"}
    CheckWSL -->|Yes - Compatible| Reuse["Reuse existing Debian distro (NEVER overwrite)"]
    CheckWSL -->|No| AskWSL["Request explicit admin approval + rootfs tarball path"]
    AskWSL --> ImportWSL["wsl --import Debian <user_wsl_dir> <tarball> --version 2"]
    Reuse --> Provision
    ImportWSL --> Provision
    CheckDebVer --> Provision["Run provision-debian13.sh (systemd, podman, buildah, skopeo, sqlite3, python venv, cuprumd)"]
    Provision --> Paths["Configure user workspace/projects/results paths in SQLite + YAML"]
```

### 5.4 Demand-Driven Tool Installation & Reuse
```mermaid
flowchart TD
    Req["User requests tool workload"] --> QReg["Query SQLite registry + installed_tools"]
    QReg --> QPod["Inspect local Podman images & @sha256 digest"]
    QPod --> Cmp{"Installed version & digest match approved spec?"}
    Cmp -->|Yes| Reuse["Reuse existing image & tool record (0 network pull)"]
    Cmp -->|No / Missing| Plan["Resolve dependencies cleanly via resolver-engine"]
    Plan --> Build["Buildah / Skopeo pull/build category/tool layer"]
    Build --> Verify["Run verification_command + record version & digest in SQLite"]
```

### 5.5 Container Lifecycle
```mermaid
sequenceDiagram
    participant C as cuprum-core
    participant CM as container-manager
    participant P as Rootless Podman
    C->>CM: plan_podman_run(tool, mounts, limits, hardware_grants)
    CM->>CM: Validate no host secret leaks & reject unapproved privileged/USB/GPU
    CM->>P: spawn(podman run --rm --memory ... --cpus ... -v project:/workspace)
    P-->>C: PID + live stdout/stderr stream chunks
    C->>C: Record container_id, image@sha256, exit_code, resource usage in SQLite
```

### 5.6 Hardware-Aware Workload Routing
```mermaid
flowchart TD
    In["WorkloadMetadata + project path"] --> Prof["Load canonical workloads/profiles/tool_profiles.json"]
    Prof --> HW["Inspect Debian CPU, RAM, Disk, CUDA/GPU"]
    Prof --> Colab["Read cached Colab capabilities"]
    HW & Colab --> Pol["Execution Policy evaluates compatible modes + confidence/units"]
    Pol --> Prompt["Present options + recommendation; wait for explicit user confirmation"]
    Prompt -->|Confirmed Local/Colab/Hybrid| Run["Scheduler executes (zero silent fallback)"]
```

### 5.7 Google Drive Auth & Sync
```mermaid
sequenceDiagram
    participant U as Builder
    participant PY as Python OAuth/Drive Adapter
    participant W as Windows DPAPI / WSL2 Bridge
    participant RS as Rust DriveControlStore
    participant GD as Google Drive API v3
    U->>PY: cuprum drive auth
    PY->>RS: google_auth_start
    U->>GD: Browser consent (PKCE S256 + drive.file)
    GD-->>PY: Auth code -> access + refresh tokens
    PY->>GD: GET /drive/v3/about?fields=user(emailAddress)
    PY->>W: Store encrypted tokens (DPAPI)
    PY->>RS: google_auth_complete(email, backend) [NO TOKENS]
    U->>PY: Picker OR Folder URL (+ Anyone-with-link warning check)
    PY->>RS: google_select/validate/initialize_folder
    PY->>GD: Media PATCH by file_id + paged folder queries
    PY->>RS: google_sync_now(counts, conflicts)
```

### 5.8 Session Backup & 5.9 Cross-Device Restore
```mermaid
flowchart LR
    Stop["Clean shutdown / checkpoint"] --> Flush["Flush SQLite jobs, events, provenance"]
    Flush --> Manifest["Generate versioned JSON session manifest (+ optional YAML)"]
    Manifest --> Tar["Compress tar.gz / tar.zst backup + compute SHA-256"]
    Tar --> Drive["Optional Google Drive backup upload + remote SHA-256 verify"]
    Drive --> NewHost["New Debian Workstation"]
    NewHost --> Fetch["Download / locate backup archive + verify SHA-256"]
    Fetch --> Extract["Safe extract (reject traversal/symlink escape)"]
    Extract --> Rebind["Remap paths to new user workspace_root + migrate SQLite"]
```

---

## 6. Rust / Python Responsibility Matrix

| Concern | Rust (`cuprumd`) | Python (`cuprum_api` / `cli`) |
|---|---|---|
| Platform config & user paths (`workspace_root`, `projects_root`, `results_root`) | **Owns** SQLite + validation | Reads/displays via IPC; passes CLI flags |
| Tool registry, installed versions, image digests | **Owns** SQLite source of truth | Queries via IPC; exports JSON/YAML |
| Tool install/update, Podman/Buildah/Skopeo subprocesses | **Owns** execution, timeouts, PIDs, digests | Never invokes `podman`/`buildah` directly |
| Hardware detection & canonical footprint analysis | **Owns** `tool_profiles.json` math & routing | Displays estimates; reference test helper only |
| Job scheduling, confirmation policy, provenance, sessions, events | **Owns** state machine & SQLite persistence | Prompts builder for confirmation |
| Backups, archives, SHA-256 manifests, safe restore | **Owns** archive creation, validation & DB migration | Progress display |
| Google OAuth2 browser PKCE, DPAPI bridge, Drive REST, Colab CLI | **Owns** account/folder/sync policy & audit SQLite | Executes browser loops, OS DPAPI calls, HTTP calls; **never passes raw tokens to Rust** |

---

## 7. IPC Protocol Redesign (`1.0` -> `1.1` Backwards-Compatible)

- **Transport:** Unix Domain Socket `/run/cuprum/cuprum.sock` inside Debian (`0o660`, user/group scoped). Windows Named Pipe kept solely under `#[cfg(feature = "legacy-windows-dev")]` during migration.
- **Wire Envelope:** Add `session_id` (optional), monotonic `sequence` on streamed events (`response` → 0..N `progress`/`stdout`/`stderr` → `complete`/`error`), server-side active child PID map (`HashMap<Uuid, Arc<AtomicBool> / Child>`), genuine `cancel_job` signal (`SIGTERM`→`SIGKILL`), and `system_shutdown` flush RPC.
- **Additional Required RPCs:** `config_get`, `config_set`, `tool_inspect_local`, `tool_install`, `tool_update`, `container_list`, `container_build`, `session_start`, `session_status`, `session_events`, `backup_create`, `backup_list`, `restore_archive`, `system_shutdown` (plus existing registry, workload, execution, storage, and all 12 `google_*` RPCs).

---

## 8. Database & Schema Redesign (`cuprum_state.sqlite`)

Consolidate multi-file ad-hoc SQLite files (`cuprum_jobs.sqlite`, `cuprum_drive.sqlite`, registry DB) carefully via versioned migrations into structured schema groups backed by `schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT, checksum TEXT)`:

1. `system_config (key TEXT PRIMARY KEY, value_json TEXT, updated_at TEXT)`
2. `tools`, `categories`, `tool_installations (tool_id PRIMARY KEY, installed_version, approved_version, container_image, image_digest, installation_source, install_state, update_state, verified_at)`
3. `container_images (image_name, tag, digest PRIMARY KEY, podman_version, size_bytes, built_at)`
4. `sessions (session_id PRIMARY KEY, hostname, debian_release, architecture, timezone, account_email, started_at, ended_at, clean_shutdown INTEGER)`
5. `activity_events (event_id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, level TEXT, component TEXT, event_type TEXT, message TEXT, payload_json TEXT, created_at TEXT)`
6. `jobs` & `job_provenance (job_id PRIMARY KEY, session_id, tool_id, tool_version, image_digest, podman_version, dependencies_json, execution_config_json, hardware_json, inputs_json, outputs_json, completed_at)`
7. `backups (backup_id PRIMARY KEY, session_id, archive_path, archive_sha256, manifest_json, drive_file_id, verified INTEGER, created_at)` & `restore_history`
8. Existing `drive_pending_sessions`, `drive_accounts`, `drive_folders`, `drive_sync_history`, `drive_conflicts`.

---

## 9. Google Drive Security Model

- Default: Google OAuth 2.0 PKCE + `https://www.googleapis.com/auth/drive.file` + `LocalGooglePickerFlow`.
- If a builder pastes a manual URL (`Option B`), validate URL format, check `trashed == false`, verify real API access (`get_folder_metadata` + `list_folder_children`), and explicitly diagnose `drive.file` visibility constraints.
- **Public `"Anyone with the link — Editor"` URLs:** Detected via Drive permissions/unauthenticated check -> emit an **explicit security warning** ("Public edit links expose folder contents to anyone with the URL; prefer private folder + Google Picker"), require explicit user acknowledgement (`allow_public_link=True`), track strict managed-file allowlists (`appProperties.cuprum_managed == "true"` + SQLite `drive_file_id`), and never touch unrelated children.

---

## 10–13. Deployment, Container/Tool Lifecycle, Compute & Session/Backup Architecture

- **Debian Deployment:** Single installation codebase; `provision-debian13.sh` checks `grep -qi microsoft /proc/version` to distinguish WSL2 vs native Debian 13 and creates user-chosen directories (`bin/`, `registry/`, `containers/`, `projects/`, `metadata/{sessions,events,tools,containers}/`, `backups/`, `cache/`, `logs/`, `results/`).
- **Backup Manifest (`session-manifest.schema.json`):** Records system info, Debian release, Podman version, installed tools + versions + digests, container runs + digests, jobs, conflicts, and SHA-256 checksums for every archived artifact (excluding all tokens, secrets, passwords). Clean shutdown stops accepting new jobs, handles active jobs per user flag (`wait` / `cancel` / `detach`), flushes events, creates verified archive, and optionally syncs to Drive.

---

## 14. Zero-Data-Loss Migration Plan

1. Before running any schema DDL migration (`v1` → `v2`), copy existing `.sqlite`/`.db` files into `<workspace>/backups/pre_migration_<ts>/`.
2. Migrate records from legacy `cuprum_jobs.sqlite`, `cuprum_drive.sqlite`, and `installed_tools` into versioned tables via `INSERT OR IGNORE` transactions.
3. Preserve legacy `cuprum/` Drive subfolder alongside `Cuprum/` and read legacy `registry/cuprum_drive_sync.yaml` fields automatically.
4. Keep existing 138-tool `electronics-tools.json` untouched; delete duplicate `workloads/profiles/tool_profiles.yaml` only after confirming zero code/test references remain.

---

## 15. Architectural Decision Records (ADRs)

- **ADR-001 (Debian-Only Execution Plane):** *Context:* Windows dual `cuprumd.exe` caused divergent codepaths and NTFS container failures. *Decision:* Run all Cuprum execution inside Debian (WSL2 or native). *Alternatives:* Dual Windows/Linux runtime (high divergence). *Consequences:* Windows host becomes minimal bootstrap/launcher/DPAPI bridge. *Migration:* Deprecate `cuprumd.exe` Named Pipe outside dev/test.
- **ADR-002 (Demand-Driven Tool & Digest Reuse):** *Context:* Bootstrapping all 138 tools wastes tens of GBs. *Decision:* Install containers/tools lazily and check SQLite + `podman images --digests` first. *Consequences:* Fast bootstrap, zero redundant image pulls.
- **ADR-003 (Single Canonical Profile JSON):** *Context:* Both `.yaml` and `.json` existed in `workloads/profiles/`. *Decision:* `tool_profiles.json` is sole canonical profile file embedded in Rust & read by Python. *Consequences:* Eliminates drift.
- **ADR-004 (SQLite as Single Persistent Authority for Sessions & Provenance):** *Context:* `TelemetryLog` and `provenance_records` were lost on restart. *Decision:* Persist every session, event, job, provenance, install, backup, and restore record in SQLite (`schema_migrations`).
- **ADR-005 (Explicit Guardrail for Public `"Anyone with the link"` Folders):** *Context:* Builders might paste public edit links. *Decision:* Allow only after security warning + explicit confirmation + strict managed `file_id` allowlist.
- **ADR-006 (UDS Streaming + Real Child PID Cancellation):** *Context:* Static response arrays prevented mid-run cancellation. *Decision:* Async Tokio streaming writer + cancel signal killing child PGID/PID.
- **ADR-007 (Tar+SHA-256 Session Backups Independent of Drive):** *Context:* Crash/shutdown must never lose history even offline. *Decision:* Local incremental checkpoints + verified compressed archive synced optionally to Drive.

---

## 16. Testing Strategy Matrix

| Domain | Verification Approach |
|---|---|
| **Bootstrap** | Windows with/without WSL2 diagnostics; native Debian skip-WSL unit/integration test; non-destructive Debian reuse check |
| **Registry & Tool Install** | SQLite migration backup+upgrade from v1 DB; digest-match reuse skips Buildah/Skopeo; mismatch triggers update |
| **Containers & Hardware** | Rootless Podman/Buildah/Skopeo tests in Debian WSL2; privilege/USB denied without grant; GPU unavailable compatibility test |
| **IPC** | Debian `/run/cuprum/cuprum.sock` concurrent requests, streaming progress, real mid-run `cancel_job`, daemon restart recovery |
| **Backup & Restore** | Clean shutdown flush, interrupted mid-backup checkpoint recovery, corrupt archive SHA-256 rejection, path-traversal tar extraction rejection, cross-device path rebind |
| **Google Drive** | OAuth PKCE, DPAPI/WSL2 bridge, Picker, public-link warning, ID-preserving updates, conflict resolution; live tests `SKIPPED` unless live account configured |
