# Session Lifecycle, Backup & Recovery Architecture

Cuprum maintains continuous session tracking in SQLite (`sessions`, `activity_events`, `job_provenance`) and creates portable compressed `.tar.gz` archives for cross-device migration.

## Clean Shutdown & Checkpointing

On `system_shutdown` (or `backup_create`), Rust `CuprumEngine`:
1. Appends a `clean_shutdown` activity event and sets `clean_shutdown = 1`, `ended_at` in `sessions`.
2. Exports `metadata/events/session_events.json` and snapshots `cuprum_state.sqlite` along with `manifest.json` (`manifest_version`, `backup_id`, `session`, `event_count`, per-file SHA-256 map, and `original_workspace_root`).
3. Compresses into `<backups_root>/cuprum_backup_<timestamp>_<id>.tar.gz`, computes the archive SHA-256, and records a verified row in `backups`.

## 8. Session Backup Flow

```mermaid
flowchart LR
    Shutdown["system_shutdown / backup_create RPC"] --> Flush["Mark session ended & flush activity_events"]
    Flush --> Hash["Compute SHA-256 for events JSON & cuprum_state.sqlite"]
    Hash --> Tar["Write manifest.json + payload into .tar.gz"]
    Tar --> Verify["Compute archive SHA-256 & persist verified backups row"]
```

## 9. Cross-Device Restore Flow

```mermaid
flowchart LR
    Archive["Backup .tar.gz + Optional Expected SHA-256"] --> CheckArch{"Archive SHA-256 matches?"}
    CheckArch -->|"Mismatch"| RejectHash["Reject: BACKUP_ERROR (IntegrityMismatch)"]
    CheckArch -->|"Valid"| ScanTar["Pass 1 In-Memory Scan: Reject .., /abs, symlinks & hardlinks"]
    ScanTar -->|"Unsafe Entry / Missing Manifest"| RejectPath["Reject: BACKUP_ERROR (UnsafeArchiveEntry)"]
    ScanTar -->|"All File Checksums Verified"| Extract["Pass 2: Write into new target WorkspaceLayoutConfig"]
    Extract --> SaveMeta["Update system_config & record restore_history in SQLite"]
```
