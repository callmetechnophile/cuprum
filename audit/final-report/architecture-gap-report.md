# Cuprum Architecture Gap Report & Execution Flows

**Purpose**: Classifies every Cuprum subsystem (`KEEP`, `MODIFY`, `REDESIGN`, `REMOVE`, `ADD`) against the target Rust-authoritative Debian architecture and documents the target Compute Execution and Backup/Recovery workflows.

---

## 1. Subsystem Audit Classification Matrix

| Subsystem / Component | Verdict | Rationale & Architectural Gap |
|---|---|---|
| **Core Workspace DAG (`core/rust/Cargo.toml`)** | `KEEP` | Acyclic `18`-crate layout with clean separation between `version-discovery-engine` and `container-manager`. Remove unused runtime `cuprum-core` dep from `cuprum-cli` `[dependencies]`. |
| **Execution Policy & Storage Budget Crates** | `KEEP` | `execution-policy` confirmation enforcement and `storage-manager` 50 GiB tracking (`40 GiB` warn) match architectural rules. |
| **Rust IPC Server & Daemon Lifecycle (`ipc-server`)** | `MODIFY` | Replace blocking `Arc<Mutex<CuprumEngine>>` holding with `spawn_blocking` / fine-grained locks, remove 15s cap on long operations, bind socket before banner print, enforce Named Pipe ACLs, wire real job streaming. |
| **Subprocess Runner & Process Control** | `MODIFY` | Stream `stdout`/`stderr` via background reader threads (`D-01`) to eliminate >64KB pipe deadlocks and kill full process groups (`D-06`). |
| **Environment Engine (`environment-engine`)** | `MODIFY` | Include `/usr/lib/wsl/lib` probe, parse `"CUDA UMD Version:"` (`NEW-01`), query live `podman info --format '{{.Store.GraphRoot}}'` (`NEW-07`), detect WSLg socket availability when env vars are unset. |
| **Tool Library & Catalog Export** | `REDESIGN` | Unify `installer.rs` and `tool-library/installation_resolver.rs` (`ARCH-002`), preserve `proprietary_restrictions`, fix 5 unmatched `DiscoveryAdapterKind::None` tools, stop writing `"debian-trixie"` version fallbacks (`NEW-03`). |
| **Containerfiles & Tool Provisioning** | `REDESIGN` | Move from coarse unverified category builds (`C-01`) to pinned `@sha256:` base images + non-root `USER` + explicit per-tool install/verify layers running `verification_command` inside Podman. |
| **Job Execution & Cancellation (`start_job`/`cancel_job`)** | `REDESIGN` | Wire `CuprumEngine::run_local_podman_job` into `"start_job"` with live PID tracking in `scheduler.active_pids` (`D-03`, `D-04`). |
| **Workload Analyzer & Registry Size Data** | `MODIFY` | Expand profiles beyond `16/138` tools, populate verified size/GPU fields (`NEW-04`), distinguish unknown (`null`) from `0.0`. |
| **Backup & Restore (`cuprum-core/src/backup.rs`)** | `MODIFY` | Require mandatory `expected_sha256`, enforce strict manifest completeness & single-pass streaming checksums, validate pre-existing target symlinks (`canonicalize`), use SQLite `.backup()` API, unify `registry/cuprum_state.sqlite` path (`D-05`). |
| **Python External Integration (`external_adapter.py`, OAuth, Drive, Colab)** | `REDESIGN` | Fix OAuth refresh signature, stateful PKCE/CSRF handling, Windows DPAPI System32 bridge vs ext4 `0700` token store (`0777` DrvFs eliminated), stateful `DriveAdapter` + atomic Drive v3 checksum checks, and `google-colab-cli 0.8.1` command mapping (`PY-COLAB-001`..`004`). |
| **Python Local State (`adapters/podman/`, `drive.yaml`, `.pyc` ghosts)** | `REMOVE` | Delete dead `adapters/podman/__init__.py` and orphaned `tests/unit/__pycache__` / `cuprum_api/__pycache__` artifacts; move all sync/config state exclusively to Rust SQLite. |
| **Packaging & Installers (`distribution/`, `installer/`)** | `REDESIGN` | Consolidate dual installer scripts (`ARCH-005`), bundle `adapters/`, `interfaces/`, `environments/`, and templated systemd units in releases (`ARCH-001`), verify `install.sh.sig`, inject pinned cert (`SEC-01`..`03`). |
| **CI Signing & Live Smoke Gate (`.github/workflows/release.yml`)** | `ADD` | Add real non-masked signing gate (remove `\|\| true`), clean unit/daemon CI fixtures without global `/run/cuprum/cuprum.sock` assumptions (`NEW-02`), and add genuine Buildah build tests for engineering Containerfiles. |

---

## 2. Local vs. Google Colab Compute Execution Flow

```mermaid
flowchart TD
    UserReq["User Workload Request (Tool + Input Path + Policy Flag)"] --> Analyze["WorkloadAnalyzer (CPU, RAM, GPU VRAM, I/O Size)"]
    Analyze --> Probe["EnvironmentEngine (Debian CPU, RTX 5050 VRAM, Storage)"]
    Probe --> ColabSpec["ColabManager (Compatible CPU / GPU / TPU Descriptors)"]
    ColabSpec --> Present["Present Compatible Modes + Transfer Overhead Estimate"]
    Present --> Confirm{"Explicit User Confirmation? (No Silent Fallback)"}
    Confirm -->|"Rejected / Invalid"| Deny["ExecutionPolicy Error (Aborted cleanly)"]
    Confirm -->|"Local Debian Confirmed"| RunPodman["Podman Rootless Run (--cpus, --memory, --pids-limit, --cap-drop=ALL)"]
    Confirm -->|"Google Colab Confirmed"| StageUp["TransferManager -> Upload Inputs via colab CLI"]
    StageUp --> RunColab["ColabCliAdapter exec --timeout <sec> (Fixed v0.8.1 Flags)"]
    RunColab --> StageDown["Download Artifacts + Verify Provenance"]
    RunPodman --> ResultMgr["ResultManager -> SQLite Provenance + Session Journal"]
    StageDown --> ResultMgr
```

---

## 3. Session Backup & Cross-Device Recovery Flow

```mermaid
flowchart TD
    StartBkp["Backup Trigger (IPC backup_create / CLI)"] --> LockDB["Acquire Consistent SQLite Snapshot (VACUUM INTO / sqlite3_backup)"]
    LockDB --> Gather["Collect Workspace Configs, Projects, Registry & Provenance"]
    Gather --> ComputeHash["Stream SHA-256 Checksum per File -> Write manifest.json"]
    ComputeHash --> PackTar["Pack Compressed archive.tar.gz + Compute Outer Archive SHA-256"]
    PackTar --> SaveBkp["Store Under Workspace backups/ + Optional Google Drive Upload"]

    StartRest["Restore Trigger (archive.tar.gz + Mandatory expected_sha256)"] --> VerifyOuter["Verify Outer Tarball SHA-256 Matches Expected"]
    VerifyOuter -->|"Mismatch / Missing"| AbortRest["Abort Restore (Zero Files Modified)"]
    VerifyOuter -->|"Match"| PassVerify["Pass 1: Reject Symlinks, Hardlinks, .. Traversal, Duplicate Keys & Unlisted Entries"]
    PassVerify --> ExtractSafe["Pass 2: Stream Bounded Entries -> Verify Canonical Parent No Symlink Escape"]
    ExtractSafe --> RestoreDB["Restore DB Consistently to registry/cuprum_state.sqlite (Unified Path)"]
    RestoreDB --> FinalCheck["Run cuprum doctor Validation"]
```
